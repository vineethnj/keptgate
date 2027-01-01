//! Saying yes or no in a terminal: `keptgate waiting`.
//!
//! This is a client of the staff door in `console.rs`. It signs in like a browser and has no rights of
//! its own, so there is still only one place where a person can say yes.
//!
//! A terminal obeys codes that are hidden in text, and shows one long column of lines. So a stranger's
//! text is never printed as it is, and every line of it starts with a bar that our own lines never have.

use crate::config::Config;
use crate::console::WRONG_PASSWORD;
use crate::engine::CHANGED;
use crate::store::HeldBack;
use crate::values::is_hidden;
use reqwest::{Client, StatusCode, Url, header, redirect::Policy};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fmt::Write;
use std::time::Duration;

/// Lines are never longer than this, or than the window, so that the terminal does not break one by
/// itself: the rest would stand without its bar.
pub const WIDTH: usize = 68;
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

impl Me {
    /// For a program that shows a request without signing in, such as the attack scripts.
    pub fn here(config: &Config) -> Self {
        let company = &config.company;
        Me { name: None, currency: company.currency.clone(), decimals: company.decimals, valid_minutes: company.approval_valid_minutes }
    }
}

#[derive(Deserialize)]
struct Waiting {
    now: i64,
    waiting: Vec<Value>,
    /// The agents that somebody said no to.
    #[serde(default)]
    held_back: Vec<HeldBack>,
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

    async fn waiting(&self) -> Result<Waiting, String> {
        serde_json::from_value(self.read("waiting").await?).map_err(|e| format!("the gate's answer cannot be read: {e}"))
    }
}

/// The person at the terminal. `ask` gives `None` when nobody is there any more.
pub trait Person {
    fn say(&mut self, text: &str);
    fn ask(&mut self, question: &str) -> Option<String>;
    /// The same for a password, which must not show.
    fn secret(&mut self, question: &str) -> Option<String>;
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
        let Waiting { now, waiting: all, held_back } = door.waiting().await?;
        let Some(request) = all.into_iter().find(|r| !left.contains(text(&r["id"]))) else {
            // No request has a name like this.
            let key = |held: &HeldBack| format!("agent {} {:?}", held.agent, held.closed_at);
            if let Some(held) = held_back.iter().find(|held| held.closed_at.is_some() && !left.contains(&key(held))) {
                match let_it_ask(door, &held.agent, person).await? {
                    Answer::Given => {}
                    Answer::Left => drop(left.insert(key(held))),
                    Answer::NobodyThere => return Ok(()),
                }
                continue;
            }
            if !quiet {
                for held in held_back.iter().filter(|held| held.closed_at.is_none()) {
                    let minutes = (held.last_no.unwrap_or(now) + 60 * 60_000 - now + 59_999) / 60_000;
                    person.say(&format!(
                        "{} cannot ask again about what it was told no, for {minutes} more minutes.\nTo let it ask sooner, open {}.",
                        name(&held.agent),
                        door.url
                    ));
                }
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

/// An agent was told no too often and can ask nothing. A person decides whether it may go on.
async fn let_it_ask(door: &StaffDoor, agent: &str, person: &mut dyn Person) -> Result<Answer, String> {
    person.say(&format!("\n{} was told no too often within an hour, so it can ask nothing until you let it.", name(agent)));
    loop {
        let Some(answer) = person.ask("Type \"open\" to let it ask again, or press Enter to leave it closed: ") else {
            return Ok(Answer::NobodyThere);
        };
        match answer.trim().to_lowercase().as_str() {
            "" => return Ok(Answer::Left),
            "open" => {
                // Somebody else can have been faster.
                match door.send("ask-again", Some(json!({ "agent": agent }))).await {
                    Ok(_) => person.say("It can ask again.\n"),
                    Err(why) => person.say(&why),
                }
                return Ok(Answer::Given);
            }
            _ => person.say("That is not one of the answers."),
        }
    }
}

async fn answer_one(door: &StaffDoor, me: &Me, now: i64, first: &Value, person: &mut dyn Person) -> Result<Answer, String> {
    let (mut now, mut request) = (now, first.clone());
    'shown: loop {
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
            // Money needs other words than a draft does.
            let it = match text(&request["request"]["facts"]["action"]) {
                "pay" | "refund" | "payee_change" => wish(&request, me),
                _ => "allow it".into(),
            };
            format!("Type \"yes {number}\" to {it}, \"no\" to refuse it, or press Enter to leave it: ")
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
        // While the person was reading, a colleague may have answered.
        if !door.waiting().await?.waiting.iter().any(|r| r["id"] == request["id"]) {
            person.say("This request is no longer waiting.");
            return Ok(Answer::Given);
        }
        // The id comes from the gate, and is safe in an address.
        let path = format!("waiting/{}", text(&request["id"]));
        let mut answer = json!({ "yes": yes, "print": request["print"] });
        loop {
            if yes && request["request"]["password"] == json!(true) {
                let what = if request["request"]["facts"]["repeats"] == json!(true) { "pays again and again" } else { "changes where money goes" };
                let password = person.secret(&format!("This {what}, so type your password again: ")).unwrap_or_default();
                if password.is_empty() {
                    person.say("Nothing was allowed.");
                    return Ok(Answer::Left);
                }
                answer["password"] = json!(password);
            }
            match door.send(&path, Some(answer.clone())).await {
                Ok(_) => break,
                Err(why) if why == WRONG_PASSWORD => person.say(&why),
                // The gate knows what this person saw. More money may have gone to the same place since then.
                Err(why) if why == CHANGED => {
                    let Waiting { now: later, waiting: all, .. } = door.waiting().await?;
                    let Some(same) = all.into_iter().find(|r| r["id"] == request["id"]) else { return Err(why) };
                    person.say(&why);
                    (now, request) = (later, same);
                    continue 'shown;
                }
                Err(why) => return Err(why),
            }
        }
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
    now: i64,
    /// The agent that asks.
    agent: String,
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

/// An amount in the smallest unit, as people write it.
pub fn money(units: i64, me: &Me) -> String {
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
        120..2880 => format!("{} hours ago", minutes / 60),
        _ => format!("{} days ago", minutes / 1440),
    }
}

fn since(at: &Value, now: i64) -> String {
    ago((now - at.as_i64().unwrap_or(now)) / 60_000)
}

/// What the agent wants, such as "pay INR 3,00,000".
fn wish(waiting: &Value, me: &Me) -> String {
    let facts = &waiting["request"]["facts"];
    match (text(&facts["action"]), facts["amount"].as_i64()) {
        (action @ ("pay" | "refund"), Some(amount)) => format!("{action} {}", money(amount, me)),
        ("delete", _) => "delete something".into(),
        ("send_out", _) => "send something out".into(),
        ("payee_change", _) => "change where a supplier is paid".into(),
        _ => format!("use {}", plain(text(&waiting["tool"]))),
    }
}

/// The same with who wants it, and why a person must decide.
fn headline(waiting: &Value, me: &Me, now: i64) -> String {
    let (request, wants) = (&waiting["request"], wish(waiting, me));
    let mut out = format!("\n{} wants to {wants} (asked {})", name(text(&waiting["agent"])), since(&waiting["at"], now));
    if let Some(by) = request["again"]["by"].as_str() {
        let when = since(&request["again"]["at"], now);
        let _ = write!(out, "\n{} said yes to this {when}. That yes has ended, because something changed or it was too old.", plain(by));
    }
    for finding in request["findings"].as_array().into_iter().flatten().filter(|f| f["verdict"] == "ask") {
        out += "\n";
        out += &plain(text(&finding["reason"]));
    }
    out
}

/// Everything a person needs to decide, with the same facts and warnings as the screen.
pub fn describe(waiting: &Value, me: &Me, now: i64, width: usize) -> String {
    let request = &waiting["request"];
    let mut page = Page { text: String::new(), width, now, agent: name(text(&waiting["agent"])) };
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
    surroundings(&mut page, request, me);
    page.text
}

/// What the values do not show: what they replace, and what else goes to the same place.
fn surroundings(page: &mut Page, request: &Value, me: &Me) {
    let facts = &request["facts"];
    let refund = facts["action"] == "refund";
    let place = if refund { "card" } else { "account" };
    let some = |units: &Value| units.as_i64().filter(|units| *units > 0).map(|units| money(units, me));
    if let Some(sent) = some(&facts["sent_last_24h"]) {
        let or = if request["later"] != json!(true) { "" } else { ", or goes there on the same day" };
        page.line(format_args!("  {sent} already went to this {place} in the last 24 hours{or}."));
    }
    let (refunded, more_for_order) = (some(&request["refunded"]), some(&request["open"]["order"]));
    if let Some(back) = &refunded {
        page.line(format_args!("  {back} was already refunded for this order."));
    }
    if let Some(more) = &more_for_order {
        page.line(format_args!("  {more} more for this order is waiting, or has a yes already."));
    }
    if let (true, Some(paid)) = (refunded.is_some() || more_for_order.is_some(), some(&request["order_total"])) {
        page.line(format_args!("  The customer paid {paid} for it."));
    }
    if let Some(more) = some(&request["open"]["account"]) {
        page.line(format_args!("  {more} more to this {place} is waiting, or has a yes already."));
    }
    if facts["action"] == "payee_change" {
        match request["replaces"].as_array() {
            None => page.line("  Kept cannot tell whether this supplier has an account already.\n  Look at the supplier file before you say yes."),
            Some(none) if none.is_empty() => page.line("  No supplier with this name is on the file yet."),
            Some(old) => old.iter().for_each(|old| {
                let short = |key: &str| plain(text(&old[key])).chars().take(80).collect::<String>();
                let by = short("added_by");
                let by = if by.is_empty() { "and nobody is recorded as adding it".into() } else { format!("added by {by}") };
                page.line(format_args!("  This replaces {}, {by}.", short("account")));
            }),
        }
    }
    if let Some(agent) = request["touched"]["agent"].as_str() {
        let (tool, when) = (plain(text(&request["touched"]["tool"])), since(&request["touched"]["at"], page.now));
        let state = if request["touched"]["ended"] == json!(false) { "and that has not ended yet" } else { "after this was asked" };
        page.line(format_args!("  Look at it again: {} used this name with {tool} {when},\n  {state}.", name(agent)));
    }
}

/// The values in this argument that say where something goes, each with its own route.
fn targets<'a>(request: &'a Value, key: &'a str) -> impl Iterator<Item = &'a Value> {
    in_argument(&request["targets"], key)
}

fn in_argument<'a>(list: &'a Value, key: &'a str) -> impl Iterator<Item = &'a Value> {
    let within = move |path: &str| path.strip_prefix(key).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
    list.as_array().into_iter().flatten().filter(move |t| within(text(&t["path"])))
}

fn argument(page: &mut Page, key: &str, value: &Value, request: &Value, me: &Me) {
    let single = |v: &Value| !(v.is_array() || v.is_object() || v.is_null());
    let targets: Vec<&Value> = targets(request, key).collect();
    let others: Vec<&Value> = in_argument(&request["others"], key).collect();
    page.line(format_args!("  {}:", name(key)));
    match value.as_array() {
        Some(items) if items.is_empty() => page.line("      (an empty list)"),
        // Every item is one value, so the first target belongs to the first item, and so on.
        Some(items) if items.iter().all(single) => {
            for (i, item) in items.iter().enumerate() {
                page.line(format_args!("    {} of {}", i + 1, items.len()));
                one(page, key, item, targets.get(i).copied(), request, me);
                others.get(i).copied().iter().for_each(|other| wrote(page, other, request));
            }
        }
        None if single(value) => {
            one(page, key, value, targets.first().copied(), request, me);
            others.first().copied().iter().for_each(|other| wrote(page, other, request));
        }
        _ => {
            page.quoted(value, !targets.is_empty());
            if !others.is_empty() {
                wrote(page, &Value::Null, request);
            }
            for filled in request["from_file"].as_array().into_iter().flatten().filter(|path| text(path).starts_with(&format!("{key}."))) {
                page.line(format_args!("      {} is from the supplier file.", plain(text(filled))));
            }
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
        let by = match (facts["added_by"].as_str(), facts["added_by_other"].as_str()) {
            (Some(by), _) => format!("added by {}", plain(by)),
            (_, Some(other)) => format!("added by {}\n      That name is not on the list of staff.", plain(other)),
            _ => "nobody is recorded as adding it".into(),
        };
        page.line(format_args!("      On the supplier file, {by}"));
    }
    if let Some(target) = target {
        origin(page, &target["route"], on_file);
    }
    if request["unseen"].as_array().is_some_and(|all| all.iter().any(|unseen| unseen == path)) {
        page.line("      Your yes is for this name, not for what is in it.\n      Open it yourself before you say yes.");
    }
}

/// Who wrote a value that does not say where something goes, such as a name or a message.
fn wrote(page: &mut Page, other: &Value, request: &Value) {
    if request["from_file"].as_array().is_some_and(|all| all.contains(&other["path"])) {
        return page.line("      From the supplier file.");
    }
    let route = &other["route"];
    if route.as_array().is_some_and(|steps| steps.iter().any(|step| step["how"] == "returned")) {
        return origin(page, route, false);
    }
    let agent = page.agent.clone();
    page.line(format_args!("      {agent} wrote this."));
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
            (_, "part") => format!("{who} read a longer number that holds it with {tool}, written by {writer}"),
            (_, "repeated") => format!("{tool} repeated what {who} had sent it"),
            (_, "sent") => format!("{who} used it with {tool}"),
            _ => tool.clone(),
        };
        let when = step["at"].as_i64().map(|_| format!(", {}", since(&step["at"], page.now))).unwrap_or_default();
        page.line(format_args!("      - {line}{when}"));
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
        let mut page = Page { text: String::new(), width: WIDTH, now: 0, agent: "A".into() };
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
