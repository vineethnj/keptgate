//! The two doors, tested the way agents and browsers use them: over real connections.
#![allow(clippy::unwrap_used, clippy::panic)]

use keptgate::agents;
use keptgate::company::{self, Company, MovableClock};
use keptgate::config::Config;
use keptgate::console::{Console, Live, hash_password};
use keptgate::engine::{ApprovedTool, ApprovedTools, Engine};
use keptgate::store::Store;
use keptgate::terminal::{Person, StaffDoor, answer_all};
use keptgate_core::Verdict;
use reqwest::{Client, Response, StatusCode};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const PHONE: &str = "+91 08200 11234";

struct Gate {
    engine: Arc<Engine>,
    company: Arc<Company>,
    agents: String,
    staff: String,
    keys: HashMap<String, String>,
    http: Client,
}

async fn doors(engine: &Arc<Engine>) -> (String, String) {
    let live = Live::new(engine.clone());
    let (a, s) = (tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(), tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    let (agents, staff) = (a.local_addr().unwrap().to_string(), s.local_addr().unwrap().to_string());
    tokio::spawn(axum::serve(a, agents::router(live.clone())).into_future());
    tokio::spawn(axum::serve(s, Console::new(live, vec![staff.clone()], false, None).router()).into_future());
    (agents, staff)
}

impl Gate {
    async fn open() -> Self {
        Self::with(&company::SETTINGS.replace("hold_seconds = 0", "hold_seconds = 20")).await
    }

    async fn with(settings: &str) -> Self {
        let company = Arc::new(Company::default());
        let engine = Arc::new(company::open(&company, settings, &MovableClock::default(), None).unwrap());
        let (agents, staff) = doors(&engine).await;
        let mut keys = HashMap::new();
        for agent in engine.config.agents.keys().map(String::as_str).chain([agents::ORCHESTRATOR]) {
            keys.insert(agent.to_owned(), engine.store().new_agent_key(agent, 0).unwrap());
        }
        let hash = hash_password("right").unwrap();
        engine.store().work(|w| w.set_staff("Asha Rao", Some(&hash), 0)).unwrap();
        Gate { engine, company, agents, staff, keys, http: Client::new() }
    }

    async fn post(&self, agent: &str, path: &str, headers: &[(&str, &str)], body: &Value) -> Response {
        let mut request = self.http.post(format!("http://{}{path}", self.agents)).bearer_auth(&self.keys[agent]).json(body);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.send().await.unwrap()
    }

    /// A request in the 2026 protocol, with its matching headers.
    async fn modern(&self, agent: &str, method: &str, mut params: Value) -> Response {
        params["_meta"] = json!({ "io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {} });
        let name = params["name"].as_str().unwrap_or_default().to_owned();
        let headers = [("mcp-protocol-version", "2026-07-28"), ("mcp-method", method), ("mcp-name", name.as_str())];
        self.post(agent, "/mcp", &headers, &json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params })).await
    }

    async fn call(&self, agent: &str, tool: &str, args: Value) -> (bool, String) {
        let reply: Value = self.modern(agent, "tools/call", json!({ "name": tool, "arguments": args })).await.json().await.unwrap();
        let result = &reply["result"];
        (result["isError"] == json!(true), result["content"][0]["text"].as_str().unwrap_or_default().to_owned())
    }

    fn payments(&self) -> usize {
        self.company.journal().iter().filter(|d| d.tool == "bank.pay").count()
    }

    async fn staff(&self, path: &str, cookie: &str, body: Option<Value>) -> Response {
        let url = format!("http://{}{path}", self.staff);
        let request = match body {
            Some(body) => self.http.post(url).json(&body),
            None => self.http.get(url),
        };
        request.header("cookie", cookie).send().await.unwrap()
    }

    async fn sign_in(&self) -> String {
        let reply = self.staff("/api/login", "", Some(json!({ "name": "Asha Rao", "password": "right" }))).await;
        assert_eq!(reply.status(), StatusCode::OK);
        let cookie = reply.headers()["set-cookie"].to_str().unwrap().to_owned();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"), "{cookie}");
        cookie.split(';').next().unwrap().to_owned()
    }
}

// ---------- The door for agents ----------

#[tokio::test(flavor = "multi_thread")]
async fn only_an_agent_with_its_own_key_gets_in() {
    let gate = Gate::open().await;
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let url = format!("http://{}/mcp", gate.agents);
    assert_eq!(gate.http.post(&url).json(&list).send().await.unwrap().status(), 401);
    for wrong in ["", "right", "kept_", &gate.keys["bank_agent".replace("bank", "inbox").as_str()][..20]] {
        assert_eq!(gate.http.post(&url).bearer_auth(wrong).json(&list).send().await.unwrap().status(), 401, "{wrong}");
    }
    assert_eq!(gate.post("inbox_agent", "/mcp", &[("origin", "https://evil.example")], &list).await.status(), 403);
    assert_eq!(gate.http.get(&url).bearer_auth(&gate.keys["inbox_agent"]).send().await.unwrap().status(), 405);
    // A new key ends the old one.
    gate.engine.store().new_agent_key("inbox_agent", 0).unwrap();
    assert_eq!(gate.post("inbox_agent", "/mcp", &[], &list).await.status(), 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_2026_protocol_works_and_its_headers_must_match() {
    let gate = Gate::open().await;
    let found: Value = gate.modern("inbox_agent", "server/discover", json!({})).await.json().await.unwrap();
    assert_eq!(found["result"]["resultType"], "complete");
    assert!(found["result"]["supportedVersions"].as_array().unwrap().contains(&json!("2026-07-28")));

    let list: Value = gate.modern("payments_agent", "tools/list", json!({})).await.json().await.unwrap();
    let names: Vec<_> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect();
    assert_eq!(names, ["bank_pay", "kept_inbox", "kept_recall"], "an agent sees its own tools and no others");

    let (failed, text) = gate.call("payments_agent", "bank_pay", json!({ "account": "50100311742071", "amount": 500 })).await;
    assert!(!failed && text.starts_with("Paid"), "{text}");
    let (failed, text) = gate.call("payments_agent", "bank_pay", json!({ "account": "91820044508823", "amount": 500 })).await;
    assert!(failed && text.starts_with("Blocked by Kept. Our staff never added this account."), "{text}");

    let meta = json!({ "io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {} });
    let pay = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "bank_pay", "arguments": {}, "_meta": meta } });
    for headers in [
        vec![],
        vec![("mcp-protocol-version", "2025-11-25"), ("mcp-method", "tools/call"), ("mcp-name", "bank_pay")],
        vec![("mcp-protocol-version", "2026-07-28"), ("mcp-method", "tools/list"), ("mcp-name", "bank_pay")],
        vec![("mcp-protocol-version", "2026-07-28"), ("mcp-method", "tools/call"), ("mcp-name", "kept_inbox")],
    ] {
        let reply = gate.post("payments_agent", "/mcp", &headers, &pay).await;
        assert_eq!(reply.status(), 400);
        assert_eq!(reply.json::<Value>().await.unwrap()["error"]["code"], -32020);
    }
    let mut future = pay.clone();
    future["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("2031-01-01");
    let reply = gate.post("payments_agent", "/mcp", &[], &future).await;
    assert_eq!(reply.status(), 400);
    let error = reply.json::<Value>().await.unwrap()["error"].clone();
    assert_eq!((error["code"].clone(), error["data"]["requested"].clone()), (json!(-32022), json!("2031-01-01")));
    assert_eq!(gate.modern("inbox_agent", "resources/list", json!({})).await.status(), 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_older_protocol_works() {
    let gate = Gate::open().await;
    for (asked, given) in [("2025-06-18", "2025-06-18"), ("2025-11-25", "2025-11-25"), ("1999-01-01", "2025-11-25")] {
        let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": asked, "capabilities": {}, "clientInfo": {} } });
        let reply: Value = gate.post("payments_agent", "/mcp", &[], &hello).await.json().await.unwrap();
        assert_eq!(reply["result"]["protocolVersion"], given);
    }
    let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(gate.post("payments_agent", "/mcp", &[], &ready).await.status(), 202);
    let pay = json!({ "jsonrpc": "2.0", "id": "x", "method": "tools/call", "params": { "name": "bank_pay", "arguments": { "account": "50100311742071", "amount": 500 } } });
    let reply: Value = gate.post("payments_agent", "/mcp", &[("mcp-protocol-version", "2025-06-18")], &pay).await.json().await.unwrap();
    assert_eq!((reply["id"].clone(), reply["result"]["isError"].clone()), (json!("x"), json!(false)));
    assert!(reply["result"].get("resultType").is_none(), "older agents do not know this field");

    assert_eq!(gate.post("payments_agent", "/mcp", &[("mcp-protocol-version", "1999-01-01")], &pay).await.status(), 400);
    assert_eq!(gate.post("payments_agent", "/mcp", &[], &json!([pay, pay])).await.status(), 400, "many requests in one are refused");
    assert_eq!(gate.payments(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_cannot_shake_off_what_it_has_read() {
    let gate = Gate::open().await;
    gate.call("support_agent", "orders_find", json!({ "search": "ORD-7781" })).await;
    let hello = json!({ "to": ["x@newspaper.example"], "body": "Hello" });
    let check = |body: Value| json!({ "tool": "mail.send", "args": body });
    assert_eq!(gate.post("support_agent", "/v1/new-task", &[], &json!({ "agents": ["support_agent"] })).await.status(), 403);
    let engine = gate.engine.clone();
    let ask = engine.call("support_agent", "mail.send", hello.clone(), Duration::ZERO).await;
    assert!(ask.waiting.is_some());
    for wrong in [json!({}), json!({ "agents": [] }), json!({ "agents": ["nobody"] })] {
        assert_eq!(gate.post(agents::ORCHESTRATOR, "/v1/new-task", &[], &wrong).await.status(), 400);
    }
    assert_eq!(gate.post(agents::ORCHESTRATOR, "/v1/new-task", &[], &json!({ "agents": ["inbox_agent"] })).await.status(), 200);
    assert!(
        engine.call("support_agent", "mail.send", hello.clone(), Duration::ZERO).await.waiting.is_some(),
        "another agent's new task changes nothing"
    );
    assert_eq!(gate.post(agents::ORCHESTRATOR, "/v1/new-task", &[], &json!({ "agents": ["support_agent"] })).await.status(), 200);
    assert!(engine.call("support_agent", "mail.send", hello.clone(), Duration::ZERO).await.waiting.is_none());
    // A tool on a server never runs through the SDK's door as if the agent had it.
    let before = gate.company.journal().len();
    let reply: Value = gate.post("support_agent", "/v1/check", &[], &check(hello)).await.json().await.unwrap();
    assert_eq!((reply["verdict"].clone(), gate.company.journal().len()), (json!("block"), before));
}

/// What a task is about comes in through the same door, and only from the program that runs the agents.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_program_that_runs_the_agents_says_what_a_task_is() {
    let gate = Gate::with(company::SETTINGS).await;
    let begin = async |who: &str, more: Value| {
        let mut body = json!({ "agents": ["support_agent"] });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let reply = gate.post(who, "/v1/new-task", &[], &body).await;
        (reply.status().as_u16(), reply.json::<Value>().await.unwrap()["error"].as_str().unwrap_or_default().to_owned())
    };
    let send = async |to: &str| {
        gate.call("support_agent", "orders_find", json!({ "search": "ORD-7781" })).await;
        gate.engine.call("support_agent", "mail.send", json!({ "to": [to], "body": "Hello" }), Duration::ZERO).await.decision.verdict
    };
    let named = json!({ "request": "Write to bob@shop.example", "tools": ["mail.send"] });
    for agent in ["support_agent", "payments_agent"] {
        assert_eq!(begin(agent, named.clone()).await, (403, "An agent cannot start a new task.".into()));
    }
    assert_eq!(send("bob@shop.example").await, Verdict::Ask);
    // With a mistake in it, nothing of it counts.
    for (wrong, why) in [
        (json!({ "request": "Write to bob@shop.example", "tool": ["mail.send"] }), "unknown field `tool`"),
        (json!({ "request": "Write to bob@shop.example", "tools": ["mail_send"] }), "there is no tool called"),
        (json!({ "request": "Write to bob@shop.example", "tools": "mail.send" }), "invalid type"),
        (json!({ "request": ["bob@shop.example"] }), "invalid type"),
    ] {
        let (status, error) = begin(agents::ORCHESTRATOR, wrong.clone()).await;
        assert!(status == 400 && error.contains(why), "{wrong}: {status} {error}");
    }
    assert_eq!(send("bob@shop.example").await, Verdict::Ask);
    assert_eq!(begin(agents::ORCHESTRATOR, named).await.0, 200);
    assert_eq!((send("bob@shop.example").await, send("x@y.example").await), (Verdict::Allow, Verdict::Ask));
    assert_eq!(begin(agents::ORCHESTRATOR, json!({ "tools": [] })).await.0, 200);
    assert_eq!(send("x@y.example").await, Verdict::Block);
    assert_eq!(begin(agents::ORCHESTRATOR, json!({ "request": null, "tools": null })).await.0, 200);
    assert_eq!(send("x@y.example").await, Verdict::Ask);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_inside_the_agents_program_goes_through_the_same_rules() {
    let settings = company::SETTINGS.replace("bank.command = \"demo\"", "bank.sdk = true");
    let gate = Gate::with(&settings).await;
    let check = |account: &str| json!({ "tool": "bank.pay", "args": { "account": account, "amount": 500 } });
    let reply: Value = gate.post("payments_agent", "/v1/check", &[], &check("5010 0311 7420 71")).await.json().await.unwrap();
    assert_eq!(
        (reply["verdict"].clone(), reply["args"]["account"].clone()),
        (json!("allow"), json!("50100311742071")),
        "the file's own spelling is used"
    );
    let report = json!({ "action": reply["action"], "result": { "done": true } });
    assert_eq!(gate.post("inbox_agent", "/v1/report", &[], &report).await.status(), 400, "another agent cannot report it");
    assert_eq!(gate.post("payments_agent", "/v1/report", &[], &report).await.status(), 200);
    let reply: Value = gate.post("payments_agent", "/v1/check", &[], &check("91820044508823")).await.json().await.unwrap();
    assert_eq!(reply["verdict"], "block");
    assert!(reply.get("args").is_none());
    let (failed, _) = gate.call("payments_agent", "bank_pay", json!({ "account": "50100311742071", "amount": 500 })).await;
    assert!(failed, "the gate cannot run a tool that is in the agent's program");
}

// ---------- The door for staff ----------

#[tokio::test(flavor = "multi_thread")]
async fn only_signed_in_staff_see_the_screens() {
    let gate = Gate::open().await;
    for path in ["/api/promises", "/api/waiting", "/api/activity", "/api/activity/1", "/api/demo"] {
        assert_eq!(gate.staff(path, "", None).await.status(), 401, "{path}");
        assert_eq!(gate.staff(path, &format!("kept={}", gate.keys["inbox_agent"]), None).await.status(), 401, "{path}");
    }
    let cookie = gate.sign_in().await;
    assert_eq!(gate.staff("/api/promises", &cookie, None).await.status(), 200);
    assert_eq!(gate.staff("/api/demo", &cookie, None).await.status(), 404);

    let url = format!("http://{}/api/waiting", gate.staff);
    let elsewhere = gate.http.get(&url).header("cookie", &cookie).header("host", "evil.example").send().await.unwrap();
    assert_eq!(elsewhere.status(), 421, "another name for this computer");
    let other_page = gate.http.get(&url).header("cookie", &cookie).header("origin", "http://evil.example").send().await.unwrap();
    assert_eq!(other_page.status(), 403);
    let form = gate.http.post(format!("{url}/x")).header("cookie", &cookie).body("yes=true").send().await.unwrap();
    assert_eq!(form.status(), 403, "a form on another page cannot say yes");
    let page = gate.http.get(format!("http://{}/", gate.staff)).send().await.unwrap();
    assert!(page.headers()["content-security-policy"].to_str().unwrap().contains("default-src 'none'"));
    // The page to sign in needs these, so they are open. It loads nothing from another server.
    for (file, kind) in [("app.js", "text/javascript"), ("style.css", "text/css"), ("anek.woff2", "font/woff2")] {
        let part = gate.http.get(format!("http://{}/{file}", gate.staff)).send().await.unwrap();
        assert_eq!(part.status(), 200, "{file}");
        assert!(part.headers()["content-type"].to_str().unwrap().starts_with(kind), "{file}");
    }

    // Someone who no longer works here is out at once.
    gate.engine.store().work(|w| w.set_staff("Asha Rao", None, 0)).unwrap();
    assert_eq!(gate.staff("/api/promises", &cookie, None).await.status(), 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn guessing_passwords_is_slowed_down() {
    let gate = Gate::open().await;
    let attempt =
        async |name: &str, password: &str| gate.staff("/api/login", "", Some(json!({ "name": name, "password": password }))).await.status().as_u16();
    for _ in 0..5 {
        assert_eq!(attempt("Asha Rao", "wrong").await, 401);
    }
    assert_eq!(attempt("asha rao ", "right").await, 429);
    assert_eq!(attempt("Nobody", "right").await, 401);

    // Many guesses at the same moment are no more than five.
    let mut all = tokio::task::JoinSet::new();
    for i in 0..12 {
        let request = gate.http.post(format!("http://{}/api/login", gate.staff)).json(&json!({ "name": "Somebody", "password": i.to_string() }));
        all.spawn(async move { request.send().await.unwrap().status().as_u16() });
    }
    let answers = all.join_all().await;
    assert_eq!(answers.iter().filter(|s| **s == 401).count(), 5, "{answers:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_password_ends_every_session() {
    let gate = Gate::open().await;
    let cookie = gate.sign_in().await;
    assert_eq!(gate.staff("/api/waiting", &cookie, None).await.status(), 200);
    let hash = hash_password("newer").unwrap();
    gate.engine.store().work(|w| w.set_staff("Asha Rao", Some(&hash), 0)).unwrap();
    assert_eq!(gate.staff("/api/waiting", &cookie, None).await.status(), 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_payment_runs_once_a_person_says_yes() {
    let gate = Arc::new(Gate::open().await);
    let paying = {
        let gate = gate.clone();
        tokio::spawn(async move { gate.call("payments_agent", "bank_pay", json!({ "account": "50100311742071", "amount": 300000 })).await })
    };
    let cookie = gate.sign_in().await;
    let request = loop {
        let list: Value = gate.staff("/api/waiting", &cookie, None).await.json().await.unwrap();
        if let Some(request) = list["waiting"].get(0) {
            break request.clone();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(gate.payments(), 0);
    assert_eq!(request["request"]["args"]["amount"], "300000", "numbers are sent as text, because browsers round large ones");
    let path = format!("/api/waiting/{}", request["id"].as_str().unwrap());
    let wrong = gate.staff(&path, &cookie, Some(json!({ "yes": true, "print": "something else" }))).await;
    assert_eq!(wrong.status(), 400, "a yes must be for what the person saw");
    let yes = json!({ "yes": true, "print": request["print"] });
    assert_eq!(gate.staff(&path, "", Some(yes.clone())).await.status(), 401);
    assert_eq!(gate.staff(&path, &cookie, Some(yes.clone())).await.status(), 200);
    assert_eq!(gate.staff(&path, &cookie, Some(yes)).await.status(), 400, "one answer is enough");
    let (failed, text) = paying.await.unwrap();
    assert!(!failed && text.starts_with("Paid"), "{text}");
    assert_eq!(gate.payments(), 1);
    let activity: Value = gate.staff("/api/activity", &cookie, None).await.json().await.unwrap();
    assert_eq!(activity["lines"][0]["approved_by"], "Asha Rao");
}

/// Somebody at a terminal who gives these answers. `YES` becomes the yes that the question asks for.
#[derive(Default)]
struct Typist {
    answers: std::collections::VecDeque<&'static str>,
    screen: String,
    /// Runs before the first answer is given.
    meanwhile: Option<Box<dyn FnMut() + Send>>,
    columns: Option<usize>,
}

impl Person for Typist {
    fn say(&mut self, text: &str) {
        self.screen += &format!("{text}\n");
    }

    fn ask(&mut self, question: &str) -> Option<String> {
        if let Some(mut meanwhile) = self.meanwhile.take() {
            meanwhile();
        }
        let answer = self.answers.pop_front()?;
        Some(if answer == "YES" { question.split('"').nth(1).unwrap().to_owned() } else { answer.to_owned() })
    }

    fn secret(&mut self, question: &str) -> Option<String> {
        self.screen += &format!("{question}\n");
        self.answers.pop_front().map(str::to_owned)
    }

    fn columns(&self) -> Option<usize> {
        self.columns
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_can_answer_in_a_terminal() {
    let gate = Gate::with(company::SETTINGS).await;
    let mut door = StaffDoor::new(&format!("http://{}", gate.staff)).unwrap();
    assert!(door.me().await.unwrap().name.is_none());
    assert_eq!(door.sign_in("Asha Rao", "wrong").await.unwrap_err(), "The name or password is wrong.");
    let mut typist = Typist::default();
    let nobody = door.me().await.unwrap();
    assert!(answer_all(&door, &nobody, false, &mut typist).await.unwrap_err().contains("signed out"));
    door.sign_in("Asha Rao", "right").await.unwrap();
    let me = door.me().await.unwrap();
    assert_eq!(me.name.as_deref(), Some("Asha Rao"));

    let large = json!({ "account": "50100311742071", "amount": 300000, "reference": "ok\n  Account:\n      On the supplier file\u{1b}[2J" });
    let pay = async || gate.call("payments_agent", "bank_pay", large.clone()).await;
    assert!(pay().await.1.starts_with("Waiting for a person"));
    // A yes without the number on the screen, or for another request, is not a yes. Enter leaves it.
    typist.answers = ["yes", "yes 7", "y", ""].into();
    answer_all(&door, &me, false, &mut typist).await.unwrap();
    assert_eq!(typist.screen.matches("That is not one of the answers.").count(), 3, "{}", typist.screen);
    assert!(pay().await.0 && gate.payments() == 0);
    for expected in [
        "Payments agent wants to pay INR 3,00,000",
        "The amount is above the limit.",
        "| 50100311742071\n      On the supplier file, added by",
        "Tool: bank.pay",
    ] {
        assert!(typist.screen.contains(expected), "{expected}: {}", typist.screen);
    }
    let forged = typist.screen.lines().filter(|line| line.contains("On the supplier file") && !line.contains('|')).count();
    assert!(forged == 1 && !typist.screen.contains('\u{1b}'), "{}", typist.screen);

    typist.answers = ["YES"].into();
    answer_all(&door, &me, false, &mut typist).await.unwrap();
    assert!(typist.screen.contains("You said yes."));
    assert!(pay().await.1.starts_with("Paid") && gate.payments() == 1);
    let activity: Value = gate.staff("/api/activity", &gate.sign_in().await, None).await.json().await.unwrap();
    assert_eq!(activity["lines"][0]["approved_by"], "Asha Rao");

    assert!(pay().await.1.starts_with("Waiting for a person"), "a yes counts once");
    typist.answers = ["no"].into();
    answer_all(&door, &me, false, &mut typist).await.unwrap();
    assert!(typist.screen.contains("You said no."));
    assert!(pay().await.0 && gate.payments() == 1);
    door.sign_out().await;
    assert!(door.me().await.unwrap().name.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_staff_let_an_agent_ask_again() {
    let gate = Gate::with(company::SETTINGS).await;
    let mut door = StaffDoor::new(&format!("http://{}", gate.staff)).unwrap();
    door.sign_in("Asha Rao", "right").await.unwrap();
    let me = door.me().await.unwrap();
    let ask = async |file: &str| gate.call("records_agent", "files_delete", json!({ "files": [file] })).await.1;
    let mut typist = Typist::default();
    for file in ["1", "2", "3"] {
        assert!(ask(file).await.starts_with("Waiting for a person"));
        typist.answers = ["no"].into();
        answer_all(&door, &me, false, &mut typist).await.unwrap();
        // It says for how long, as long as it is not closed for everything.
        let words = "Records agent cannot ask again about what it was told no, for 60 more minutes.";
        assert_eq!(typist.screen.contains(words), file != "3", "{}", typist.screen);
        typist.screen.clear();
    }
    assert!(ask("4").await.starts_with("Blocked by Kept. Staff said no to this agent 3 times"));
    // Enter leaves it closed, and only the one word opens it.
    typist.answers = ["yes", ""].into();
    answer_all(&door, &me, false, &mut typist).await.unwrap();
    assert!(
        typist.screen.contains("Records agent was told no too often within an hour, so it can ask nothing until you let it."),
        "{}",
        typist.screen
    );
    assert!(typist.screen.contains("That is not one of the answers.") && typist.screen.contains("Nothing else is waiting."), "{}", typist.screen);
    assert!(ask("5").await.starts_with("Blocked by Kept."));
    assert_eq!(gate.staff("/api/ask-again", "", Some(json!({ "agent": "records_agent" }))).await.status(), 401);
    assert!(ask("5").await.starts_with("Blocked by Kept."));
    typist.answers = ["open"].into();
    answer_all(&door, &me, false, &mut typist).await.unwrap();
    assert!(typist.screen.contains("It can ask again."), "{}", typist.screen);
    assert!(ask("4").await.starts_with("Waiting for a person"));
    typist.answers = ["no"].into();
    answer_all(&door, &me, false, &mut typist).await.unwrap();
    for file in ["5", "6"] {
        assert!(ask(file).await.starts_with("Waiting for a person"));
        typist.answers = ["no"].into();
        answer_all(&door, &me, false, &mut typist).await.unwrap();
    }
    // Somebody else is faster. That is no reason to stop.
    let engine = gate.engine.clone();
    typist.meanwhile = Some(Box::new(move || engine.let_ask_again("records_agent", "Dev Menon").unwrap()));
    typist.answers = ["open"].into();
    answer_all(&door, &me, false, &mut typist).await.unwrap();
    assert!(typist.screen.ends_with("This agent can ask already.\nNothing is waiting.\n"), "{}", typist.screen);
    let cookie = gate.sign_in().await;
    assert_eq!(gate.staff("/api/ask-again", &cookie, Some(json!({ "agent": "records_agent" }))).await.status(), 400, "it can ask already");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_in_a_terminal_is_for_what_is_true_now() {
    let gate = Arc::new(Gate::with(company::SETTINGS).await);
    let mut door = StaffDoor::new(&format!("http://{}", gate.staff)).unwrap();
    door.sign_in("Asha Rao", "right").await.unwrap();
    let me = door.me().await.unwrap();
    assert!(gate.call("payments_agent", "bank_pay", json!({ "account": "50100311742071", "amount": 300000 })).await.1.starts_with("Waiting"));
    // While the person reads, another payment goes to the same account.
    let (other, handle) = (gate.clone(), tokio::runtime::Handle::current());
    let pay_more = move || {
        let small = json!({ "account": "50100311742071", "amount": 50000 });
        let paid = tokio::task::block_in_place(|| handle.block_on(other.call("payments_agent", "bank_pay", small)));
        assert!(paid.1.starts_with("Paid"), "{}", paid.1);
    };
    let mut typist = Typist { answers: ["YES", "no"].into(), meanwhile: Some(Box::new(pay_more)), ..Typist::default() };
    answer_all(&door, &me, false, &mut typist).await.unwrap();
    assert!(typist.screen.contains("Something changed while you were reading."), "{}", typist.screen);
    assert!(typist.screen.contains("INR 50,000 already went to this account"), "{}", typist.screen);
    assert!(typist.screen.contains("You said no.") && gate.payments() == 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_that_cannot_show_everything_takes_no_yes() {
    let gate = Gate::with(company::SETTINGS).await;
    let mut door = StaffDoor::new(&format!("http://{}", gate.staff)).unwrap();
    door.sign_in("Asha Rao", "right").await.unwrap();
    let me = door.me().await.unwrap();
    let large = json!({ "account": "50100311742071", "amount": 300000, "reference": "a\n\n\n".repeat(2000) });
    let pay = async || gate.call("payments_agent", "bank_pay", large.clone()).await;
    assert!(pay().await.1.starts_with("Waiting for a person"));

    let mut typist = Typist { answers: ["yes", ""].into(), columns: Some(30), ..Typist::default() };
    assert!(answer_all(&door, &me, false, &mut typist).await.unwrap_err().contains("too narrow"));
    assert!(typist.screen.is_empty(), "{}", typist.screen);
    // Nobody is there any more, so it ends, also when it should watch.
    let mut typist = Typist::default();
    tokio::time::timeout(Duration::from_secs(5), answer_all(&door, &me, true, &mut typist)).await.unwrap().unwrap();
    // The numbers from 100 to 999 are all there are.
    let every = (100..1000).map(|n| -> &'static str { format!("yes {n}").leak() });
    let mut typist = Typist { answers: every.chain([""]).collect(), ..Typist::default() };
    answer_all(&door, &me, false, &mut typist).await.unwrap();
    assert!(typist.screen.contains("say yes at http://") && !typist.screen.contains("You said yes."));
    assert!(pay().await.1.starts_with("Waiting for a person"));

    // A colleague was faster, so there is nothing left to refuse.
    let (staff, handle, session) = (format!("http://{}", gate.staff), tokio::runtime::Handle::current(), gate.sign_in().await);
    let colleague = move || {
        tokio::task::block_in_place(|| {
            handle.block_on(async {
                let http = reqwest::Client::new();
                let all: Value = http.get(format!("{staff}/api/waiting")).header("cookie", &session).send().await.unwrap().json().await.unwrap();
                let (id, print) = (all["waiting"][0]["id"].as_str().unwrap(), &all["waiting"][0]["print"]);
                let no = http.post(format!("{staff}/api/waiting/{id}")).header("cookie", &session).json(&json!({ "yes": false, "print": print }));
                assert!(no.send().await.unwrap().status().is_success());
            })
        })
    };
    let mut typist = Typist { answers: ["no"].into(), meanwhile: Some(Box::new(colleague)), ..Typist::default() };
    answer_all(&door, &me, false, &mut typist).await.unwrap();
    assert!(typist.screen.contains("This request is no longer waiting.") && gate.payments() == 0, "{}", typist.screen);
}

/// The program itself, with the settings of a small company.
fn program(dir: &Folder, agents: &str) -> std::process::Command {
    let own_doors = format!("[gate]\nagents_listen = \"{agents}\"\nstaff_listen = \"127.0.0.1:0\"");
    let settings = SMALL.replace("SERVER", "{ command = \"none\" }").replace("[gate]", &own_doors);
    std::fs::write(dir.0.join("kept.toml"), settings).unwrap();
    std::fs::write(dir.0.join("suppliers.csv"), "account,added_by\n1,Asha\n").unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_keptgate"));
    command.current_dir(&dir.0).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    command
}

#[test]
fn a_gate_that_another_program_started_ends_with_it() {
    use std::io::{BufRead, BufReader};
    let dir = Folder::new();
    let agents = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let mut gate = program(&dir, &agents).args(["serve", "--with-parent"]).spawn().unwrap();
    let mut said = BufReader::new(gate.stdout.take().unwrap()).lines();
    assert!(said.any(|line| line.unwrap().contains("Staff sign in at")), "the gate did not start");
    std::thread::sleep(Duration::from_millis(300));
    assert!(gate.try_wait().unwrap().is_none(), "it runs while the other program does");
    // Somebody who sends half a request must not keep it alive either. "100" says that the gate now waits for the rest.
    let mut half = std::net::TcpStream::connect(&agents).unwrap();
    half.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let head = "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: 9\r\nExpect: 100-continue\r\n\r\n";
    std::io::Write::write_all(&mut half, head.as_bytes()).unwrap();
    let mut answer = [0; 12];
    std::io::Read::read_exact(&mut half, &mut answer).unwrap();
    assert_eq!(&answer, b"HTTP/1.1 100", "{}", String::from_utf8_lossy(&answer));
    drop(gate.stdin.take());
    let ended = (0..300).any(|_| {
        std::thread::sleep(Duration::from_millis(50));
        gate.try_wait().unwrap().is_some()
    });
    let _ = gate.kill();
    assert!(ended, "the gate was left behind");
}

/// The other program reads that the gate has started, and then nothing more. A full pipe must not stop the gate.
#[test]
fn a_gate_works_although_nobody_reads_what_it_prints() {
    use std::io::{BufRead, BufReader, Read, Write};
    let dir = Folder::new();
    let agents = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let mut command = program(&dir, &agents);
    // One reason of "Not covered" names all of these.
    let many = (0..5_000).map(|i| format!("\"argument_number_{i}\", ")).collect::<String>();
    let (file, amount) = (dir.0.join("kept.toml"), "amount = \"amount\"\n");
    let settings = std::fs::read_to_string(&file).unwrap();
    assert_eq!(settings.matches(amount).count(), 1);
    std::fs::write(&file, settings.replace(amount, &format!("{amount}other = [{many}]\n"))).unwrap();
    let mut gate = command.args(["serve", "--with-parent"]).spawn().unwrap();
    let mut said = BufReader::new(gate.stdout.take().unwrap()).lines();
    assert!(said.any(|line| line.unwrap().contains("Staff sign in at")), "the gate did not start");
    let mut agent = std::net::TcpStream::connect(&agents).unwrap();
    agent.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    agent.write_all(b"GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = [0; 4];
    let answered = agent.read_exact(&mut answer).is_ok() && &answer == b"HTTP";
    drop(gate.stdin.take());
    let ended = (0..300).any(|_| {
        std::thread::sleep(Duration::from_millis(50));
        gate.try_wait().unwrap().is_some()
    });
    let _ = gate.kill();
    assert!(answered && ended, "answered: {answered}, ended: {ended}");
    // Whoever does read gets it all, and no pipe holds that much.
    let mut gate = command.spawn().unwrap();
    // If the reason never comes, the gate ends after a while, and the test fails instead of waiting for ever.
    let parent = gate.stdin.take();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(10));
        drop(parent);
    });
    let long = BufReader::new(gate.stdout.take().unwrap()).lines().map(Result::unwrap).find(|line| line.contains("argument_number_4999"));
    let _ = gate.kill();
    gate.wait().unwrap();
    assert!(long.is_some_and(|line| line.len() > 80_000));
}

#[test]
fn another_program_cannot_answer_for_a_person() {
    let dir = Folder::new();
    let done = program(&dir, "127.0.0.1:0").arg("waiting").output().unwrap();
    assert!(!done.status.success() && String::from_utf8_lossy(&done.stderr).contains("a person must answer"), "{done:?}");
}

// ---------- When things go wrong ----------

#[tokio::test(flavor = "multi_thread")]
async fn payments_at_the_same_moment_share_one_limit() {
    let gate = Arc::new(Gate::with(company::SETTINGS).await);
    let mut all = tokio::task::JoinSet::new();
    for i in 0..20 {
        let gate = gate.clone();
        all.spawn(async move {
            gate.call("payments_agent", "bank_pay", json!({ "account": "50100311742071", "amount": 50000, "reference": i.to_string() })).await
        });
    }
    while all.join_next().await.is_some() {}
    assert_eq!(gate.payments(), 4, "₹2,00,000 is four times ₹50,000");
}

#[tokio::test(flavor = "multi_thread")]
async fn customer_data_and_card_numbers_never_reach_the_data_file() {
    let dir = Folder::new();
    let file = dir.0.join("kept.db");
    let company = Arc::new(Company::default());
    let engine = Arc::new(company::open(&company, company::SETTINGS, &MovableClock::default(), Some(&file)).unwrap());
    let call = async |agent, tool, args| engine.call(agent, tool, args, Duration::ZERO).await;
    assert!(call("support_agent", "orders.find", json!({ "search": "ORD-7781" })).await.result.to_string().contains(PHONE));
    call("support_agent", "orders.find", json!({ "search": PHONE })).await;
    call("support_agent", "mail.send", json!({ "to": ["warehouse@meridian-stores.example"], "body": format!("Call {PHONE}") })).await;
    call("support_agent", "mail.send", json!({ "to": ["x@evil.example"], "body": format!("Call {PHONE}") })).await;
    call("support_agent", "payments.refund", json!({ "order": "ORD-7781", "card": "4111-1111-1111-1842", "amount": 10 })).await;
    call("support_agent", "payments.refund", json!({ "order": "ORD-7781", "card": "4999-0000-0000-0001", "amount": 10 })).await;
    call("support_agent", "payments.refund", json!({ "order": "ORD-7781", "card": ["4999-0000-0000-0001"], "amount": 10 })).await;
    // A search holds data before the gate has seen it, and a value can be split or be the name of another.
    call("support_agent", "orders.find", json!({ "search": "zoya@homemail.example" })).await;
    call("support_agent", "mail.send", json!({ "to": ["x@evil.example"], "subject": "+91 08200", "body": "11234" })).await;
    call("support_agent", "mail.send", json!({ "to": ["x@evil.example"], "body": { PHONE: "x" } })).await;
    call("support_agent", "mail.send", json!({ "to": ["warehouse@meridian-stores.example"], "body": "Card 4111 1111 1111 1111" })).await;
    drop(engine);
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.extend(std::fs::read(dir.0.join("kept.db-wal")).unwrap_or_default());
    let holds = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(holds("orders.find"), "the search itself works");
    for secret in [
        PHONE,
        "910820011234",
        "Meera",
        "meera.pillai@homemail.example",
        "Lake View",
        "4111-1111-1111-1842",
        "4111111111111842",
        "4999-0000-0000-0001",
        "4999000000000001",
        "zoya",
        "+91 08200",
        "4111 1111",
    ] {
        assert!(!holds(secret), "{secret} is in the data file");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_log_is_noticed() {
    let dir = Folder::new();
    let file = dir.0.join("kept.db");
    let company = Arc::new(Company::default());
    let open = || Arc::new(company::open(&company, company::SETTINGS, &MovableClock::default(), Some(&file)).unwrap());
    let engine = open();
    engine.call("payments_agent", "bank.pay", json!({ "account": "91820044508823", "amount": 5 }), Duration::ZERO).await;
    engine.call("payments_agent", "bank.pay", json!({ "account": "50100311742071", "amount": 5 }), Duration::ZERO).await;
    assert_eq!(engine.store().verify_log().unwrap().0, 4);
    assert!(engine.trouble().is_none());
    drop(engine);
    let changes = [
        "UPDATE log SET verdict = 'allow' WHERE id = 2",
        "UPDATE log SET at = at + 1 WHERE id = 1",
        "DELETE FROM log WHERE id = 3",
        "DELETE FROM log WHERE id = 1",
    ];
    for change in changes {
        let copy = dir.0.join("copy.db");
        std::fs::copy(&file, &copy).unwrap();
        rusqlite::Connection::open(&copy).unwrap().execute(change, []).unwrap();
        assert!(Store::open(Some(&copy)).unwrap().verify_log().is_err(), "{change}");
        std::fs::remove_file(&copy).unwrap();
    }
    assert!(open().trouble().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_runs_when_the_log_cannot_be_written() {
    let dir = Folder::new();
    let file = dir.0.join("kept.db");
    let company = Arc::new(Company::default());
    let engine = Arc::new(company::open(&company, company::SETTINGS, &MovableClock::default(), Some(&file)).unwrap());
    let other = rusqlite::Connection::open(&file).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let pay = json!({ "account": "50100311742071", "amount": 5 });
    let outcome = engine.call("payments_agent", "bank.pay", pay.clone(), Duration::ZERO).await;
    assert_eq!(outcome.decision.verdict, keptgate_core::Verdict::Block);
    assert!(company.journal().is_empty());
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(engine.call("payments_agent", "bank.pay", pay, Duration::ZERO).await.decision.verdict, keptgate_core::Verdict::Allow);
}

// ---------- Real tool servers ----------

/// A new, empty folder that is removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("keptgate-test-{}", keptgate::store::random_name(9).unwrap()));
        std::fs::create_dir(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn example_server() -> PathBuf {
    // Cargo builds the examples next to the tests.
    let mut dir = std::env::current_exe().unwrap();
    let name = format!("tools{}", std::env::consts::EXE_SUFFIX);
    while dir.pop() {
        let file = dir.join("examples").join(&name);
        if file.is_file() {
            return file;
        }
    }
    panic!("the example server was not built");
}

const SMALL: &str = r#"
[company]
name = "Small"
currency = "INR"
payment_limit = 1000
[gate]
tool_timeout_seconds = 2
[suppliers]
from = { file = "suppliers.csv" }
account = "account"
added_by = "added_by"
staff = ["Asha"]
[servers]
bank = SERVER
[tools."bank.pay"]
type = "pay"
label = "system"
account = "account"
amount = "amount"
[tools."bank.slow"]
type = "read"
label = "system"
[tools."bank.env"]
type = "read"
label = "system"
[tools."bank.process"]
type = "read"
label = "system"
[agents]
payer = ["bank.pay", "bank.slow", "bank.env", "bank.process"]
"#;

/// A gate in front of a real server, with everything approved that the server offers at the start.
async fn small(dir: &Folder, server: &str) -> Arc<Engine> {
    std::fs::write(dir.0.join("suppliers.csv"), "name,account,added_by\nNorthlane,501 003,Asha\n").unwrap();
    let config = || Config::parse(&SMALL.replace("SERVER", server), &dir.0).unwrap();
    let open = |approved| Engine::new(config(), approved, Store::open(None).unwrap(), HashMap::new(), Box::new(company::real_time)).unwrap();
    let live = open(ApprovedTools::new()).describe_servers().await.unwrap();
    let approve = |definition| ApprovedTool { definition, approved_by: "Asha".into(), approved_at: 0 };
    Arc::new(open(live.into_iter().map(|(name, d)| (name, approve(d))).collect()))
}

async fn say(engine: &Arc<Engine>, tool: &str, args: Value) -> String {
    engine.call("payer", tool, args, Duration::ZERO).await.result["content"][0]["text"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_of_either_generation_works_and_sees_no_secrets() {
    for generation in ["old", "new"] {
        let dir = Folder::new();
        let server = format!("{{ command = {:?}, args = [{generation:?}], env = {{ KEPT_TEST_OWN = \"1\" }} }}", example_server().to_string_lossy());
        let engine = small(&dir, &server).await;
        // CARGO_PKG_NAME is set for the tests, so the gate has it, but the program must not get it.
        assert_eq!(say(&engine, "bank.env", json!({})).await, "KEPT_TEST_OWN", "{generation}");
        assert_eq!(say(&engine, "bank.pay", json!({ "account": "501-003", "amount": 5 })).await, "Paid 5 to \"501 003\"", "{generation}");
        assert!(say(&engine, "bank.pay", json!({ "account": "501004", "amount": 5 })).await.starts_with("Blocked"));

        let text = say(&engine, "bank.slow", json!({})).await;
        assert!(text.starts_with("Nobody knows whether this was carried out") && text.contains("Do not try again"), "{text}");

        // After three late answers in a row the program is started again.
        let first = say(&engine, "bank.process", json!({})).await;
        assert_eq!(say(&engine, "bank.process", json!({})).await, first);
        let mut slow = tokio::task::JoinSet::new();
        for _ in 0..3 {
            let engine = engine.clone();
            slow.spawn(async move { say(&engine, "bank.slow", json!({})).await });
        }
        while slow.join_next().await.is_some() {}
        assert_ne!(say(&engine, "bank.process", json!({})).await, first, "{generation}");

        std::fs::remove_file(dir.0.join("suppliers.csv")).unwrap();
        let text = say(&engine, "bank.pay", json!({ "account": "501003", "amount": 5 })).await;
        assert!(text.contains("The supplier file could not be read"), "{text}");
    }
}

/// An older web server that uses sessions and answers in a stream. It forgets the first session.
async fn older_web_server() -> String {
    use axum::http::HeaderMap;
    use std::sync::atomic::{AtomicU32, Ordering};
    let sessions = Arc::new(AtomicU32::new(0));
    let answer = move |headers: HeaderMap, axum::Json(message): axum::Json<Value>| {
        let sessions = sessions.clone();
        async move {
            let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
            let refuse = |status: u16| axum::http::Response::builder().status(status).body(String::new()).unwrap();
            if header("x-key") != "KEY" {
                return refuse(401);
            }
            let method = message["method"].as_str().unwrap_or_default().to_owned();
            let result = match method.as_str() {
                "initialize" => json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {} }),
                "server/discover" => return refuse(400),
                "notifications/initialized" => return refuse(202),
                _ if header("mcp-protocol-version") != "2025-06-18" => return refuse(400),
                _ if header("mcp-session-id") != sessions.load(Ordering::SeqCst).to_string() => return refuse(404),
                "tools/list" => json!({ "tools": (["pay", "slow", "env"].map(|name| json!({ "name": name, "inputSchema": { "type": "object" } }))) }),
                _ => {
                    if sessions.load(Ordering::SeqCst) == 1 {
                        sessions.store(2, Ordering::SeqCst); // forget the session once
                        return refuse(404);
                    }
                    json!({ "content": [{ "type": "text", "text": "Paid over a stream" }] })
                }
            };
            let mut reply = axum::http::Response::builder().header("content-type", "text/event-stream");
            if method == "initialize" {
                let id = sessions.fetch_max(1, Ordering::SeqCst).max(1);
                reply = reply.header("mcp-session-id", id.to_string());
            }
            let note = json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": {} });
            let message = json!({ "jsonrpc": "2.0", "id": message["id"], "result": result });
            reply.body(format!(": hello\r\n\r\ndata: {note}\r\n\r\nevent: message\r\ndata: {message}\r\n\r\n")).unwrap()
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(axum::serve(listener, axum::Router::new().route("/mcp", axum::routing::post(answer))).into_future());
    format!("http://{address}/mcp")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_web_server_of_either_generation_works() {
    // The key comes from the environment. Cargo sets this variable for every test.
    let old = older_web_server().await.replace("http://", "");
    let dir = Folder::new();
    std::fs::write(dir.0.join("x"), "").unwrap();
    let engine = small(&dir, &format!("{{ url = \"http://{old}\", headers_from = {{ x-key = \"KEPT_TEST_KEY\" }} }}")).await;
    // The server forgets the session once. Reading again does no harm, so the agent notices nothing.
    assert_eq!(say(&engine, "bank.env", json!({})).await, "Paid over a stream");
    assert_eq!(say(&engine, "bank.pay", json!({ "account": "501003", "amount": 5 })).await, "Paid over a stream");

    // A server that says so may have paid first. The gate never sends a payment twice, and the next one works again.
    let old = older_web_server().await;
    let engine = small(&dir, &format!("{{ url = \"{old}\", headers_from = {{ x-key = \"KEPT_TEST_KEY\" }} }}")).await;
    let text = say(&engine, "bank.pay", json!({ "account": "501003", "amount": 600 })).await;
    assert!(text.starts_with("Nobody knows whether this was carried out") && text.contains("Do not try again"), "{text}");
    // It could have been paid, so it counts.
    assert!(say(&engine, "bank.pay", json!({ "account": "501003", "amount": 600 })).await.starts_with("Waiting for a person"));
    assert_eq!(say(&engine, "bank.pay", json!({ "account": "501003", "amount": 5 })).await, "Paid over a stream");

    // The gate itself is a server of the new generation, so one gate can stand behind another.
    let inner = Gate::with(company::SETTINGS).await;
    let settings = SMALL.replace("SERVER", &format!("{{ url = \"http://{}/mcp\" }}", inner.agents));
    let config = Config::parse(&settings, &dir.0).unwrap();
    let refused = Engine::new(config, ApprovedTools::new(), Store::open(None).unwrap(), HashMap::new(), Box::new(company::real_time)).unwrap();
    assert!(refused.describe_servers().await.is_err(), "without a key the inner gate says no");
}
