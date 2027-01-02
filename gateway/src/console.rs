//! The door for staff: the screens in `app/`, and the only place where a person can say yes.
//!
//! It listens on its own port. Agents have keys, not passwords, so they cannot sign in here.

use crate::company::{self, Company, MovableClock};
use crate::engine::{self, Engine};
use crate::report::{self, Trial};
use crate::scenario::{Played, Scenario, play_step};
use crate::store;
use argon2::Argon2;
use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

const SESSION: Duration = Duration::from_secs(8 * 60 * 60);
const FAILURES_ALLOWED: u32 = 5;
const FAILURE_PAUSE: Duration = Duration::from_secs(60);
pub const WRONG_PASSWORD: &str = "The password is wrong, so nothing was allowed.";

/// The gate that both doors lead to. The demo replaces it when a story starts again.
#[derive(Clone)]
pub struct Live(Arc<RwLock<Arc<Engine>>>);

impl Live {
    pub fn new(engine: Arc<Engine>) -> Self {
        Live(Arc::new(RwLock::new(engine)))
    }

    pub fn engine(&self) -> Arc<Engine> {
        self.0.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn replace(&self, engine: Arc<Engine>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = engine;
    }
}

pub struct Console {
    live: Live,
    /// The addresses under which a browser may open the screens.
    hosts: Vec<String>,
    /// The screens are reached over https, so the cookie must never travel without it.
    https: bool,
    sessions: Mutex<HashMap<String, Session>>,
    /// Wrong passwords for each name. Names share a fixed number of places, so nobody can fill the memory.
    failures: Mutex<HashMap<u16, (u32, Instant)>>,
    /// Checking a password takes a lot of memory on purpose, so only two at a time.
    checking: tokio::sync::Semaphore,
    demo: Option<Demo>,
}

struct Session {
    name: String,
    since: Instant,
    /// Ends the session when the password changes.
    password: blake3::Hash,
}

/// What the demo needs to play a story: the scripts, and the company of the last one played.
pub struct Demo {
    pub stories: Vec<Scenario>,
    pub history: Vec<Scenario>,
    pub keys: Vec<(String, String)>,
    pub now: tokio::sync::Mutex<Option<(Arc<Company>, MovableClock)>>,
}

type App = State<Arc<Console>>;

impl Console {
    pub fn new(live: Live, hosts: Vec<String>, https: bool, demo: Option<Demo>) -> Arc<Self> {
        Arc::new(Console {
            live,
            hosts,
            https,
            demo,
            sessions: Mutex::default(),
            failures: Mutex::default(),
            checking: tokio::sync::Semaphore::new(2),
        })
    }

    pub fn router(self: Arc<Self>) -> Router {
        Router::new()
            .route("/", get(|| async { asset("text/html", include_str!("../../app/index.html")) }))
            .route("/app.js", get(|| async { asset("text/javascript", include_str!("../../app/app.js")) }))
            .route("/style.css", get(|| async { asset("text/css", include_str!("../../app/style.css")) }))
            .route("/anek.woff2", get(|| async { ([(header::CONTENT_TYPE, "font/woff2")], include_bytes!("../../app/anek.woff2").as_slice()) }))
            .route("/api/me", get(me))
            .route("/api/login", post(login))
            .route("/api/logout", post(logout))
            .route("/api/promises", get(promises))
            .route("/api/waiting", get(waiting))
            .route("/api/waiting/{id}", post(answer))
            .route("/api/ask-again", post(ask_again))
            .route("/api/activity", get(activity))
            .route("/api/activity/{id}", get(journey))
            .route("/api/replay", post(replay))
            .route("/api/demo", get(stories))
            .route("/api/demo/play", post(play))
            .route("/api/demo/again", post(play_again))
            .layer(from_fn_with_state(self.clone(), guard))
            .layer(DefaultBodyLimit::max(64 * 1024))
            .with_state(self)
    }

    fn cookie_name(&self) -> &'static str {
        if self.https { "__Host-kept" } else { "kept" }
    }

    /// The person behind this browser, if they are signed in and still on the staff list.
    fn who(&self, headers: &HeaderMap) -> Option<String> {
        if self.demo.is_some() {
            return Some(company::STAFF.into());
        }
        let token = self.token(headers)?;
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, s| s.since.elapsed() < SESSION);
        let (name, password) = sessions.get(&token).map(|s| (s.name.clone(), s.password))?;
        drop(sessions);
        let now = self.live.engine().store().staff_password(&name).ok().flatten()?;
        (blake3::hash(now.as_bytes()) == password).then_some(name)
    }

    /// Only a fingerprint of the cookie is kept in memory.
    fn token(&self, headers: &HeaderMap) -> Option<String> {
        let all = headers.get(header::COOKIE)?.to_str().ok()?;
        let own = all.split(';').filter_map(|c| c.trim().split_once('=')).find(|(name, _)| *name == self.cookie_name())?;
        Some(blake3::hash(own.1.as_bytes()).to_hex().to_string())
    }
}

fn asset(kind: &'static str, text: &'static str) -> Response {
    ([(header::CONTENT_TYPE, format!("{kind}; charset=utf-8"))], text).into_response()
}

fn json_reply(status: StatusCode, body: Value) -> Response {
    (status, axum::Json(body)).into_response()
}

fn problem(status: StatusCode, why: &str) -> Response {
    json_reply(status, json!({ "error": why }))
}

fn or_problem(result: Result<Value, String>) -> Response {
    match result {
        Ok(body) => json_reply(StatusCode::OK, body),
        Err(why) => problem(StatusCode::BAD_REQUEST, &why),
    }
}

/// Runs before every request: the right address, no other website, and a signed-in person.
async fn guard(State(console): App, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let text = |name| headers.get(name).and_then(|v: &HeaderValue| v.to_str().ok());
    let host = text(header::HOST).unwrap_or_default().to_ascii_lowercase();
    let path = request.uri().path();

    // A page on another website can point its own name at this computer. Its name gives it away.
    let right_host = console.hosts.contains(&host);
    let scheme = if console.https { "https" } else { "http" };
    let own_page = text(header::ORIGIN).is_none_or(|origin| origin == format!("{scheme}://{host}"));
    let changes = request.method() != Method::GET;
    let from_script = text(header::CONTENT_TYPE).is_some_and(|t| t.starts_with("application/json"));

    let open = ["/", "/app.js", "/style.css", "/anek.woff2", "/api/me", "/api/login"].contains(&path);
    let mut response = if !right_host {
        problem(StatusCode::MISDIRECTED_REQUEST, "These screens are not at this address.")
    } else if !own_page || (changes && !from_script) {
        problem(StatusCode::FORBIDDEN, "This request did not come from these screens.")
    } else if !open && console.who(headers).is_none() {
        problem(StatusCode::UNAUTHORIZED, "Please sign in.")
    } else {
        next.run(request).await
    };
    let safe = [
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
        ("cache-control", "no-store"),
    ];
    for (name, value) in safe {
        response.headers_mut().insert(name, HeaderValue::from_static(value));
    }
    response
}

// ---------- Signing in ----------

pub fn hash_password(password: &str) -> Result<String, String> {
    Argon2::default().hash_password(password.as_bytes()).map(|h| h.to_string()).map_err(|e| e.to_string())
}

fn password_fits(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| Argon2::default().verify_password(password.as_bytes(), &hash).is_ok())
}

#[derive(Deserialize)]
struct Login {
    name: String,
    password: String,
}

/// Checks a password. Gives a fingerprint of the one that is on file, or what to answer.
async fn check_password(console: &Console, name: &str, password: String, wrong: Response) -> Result<blake3::Hash, Response> {
    let place = blake3::hash(name.to_lowercase().as_bytes());
    let place = u16::from_le_bytes([place.as_bytes()[0], place.as_bytes()[1]]) % 8192;
    {
        // Counted before the password is checked, so many guesses at the same moment do not help.
        let mut failures = console.failures.lock().unwrap_or_else(PoisonError::into_inner);
        failures.retain(|_, (_, at)| at.elapsed() < FAILURE_PAUSE);
        let (count, at) = failures.entry(place).or_insert((0, Instant::now()));
        if *count >= FAILURES_ALLOWED {
            return Err(problem(StatusCode::TOO_MANY_REQUESTS, "Too many wrong passwords. Wait one minute."));
        }
        (*count, *at) = (*count + 1, Instant::now());
    }
    let saved = console.live.engine().store().staff_password(name).map_err(|why| problem(StatusCode::SERVICE_UNAVAILABLE, &why))?;
    let on_file = blake3::hash(saved.as_deref().unwrap_or_default().as_bytes());
    let _turn = console.checking.acquire().await.map_err(|_| problem(StatusCode::SERVICE_UNAVAILABLE, "Try again."))?;
    // An unknown name takes as long as a wrong password, so nobody can find out who works here.
    let fits = tokio::task::spawn_blocking(move || match saved {
        Some(hash) => password_fits(&password, &hash),
        None => hash_password(&password).is_err(),
    })
    .await
    .unwrap_or(false);
    if !fits {
        return Err(wrong);
    }
    console.failures.lock().unwrap_or_else(PoisonError::into_inner).remove(&place);
    Ok(on_file)
}

async fn login(State(console): App, body: Bytes) -> Response {
    let Ok(login) = serde_json::from_slice::<Login>(&body) else {
        return problem(StatusCode::BAD_REQUEST, "Enter your name and password.");
    };
    let name = login.name.trim().to_owned();
    let wrong = problem(StatusCode::UNAUTHORIZED, "The name or password is wrong.");
    let password = match check_password(&console, &name, login.password, wrong).await {
        Ok(on_file) => on_file,
        Err(answer) => return answer,
    };
    let engine = console.live.engine();
    let Ok(token) = store::random_name(32) else { return problem(StatusCode::SERVICE_UNAVAILABLE, "Try again.") };
    let fingerprint = blake3::hash(token.as_bytes()).to_hex().to_string();
    let session = Session { name: name.clone(), since: Instant::now(), password };
    console.sessions.lock().unwrap_or_else(PoisonError::into_inner).insert(fingerprint, session);
    let now = engine.now();
    let logged = engine.store().work(|w| w.log(now, "signed_in", "", "", "", &json!({ "by": name })));
    if let Err(why) = logged {
        return problem(StatusCode::SERVICE_UNAVAILABLE, &why);
    }
    let secure = if console.https { "; Secure" } else { "" };
    let cookie = format!("{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{secure}", console.cookie_name(), SESSION.as_secs());
    ([(header::SET_COOKIE, cookie)], axum::Json(json!({ "name": name }))).into_response()
}

async fn logout(State(console): App, headers: HeaderMap) -> Response {
    if let Some(token) = console.token(&headers) {
        console.sessions.lock().unwrap_or_else(PoisonError::into_inner).remove(&token);
    }
    json_reply(StatusCode::OK, json!({}))
}

async fn me(State(console): App, headers: HeaderMap) -> Response {
    let engine = console.live.engine();
    match console.who(&headers) {
        None => json_reply(StatusCode::OK, json!({ "name": null, "company": engine.config.company.name })),
        Some(name) => {
            let c = &engine.config.company;
            json_reply(
                StatusCode::OK,
                json!({
                    "name": name, "company": c.name, "demo": console.demo.is_some(), "currency": c.currency, "decimals": c.decimals,
                    "limit": engine.config.limit(), "store_credit": c.allow_store_credit_when_card_closed,
                    "modes": keptgate_core::Promise::ALL.map(|p| (p, engine.settings.mode(p))).into_iter().collect::<HashMap<_, _>>(),
                    "valid_minutes": c.approval_valid_minutes,
                }),
            )
        }
    }
}

// ---------- What staff see ----------

/// Reading a long log takes a while, so it happens away from the threads that serve agents.
async fn from_log(engine: Arc<Engine>, job: impl FnOnce(&Engine) -> Result<Value, String> + Send + 'static) -> Response {
    let done = tokio::task::spawn_blocking(move || job(&engine)).await;
    or_problem(done.unwrap_or_else(|_| Err("The log could not be read.".into())))
}

async fn promises(State(console): App) -> Response {
    let job = |engine: &Engine| {
        let mut report = json!(report::promises(engine)?);
        report["waiting"] = json!(engine.waiting()?.len());
        Ok(report)
    };
    from_log(console.live.engine(), job).await
}

async fn waiting(State(console): App) -> Response {
    let engine = console.live.engine();
    let mut all = engine.waiting();
    if let (Ok(all), true) = (&mut all, console.demo.is_some()) {
        all.iter_mut().for_each(|a| a.request["password"] = json!(false)); // nobody has one there
    }
    or_problem(all.and_then(|all| Ok(json!({ "now": engine.now(), "waiting": all, "held_back": engine.held_back()? }))))
}

#[derive(Deserialize)]
struct Agent {
    agent: String,
}

/// Lets an agent ask again that was told no.
async fn ask_again(State(console): App, headers: HeaderMap, body: Bytes) -> Response {
    let Ok(given) = serde_json::from_slice::<Agent>(&body) else { return problem(StatusCode::BAD_REQUEST, "Say which agent.") };
    let Some(name) = console.who(&headers) else { return problem(StatusCode::UNAUTHORIZED, "Please sign in.") };
    or_problem(console.live.engine().let_ask_again(&given.agent, &name).map(|()| json!({})))
}

#[derive(Deserialize)]
struct Answer {
    yes: bool,
    print: String,
    /// Typed again for this yes. A screen that somebody left open must not be enough for a new account.
    password: Option<String>,
}

async fn answer(State(console): App, Path(id): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    let Ok(given) = serde_json::from_slice::<Answer>(&body) else { return problem(StatusCode::BAD_REQUEST, "Say yes or no.") };
    let Some(name) = console.who(&headers) else { return problem(StatusCode::UNAUTHORIZED, "Please sign in.") };
    let engine = console.live.engine();
    match engine.needs_password(&id) {
        Ok(true) if given.yes && console.demo.is_none() => {
            let wrong = || problem(StatusCode::FORBIDDEN, WRONG_PASSWORD);
            let Some(password) = given.password.filter(|p| !p.is_empty()) else { return wrong() };
            if let Err(answer) = check_password(&console, &name, password, wrong()).await {
                return answer;
            }
        }
        Ok(_) => {}
        Err(why) => return problem(StatusCode::SERVICE_UNAVAILABLE, &why),
    }
    or_problem(engine.answer(&id, &given.print, &name, given.yes).map(|()| json!({})))
}

#[derive(Deserialize)]
struct Page {
    before: Option<i64>,
    #[serde(default)]
    stopped: bool,
}

async fn activity(State(console): App, Query(page): Query<Page>) -> Response {
    let short = |line: store::Line| {
        json!({ "id": line.id, "at": line.at, "agent": line.agent, "tool": line.tool, "verdict": line.verdict,
            "reason": line.body.pointer("/decision/reason"), "action": line.body.pointer("/facts/action"),
            "amount": line.body.pointer("/facts/amount"), "refused_by": line.body.get("refused_by"), "refused_about": line.body.get("refused_about"),
            "approved_by": line.body.pointer("/decision/approved_by") })
    };
    let job = move |engine: &Engine| {
        let lines = engine.read_log(|db| store::log_page(db, page.before, 50, page.stopped))?;
        Ok(json!({ "now": engine.now(), "lines": lines.into_iter().map(short).collect::<Vec<_>>() }))
    };
    from_log(console.live.engine(), job).await
}

async fn journey(State(console): App, Path(id): Path<i64>) -> Response {
    let job = move |engine: &Engine| {
        engine.read_log(|db| {
            let mut line = store::log_line(db, id)?.ok_or("There is no such action.")?;
            engine::for_a_screen(&mut line.body);
            Ok(json!({ "action": line, "after": store::log_about(db, id)? }))
        })
    };
    from_log(console.live.engine(), job).await
}

async fn replay(State(console): App, body: Bytes) -> Response {
    let trial = match serde_json::from_slice::<Trial>(&body) {
        Ok(trial) => trial,
        Err(why) => return problem(StatusCode::BAD_REQUEST, &why.to_string()),
    };
    from_log(console.live.engine(), move |engine| report::replay(engine, &trial)).await
}

// ---------- The demo ----------

async fn stories(State(console): App) -> Response {
    match &console.demo {
        Some(demo) => json_reply(StatusCode::OK, json!({ "stories": demo.stories })),
        None => problem(StatusCode::NOT_FOUND, "This is not the demo."),
    }
}

#[derive(Deserialize)]
struct Play {
    id: String,
    kept: bool,
}

async fn play(State(console): App, body: Bytes) -> Response {
    let Some(demo) = &console.demo else { return problem(StatusCode::NOT_FOUND, "This is not the demo.") };
    let wanted = serde_json::from_slice::<Play>(&body).ok();
    let Some((story, kept)) = wanted.and_then(|p| Some((demo.stories.iter().find(|s| s.id == p.id)?, p.kept))) else {
        return problem(StatusCode::NOT_FOUND, "There is no such story.");
    };
    if !kept {
        return json_reply(StatusCode::OK, json!({ "steps": story.play_without() }));
    }
    let mut now = demo.now.lock().await;
    let played = async {
        let (engine, company, clock) = fresh(demo).await?;
        console.live.replace(engine.clone());
        let mut steps = vec![];
        for step in &story.step {
            steps.push(play_step(&engine, &company, &clock, step).await?);
        }
        *now = Some((company, clock));
        Ok::<Vec<Played>, String>(steps)
    };
    or_problem(played.await.map(|steps| json!({ "steps": steps })))
}

/// The agent tries its last step again, after a person has answered.
async fn play_again(State(console): App, body: Bytes) -> Response {
    let Some(demo) = &console.demo else { return problem(StatusCode::NOT_FOUND, "This is not the demo.") };
    let wanted = serde_json::from_slice::<Play>(&body).ok();
    let step = wanted.and_then(|p| demo.stories.iter().find(|s| s.id == p.id)?.step.last().cloned());
    let (Some(step), Some((company, clock))) = (step, demo.now.lock().await.clone()) else {
        return problem(StatusCode::NOT_FOUND, "Start the story first.");
    };
    or_problem(play_step(&console.live.engine(), &company, &clock, &step).await.map(|p| json!({ "step": p })))
}

/// A new pretend company that has been busy for two weeks.
pub async fn fresh(demo: &Demo) -> Result<(Arc<Engine>, Arc<Company>, MovableClock), String> {
    let clock = MovableClock::default();
    let past = Arc::new(Company::default());
    let engine = Arc::new(company::open(&past, company::SETTINGS, &clock, None)?);
    for (agent, key) in &demo.keys {
        engine.store().set_agent_key(agent, key, clock.now())?;
    }
    let agents: Vec<String> = engine.config.agents.keys().cloned().collect();
    let days = i64::try_from(demo.history.len()).unwrap_or(0);
    clock.forward(-days * 24 * 60 - 90);
    for scenario in &demo.history {
        for step in &scenario.step {
            play_step(&engine, &past, &clock, step).await?;
        }
        engine.new_task(&agents, None, None)?;
        clock.forward(24 * 60);
    }
    clock.forward(90);
    // The same tools go on working, but in a company where nothing has happened yet.
    past.start_again();
    Ok((engine, past, clock))
}
