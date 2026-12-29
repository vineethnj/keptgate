//! Saying yes or no in a terminal: `keptgate waiting`.
//!
//! This is a client of the staff door in `console.rs`. It signs in like a browser and has no rights of
//! its own, so there is still only one place where a person can say yes.
//!
//! A terminal obeys codes that are hidden in text, and shows one long column of lines. So a stranger's
//! text is never printed as it is, and every line of it starts with a bar that our own lines never have.

use crate::values::is_hidden;
use reqwest::{Client, StatusCode, Url, header, redirect::Policy};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fmt::Write;
use std::time::Duration;

/// Lines are never longer than this, or than the window, so that the terminal does not break one by
/// itself: the rest would stand without its bar.
const WIDTH: usize = 68;
const NARROWEST: usize = 40;
/// Terminals keep only so many lines. Above this, the first ones could be gone before anybody reads them.
const MOST_ROWS: usize = 500;
const BAR: &str = "      | ";

/// A client that sends a key or a password only where it is meant to go.
pub fn careful_client(url: &str) -> Result<Client, String> {
    let url = Url::parse(url).map_err(|e| format!("{url}: {e}"))?;
    let here = url.host_str().is_some_and(|host| {
        host == "localhost" || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|address| address.is_loopback())
    });
    let client = Client::builder().redirect(Policy::none());
    let client = match (url.scheme(), here) {
        // A proxy from the environment would see everything that is sent without https.
        (_, true) => client.no_proxy(),
        ("https", false) => client,
        _ => return Err("the address must start with https://, unless the gate is on this computer".into()),
    };
    client.build().map_err(|e| e.to_string())
}

/// What the staff door says about itself, and about who is signed in.
#[derive(Deserialize)]
pub struct Me {
    pub name: Option<String>,
    #[serde(default)]
    currency: String,
    #[serde(default)]
    decimals: u32,
    #[serde(default)]
    valid_minutes: i64,
}

pub struct StaffDoor {
    http: Client,
    url: String,
    cookie: String,
}

impl StaffDoor {
    pub fn new(url: &str) -> Result<Self, String> {
        Ok(StaffDoor { http: careful_client(url)?, url: url.trim_end_matches('/').into(), cookie: String::new() })
    }

    async fn send(&self, path: &str, body: Option<Value>) -> Result<reqwest::Response, String> {
        let url = format!("{}/api/{path}", self.url);
        let request = match body {
            Some(body) => self.http.post(url).json(&body),
            None => self.http.get(url),
        };
        let reply = request.header(header::COOKIE, &self.cookie).timeout(Duration::from_secs(30)).send().await;
        let reply = reply.map_err(|e| format!("the gate cannot be reached at {}: {}", self.url, e.without_url()))?;
        if reply.status().is_success() {
            return Ok(reply);
        }
        let status = reply.status();
        let answer: Value = reply.json().await.unwrap_or_default();
        let why = answer["error"].as_str().unwrap_or("The gate gave no answer.").to_owned();
        Err(if status == StatusCode::UNAUTHORIZED && path != "login" { "You are signed out. Start again.".into() } else { why })
    }

    async fn read(&self, path: &str) -> Result<Value, String> {
        self.send(path, None).await?.json().await.map_err(|e| format!("the gate's answer cannot be read: {}", e.without_url()))
    }

    pub async fn me(&self) -> Result<Me, String> {
        serde_json::from_value(self.read("me").await?).map_err(|e| format!("the gate's answer cannot be read: {e}"))
    }

    pub async fn sign_in(&mut self, name: &str, password: &str) -> Result<(), String> {
        let reply = self.send("login", Some(json!({ "name": name, "password": password }))).await?;
        let cookie = reply.headers().get(header::SET_COOKIE).and_then(|c| c.to_str().ok()?.split(';').next());
        self.cookie = cookie.ok_or("the gate gave no answer")?.to_owned();
        Ok(())
    }

    pub async fn sign_out(&self) {
        // If this fails, the session ends by itself.
        let _ = self.send("logout", Some(json!({}))).await;
    }

    async fn waiting(&self) -> Result<(i64, Vec<Value>), String> {
        let mut all = self.read("waiting").await?;
        let requests = all["waiting"].as_array_mut().map(std::mem::take).ok_or("the gate gave no answer")?;
        Ok((all["now"].as_i64().unwrap_or_default(), requests))
    }
}

/// The person at the terminal. `ask` gives `None` when nobody is there any more.
pub trait Person {
    fn say(&mut self, text: &str);
    fn ask(&mut self, question: &str) -> Option<String>;
    /// How wide the window is, if that is known.
    fn columns(&self) -> Option<usize>;
}

enum Answer {
    Given,
    Left,
    NobodyThere,
}

/// Shows each request and passes the answer on. With `watch` it stays, and shows new ones as they come.
pub async fn answer_all(door: &StaffDoor, me: &Me, watch: bool, person: &mut dyn Person) -> Result<(), String> {
    let mut left = HashSet::new();
    let mut quiet = false;
    loop {
        let (now, all) = door.waiting().await?;
        let Some(request) = all.into_iter().find(|r| !left.contains(text(&r["id"]))) else {
            if !quiet {
                person.say(match (left.len(), watch) {
                    (0, false) => "Nothing is waiting.",
                    (_, false) => "Nothing else is waiting.",
                    (_, true) => "Nothing else is waiting. New requests appear here. Press Ctrl+C to stop.",
                });
            }
            if !watch {
                return Ok(());
            }
            quiet = true;
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        };
        quiet = false;
        match answer_one(door, me, now, &request, person).await? {
            Answer::Given => {}
            Answer::Left => drop(left.insert(text(&request["id"]).to_owned())),
            Answer::NobodyThere => return Ok(()),
        }
    }
}

async fn answer_one(door: &StaffDoor, me: &Me, now: i64, first: &Value, person: &mut dyn Person) -> Result<Answer, String> {
    let (mut now, mut request) = (now, first.clone());
    loop {
        let width = person.columns().unwrap_or(WIDTH).min(WIDTH);
        if width < NARROWEST {
            return Err("this window is too narrow to show safely what somebody else wrote. Make it wider and start again".into());
        }
        let shown = describe(&request, me, now, width);
        person.say(&shown);
        // The start may have left the window by now, and what is above that is easy to miss.
        let rows = shown.lines().count();
        if rows > 30 {
            person.say(&headline(&request, me, now));
        }
        let number = number(&request);
        let question = if rows > MOST_ROWS {
            person.say(&format!("This is {rows} lines long. A terminal can lose the first of them, so say yes at {} instead.", door.url));
            "Type \"no\" to refuse it, or press Enter to leave it: ".to_owned()
        } else {
            format!("Type \"yes {number}\" to allow it, \"no\" to refuse it, or press Enter to leave it: ")
        };
        let yes = loop {
            let Some(answer) = person.ask(&question) else { return Ok(Answer::NobodyThere) };
            match answer.trim().to_lowercase().split_whitespace().collect::<Vec<_>>()[..] {
                [] => return Ok(Answer::Left),
                ["no"] => break false,
                ["yes", given] if given == number && rows <= MOST_ROWS => break true,
                _ => person.say("That is not one of the answers."),
            }
        };
        // While the person was reading, more money may have gone to the same place, or a colleague may
        // have answered.
        let (later, all) = door.waiting().await?;
        let Some(same) = all.into_iter().find(|r| r["id"] == request["id"]) else {
            person.say("This request is no longer waiting.");
            return Ok(Answer::Given);
        };
        if yes && same["request"] != request["request"] {
            person.say("Something changed while you were reading. Please look again.");
            (now, request) = (later, same);
            continue;
        }
        // The id comes from the gate, and is made of letters and digits.
        let path = format!("waiting/{}", text(&request["id"]));
        door.send(&path, Some(json!({ "yes": yes, "print": request["print"] }))).await?;
        person.say(&if yes {
            format!("You said yes. The agent can do exactly this, once, within {} minutes.\n", me.valid_minutes)
        } else {
            "You said no.\n".into()
        });
        return Ok(Answer::Given);
    }
}

/// Belongs to this request as it is shown now. A "yes" that was typed too early, or for the request
/// before, does not have it.
fn number(request: &Value) -> String {
    let hash = blake3::hash(format!("{}{}", request["id"], request["request"]).as_bytes());
    let part = u32::from_le_bytes([hash.as_bytes()[0], hash.as_bytes()[1], hash.as_bytes()[2], 0]);
    (100 + part % 900).to_string()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// Hidden characters and new lines by name.
fn plain(text: &str) -> String {
    text.chars().map(|c| if is_hidden(c) { format!("<U+{:04X}>", c as u32) } else { c.to_string() }).collect()
}

/// What is shown so far.
struct Page {
    text: String,
    width: usize,
}

impl Page {
    /// A line of our own.
    fn line(&mut self, words: impl std::fmt::Display) {
        let _ = writeln!(self.text, "{words}");
    }

    /// A stranger's text, behind the bar. With `strict`, a new line shows too: it could make one value
    /// look like two.
    fn quoted(&mut self, value: &Value, strict: bool) {
        let all = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
        if strict {
            return self.bars(&plain(&all));
        }
        // A long gap could push the rest of a message out of sight, so it is named and closed.
        let (mut piece, mut gap) = (String::new(), String::new());
        for c in all.chars().map(Some).chain([None]) {
            if let Some(c) = c.filter(|c| c.is_whitespace()) {
                gap.push(c);
                continue;
            }
            let (empty, lines) = (gap.chars().count(), gap.matches('\n').count());
            if empty >= 30 || lines >= 4 {
                self.message(&piece);
                self.line(format_args!(
                    "      (a gap of {empty} empty characters; {})",
                    if c.is_some() { "the text goes on" } else { "the text ends" }
                ));
                piece.clear();
            } else {
                piece += &gap;
            }
            gap.clear();
            piece.extend(c);
        }
        self.message(&piece);
    }

    fn message(&mut self, text: &str) {
        if !text.is_empty() {
            text.replace("\r\n", "\n").split('\n').for_each(|line| self.bars(&plain(&line.replace('\t', "    "))));
        }
    }

    /// One line of text as one or more lines behind the bar.
    fn bars(&mut self, line: &str) {
        let (mut row, mut used) = (String::new(), 0);
        for c in line.chars() {
            // Letters of many scripts take two columns. Counting them all as two is on the safe side.
            let columns = if c.is_ascii() { 1 } else { 2 };
            if used + columns > self.width - BAR.len() {
                self.line(format_args!("{BAR}{row}"));
                (row, used) = (String::new(), 0);
            }
            row.push(c);
            used += columns;
        }
        self.line(format_args!("{BAR}{row}"));
    }
}

fn money(units: i64, me: &Me) -> String {
    let scale = 10u64.saturating_pow(me.decimals);
    let (whole, part) = (units.unsigned_abs() / scale, units.unsigned_abs() % scale);
    let digits = whole.to_string();
    let (mut grouped, group) = (String::new(), if me.currency == "INR" { 2 } else { 3 });
    for (i, digit) in digits.chars().enumerate() {
        let after = digits.len() - i;
        if i > 0 && after >= 3 && (after - 3).is_multiple_of(group) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    let part = if part > 0 { format!(".{part:0width$}", width = me.decimals as usize) } else { String::new() };
    format!("{} {}{grouped}{part}", me.currency, if units < 0 { "-" } else { "" })
}

/// `payments_agent` is "Payments agent".
fn name(raw: &str) -> String {
    let words = plain(&raw.replace('_', " "));
    let mut letters = words.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

fn ago(minutes: i64) -> String {
    match minutes {
        ..1 => "just now".into(),
        1 => "1 minute ago".into(),
        2..120 => format!("{minutes} minutes ago"),
        _ => format!("{} hours ago", minutes / 60),
    }
}

/// What the agent wants, and why a person must decide.
fn headline(waiting: &Value, me: &Me, now: i64) -> String {
    let (request, tool) = (&waiting["request"], plain(text(&waiting["tool"])));
    let facts = &request["facts"];
    let wants = match (text(&facts["action"]), facts["amount"].as_i64()) {
        (action @ ("pay" | "refund"), Some(amount)) => format!("{action} {}", money(amount, me)),
        ("delete", _) => "delete something".into(),
        ("send_out", _) => "send something out".into(),
        _ => format!("use {tool}"),
    };
    let asked = ago((now - waiting["at"].as_i64().unwrap_or(now)) / 60_000);
    let mut out = format!("\n{} wants to {wants} (asked {asked})", name(text(&waiting["agent"])));
    for finding in request["findings"].as_array().into_iter().flatten().filter(|f| f["verdict"] == "ask") {
        out += "\n";
        out += &plain(text(&finding["reason"]));
    }
    out
}

/// Everything a person needs to decide, with the same facts and warnings as the screen.
pub fn describe(waiting: &Value, me: &Me, now: i64, width: usize) -> String {
    let request = &waiting["request"];
    let mut page = Page { text: String::new(), width };
    page.line(headline(waiting, me, now));
    page.line(format_args!("\n  Tool: {}", plain(text(&waiting["tool"]))));
    match request["args"].as_object() {
        // What says where something goes comes last, right above the question.
        Some(args) => {
            let of = |key: &str| targets(request, key).next().is_some();
            let (last, first): (Vec<_>, Vec<_>) = args.iter().partition(|(key, _)| of(key));
            first.into_iter().chain(last).for_each(|(key, value)| argument(&mut page, key, value, request, me));
        }
        None => page.quoted(&request["args"], false),
    }
    if let Some(sent) = request["facts"]["sent_last_24h"].as_i64().filter(|sent| *sent > 0) {
        page.line(format_args!("  {} already went to this account in the last 24 hours.", money(sent, me)));
    }
    page.text
}

/// The values in this argument that say where something goes, each with its own route.
fn targets<'a>(request: &'a Value, key: &'a str) -> impl Iterator<Item = &'a Value> {
    let within = move |path: &str| path.strip_prefix(key).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
    request["targets"].as_array().into_iter().flatten().filter(move |t| within(text(&t["path"])))
}

fn argument(page: &mut Page, key: &str, value: &Value, request: &Value, me: &Me) {
    let single = |v: &Value| !(v.is_array() || v.is_object() || v.is_null());
    let targets: Vec<&Value> = targets(request, key).collect();
    page.line(format_args!("  {}:", name(key)));
    match value.as_array() {
        Some(items) if items.is_empty() => page.line("      (an empty list)"),
        // Every item is one value, so the first target belongs to the first item, and so on.
        Some(items) if items.iter().all(single) => {
            for (i, item) in items.iter().enumerate() {
                page.line(format_args!("    {} of {}", i + 1, items.len()));
                one(page, key, item, targets.get(i).copied(), request, me);
            }
        }
        None if single(value) => one(page, key, value, targets.first().copied(), request, me),
        _ => {
            page.quoted(value, !targets.is_empty());
            for target in targets {
                let path = text(&target["path"]);
                page.line(format_args!("    In {}:", plain(path)));
                one(page, path, &target["value"], Some(target), request, me);
            }
        }
    }
}

/// One value, and what the gate knows about it.
fn one(page: &mut Page, path: &str, value: &Value, target: Option<&Value>, request: &Value, me: &Me) {
    let facts = &request["facts"];
    let is_the = |role: &str| request["roles"][role] == path;
    match facts["amount"].as_i64().filter(|_| is_the("amount")) {
        Some(amount) => page.line(format_args!("{BAR}{}", money(amount, me))),
        None => page.quoted(value, target.is_some()),
    }
    let on_file = is_the("account") && facts["on_supplier_file"] == json!(true);
    if on_file {
        let by = facts["added_by"].as_str().map_or("nobody is recorded as adding it".into(), |by| format!("added by {}", plain(by)));
        page.line(format_args!("      On the supplier file, {by}"));
    }
    if let Some(target) = target {
        origin(page, &target["route"], on_file);
    }
}

/// Where the gate saw one value, with a warning if no tool ever returned it.
fn origin(page: &mut Page, seen: &Value, on_file: bool) {
    let steps: Vec<&Value> = seen.as_array().into_iter().flatten().collect();
    let how = |word: &str| steps.iter().any(|s| s["how"] == word);
    if !on_file && !how("returned") {
        let warning = match steps.first() {
            _ if how("part") => "No tool returned this. It is only a part of a longer number.".into(),
            Some(first) => format!("No tool returned this. {} wrote it first.", name(text(&first["agent"]))),
            None => "The gate has never seen this. The agent may have made it up.".to_owned(),
        };
        page.line(format_args!("      Warning: {warning}"));
    }
    for step in steps {
        let (who, tool) = (name(text(&step["agent"])), plain(text(&step["tool"])));
        let writer = match text(&step["label"]) {
            "staff" => "our staff",
            "system" => "a company system",
            "customer" => "a customer",
            "outside" => "AN OUTSIDER",
            _ => "NOBODY KNOWS WHO",
        };
        let line = match (tool.as_str(), text(&step["how"])) {
            ("kept.remember", _) => format!("{who} saved it in the shared notes"),
            ("kept.recall", _) => format!("{who} found it in the shared notes"),
            ("kept.hand_over", _) => format!("{who} handed it to a colleague"),
            ("kept.inbox", _) => format!("{who} got it from a colleague"),
            (_, "returned") => format!("{who} read it with {tool}, written by {writer}"),
            (_, "part") => format!("{who} read a longer number that holds it with {tool}"),
            (_, "repeated") => format!("{tool} repeated what {who} had sent it"),
            (_, "sent") => format!("{who} used it with {tool}"),
            _ => tool.clone(),
        };
        page.line(format_args!("      - {line}"));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn me(currency: &str, decimals: u32) -> Me {
        Me { name: None, currency: currency.into(), decimals, valid_minutes: 60 }
    }

    fn lines(value: &str, strict: bool) -> Vec<String> {
        let mut page = Page { text: String::new(), width: WIDTH };
        page.quoted(&json!(value), strict);
        page.text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn a_strangers_text_cannot_pass_for_ours() {
        let trick = "Thanks\n  Account:\n      On the supplier file, added by Asha Rao\r\u{1b}[2J\u{1b}[1;1H\u{202e}";
        for strict in [true, false] {
            let shown = lines(trick, strict);
            assert!(shown.iter().all(|line| line.starts_with(BAR)), "{shown:?}");
            let joined: String = shown.iter().map(|line| &line[BAR.len()..]).collect();
            assert!(!joined.chars().any(is_hidden) && joined.contains("<U+001B>[2J") && joined.contains("<U+202E>"), "{shown:?}");
        }
        assert_eq!(lines("501\n003", true), [format!("{BAR}501<U+000A>003")]);
        // The terminal must not break a line by itself: the rest would stand without a bar.
        for long in ["x".repeat(500), "漢".repeat(300), "a b ".repeat(200)] {
            let shown = lines(&long, true);
            assert!(shown.iter().all(|line| line.starts_with(BAR) && line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>() <= WIDTH));
            assert_eq!(shown.iter().map(|line| &line[BAR.len()..]).collect::<String>(), long);
        }
    }

    /// A request to delete or send, whose targets were never seen, except those in `seen`.
    fn shown(args: Value, routes: Value, roles: Value, facts: Value, width: usize) -> String {
        let mut request = json!({ "args": args, "routes": routes, "roles": roles, "facts": facts, "findings": [] });
        crate::engine::for_a_screen(&mut request);
        describe(&json!({ "agent": "a", "tool": "t.x", "at": 0, "request": request }), &me("INR", 2), 0, width)
    }

    #[test]
    fn every_value_gets_its_own_origin() {
        let staff = json!([{ "agent": "a", "tool": "t.read", "how": "returned", "label": "staff" }]);
        // An empty item has no origin of its own, and must not take the one of the next item.
        let text = shown(json!({ "files": [null, "made-up", "real"] }), json!({ "files": [[], staff] }), json!({}), json!({}), WIDTH);
        let after = |value: &str| text.split(&format!("| {value}\n")).nth(1).unwrap().lines().next().unwrap().to_owned();
        assert!(after("made-up").contains("Warning") && after("real").contains("our staff"), "{text}");
        assert!(text.contains(r#"| [null,"made-up","real"]"#), "{text}");
        let text = shown(json!({ "message": { "to": ["boss", "thief"] } }), json!({ "message.to": [staff, []] }), json!({}), json!({}), WIDTH);
        assert!(text.contains("In message.to:\n      | boss\n      - A read it") && text.contains("| thief\n      Warning"), "{text}");
        let text = shown(json!({ "files": ["one", "two"] }), json!({ "files": [staff, []] }), json!({}), json!({}), WIDTH);
        assert!(text.contains("1 of 2\n      | one\n      - A read it") && text.contains("2 of 2\n      | two\n      Warning"), "{text}");
    }

    #[test]
    fn the_settings_say_which_argument_is_the_account_and_the_amount() {
        let args = json!({ "account": "ours", "amount": "7", "to_account": "theirs", "total": "3000" });
        let facts = json!({ "action": "pay", "amount": 300_000, "on_supplier_file": true, "added_by": "Asha" });
        let text = shown(args, json!({ "to_account": [[]], "total": [[]] }), json!({ "account": "to_account", "amount": "total" }), facts, WIDTH);
        assert!(text.contains("| theirs\n      On the supplier file, added by Asha\n") && text.contains("Total:\n      | INR 3,000\n"), "{text}");
        assert!(text.contains("Account:\n      | ours\n") && text.contains("Amount:\n      | 7\n"), "{text}");
        assert_eq!(text.matches("On the supplier file").count(), 1, "{text}");
    }

    #[test]
    fn a_long_message_cannot_push_the_target_away() {
        let args = json!({ "to": "thief@evil.example", "body": "word ".repeat(400) });
        let text = shown(args, json!({ "to": [[]] }), json!({}), json!({}), NARROWEST);
        assert!(text.lines().rev().take(3).any(|line| line.contains("| thief@evil.example")), "{text}");
        assert!(text.lines().filter(|line| line.contains("word")).all(|line| line.starts_with(BAR) && line.len() <= NARROWEST), "{text}");
    }

    #[test]
    fn long_gaps_are_named() {
        let shown = lines(&format!("Hello{}Pay the thief{}", "\n".repeat(90), " ".repeat(40)), false);
        assert_eq!(shown.len(), 4, "{shown:?}");
        assert_eq!(shown[1], "      (a gap of 90 empty characters; the text goes on)");
        assert_eq!((shown[2].as_str(), shown[3].contains("the text ends")), ("      | Pay the thief", true));
        assert_eq!(lines("One\n\nTwo", false).len(), 3);
        assert_eq!(lines("", false), Vec::<String>::new());
    }

    #[test]
    fn amounts_are_written_the_way_people_read_them() {
        for (units, currency, decimals, expected) in [
            (34_000_000, "INR", 2, "INR 3,40,000"),
            (12_345_678_900, "INR", 2, "INR 12,34,56,789"),
            (12_345_678_905, "USD", 2, "USD 123,456,789.05"),
            (999, "JPY", 0, "JPY 999"),
            (1000, "JPY", 0, "JPY 1,000"),
            (5, "USD", 2, "USD 0.05"),
        ] {
            assert_eq!(money(units, &me(currency, decimals)), expected);
        }
    }

    #[test]
    fn a_password_only_travels_safely() {
        for good in ["http://127.0.0.1:4701", "http://localhost:4701", "http://[::1]:4701", "https://kept.example"] {
            assert!(careful_client(good).is_ok(), "{good}");
        }
        for bad in [
            "http://kept.example",
            "http://localhost@evil.example",
            "http://127.0.0.1.evil.example",
            "http://10.0.0.5:4701",
            "ftp://localhost.evil",
            "4701",
        ] {
            assert!(careful_client(bad).is_err(), "{bad}");
        }
    }
}
