//! The company's own tool servers. Only the gate connects to them, so only the gate holds their keys.

use crate::config::Server;
use crate::mcp;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex as AsyncMutex, oneshot};

pub type Result<T> = std::result::Result<T, Problem>;

/// Why a tool gave no answer. The difference matters: a payment may have gone through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The request never reached the tool.
    NotSent(String),
    /// The request was sent, and nobody knows what happened to it.
    Unknown(String),
    /// The server said that it did not carry the request out.
    Refused(String),
}

impl Problem {
    /// One word for the log. The full words can come from anywhere.
    pub fn kind(&self) -> &'static str {
        match self {
            Problem::NotSent(_) => "not sent",
            Problem::Unknown(_) => "unknown",
            Problem::Refused(_) => "refused",
        }
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let (Problem::NotSent(why) | Problem::Unknown(why) | Problem::Refused(why)) = self;
        f.write_str(why)
    }
}

/// Tools that live inside the gate's own program. Used for the demo and the tests.
pub trait Local: Send + Sync {
    fn tools(&self) -> Vec<Value>;
    fn call(&self, tool: &str, args: &Value) -> Value;
}

pub enum Upstream {
    Program(Box<Program>),
    Web(Box<Web>),
    Local(Arc<dyn Local>),
    /// Runs in the agent's own program and reports through the Python SDK.
    Sdk,
}

const LARGEST_ANSWER: usize = 8 * 1024 * 1024;
/// A program that is this often too late, with no answer in between, is started again.
const LATE_ALLOWED: i64 = 3;

impl Upstream {
    pub fn new(name: &str, server: &Server, folder: &Path, timeout: Duration) -> std::result::Result<Self, String> {
        let variable = |key: &String| std::env::var(key).map_err(|_| format!("servers.{name}: the environment variable {key} is not set"));
        if server.sdk {
            return Ok(Upstream::Sdk);
        }
        if let Some(url) = &server.url {
            let mut headers = reqwest::header::HeaderMap::new();
            for (header, key) in &server.headers_from {
                let bad = |_| format!("servers.{name}: the header {header} cannot be sent");
                let header_name = header.parse::<reqwest::header::HeaderName>().map_err(|_| bad(()))?;
                let mut value = variable(key)?.parse::<reqwest::header::HeaderValue>().map_err(|_| bad(()))?;
                value.set_sensitive(true);
                headers.insert(header_name, value);
            }
            // A redirect could carry the key to another address.
            let client = reqwest::Client::builder()
                .default_headers(headers)
                .redirect(reqwest::redirect::Policy::none())
                .timeout(timeout)
                .build()
                .map_err(|e| format!("servers.{name}: {e}"))?;
            return Ok(Upstream::Web(Box::new(Web { url: url.clone(), client, next: AtomicI64::new(1), era: AsyncMutex::new(None) })));
        }
        let Some(command) = &server.command else { return Err(format!("servers.{name}: nothing to connect to")) };
        let mut env: HashMap<String, String> = server.env.clone().into_iter().collect();
        for key in &server.env_from {
            env.insert(key.clone(), variable(key)?);
        }
        Ok(Upstream::Program(Box::new(Program {
            command: command.clone(),
            args: server.args.clone(),
            env,
            folder: folder.to_owned(),
            timeout,
            running: AsyncMutex::new(None),
        })))
    }

    pub async fn tools(&self) -> Result<Vec<Value>> {
        if let Upstream::Local(local) = self {
            return Ok(local.tools());
        }
        let (mut all, mut cursor) = (vec![], None::<Value>);
        for _ in 0..100 {
            let mut params = Map::new();
            if let Some(cursor) = &cursor {
                params.insert("cursor".into(), cursor.clone());
            }
            let page = self.ask("tools/list", params, true).await?;
            let tools = page.get("tools").and_then(Value::as_array).ok_or(Problem::Refused("it did not list its tools".into()))?;
            all.extend(tools.iter().cloned());
            match page.get("nextCursor") {
                Some(next) if !next.is_null() => cursor = Some(next.clone()),
                _ => return Ok(all),
            }
        }
        Err(Problem::Refused("its list of tools never ends".into()))
    }

    /// `again` says whether it does no harm to send this twice, because the tool only reads.
    pub async fn call(&self, tool: &str, args: &Value, again: bool) -> Result<Value> {
        if let Upstream::Local(local) = self {
            return Ok(local.call(tool, args));
        }
        let mut params = Map::new();
        params.insert("name".into(), json!(tool));
        params.insert("arguments".into(), args.clone());
        let answer = self.ask("tools/call", params, again).await?;
        if answer.get("resultType").is_some_and(|kind| kind != "complete") {
            return Err(Problem::Refused("the tool wants to ask a question first, which Kept does not support".into()));
        }
        Ok(answer)
    }

    async fn ask(&self, method: &str, params: Map<String, Value>, again: bool) -> Result<Value> {
        match self {
            Upstream::Program(p) => p.ask(method, params).await,
            Upstream::Web(w) => w.ask(method, params, again).await,
            Upstream::Local(_) | Upstream::Sdk => Err(Problem::NotSent("there is no server to ask".into())),
        }
    }
}

fn answer(message: Value) -> Result<Value> {
    if let Some(error) = message.get("error") {
        let text: String = error.get("message").and_then(Value::as_str).unwrap_or("no reason given").chars().take(300).collect();
        // These four say that the request itself was wrong. Any other error can happen halfway.
        let not_done = [mcp::PARSE_ERROR, mcp::INVALID_REQUEST, mcp::UNKNOWN_METHOD, mcp::INVALID_PARAMS];
        let refused = error.get("code").and_then(Value::as_i64).is_some_and(|code| not_done.contains(&code));
        return Err(if refused { Problem::Refused(text) } else { Problem::Unknown(format!("the server reported a problem: {text}")) });
    }
    message.get("result").cloned().ok_or(Problem::Unknown("the answer was empty".into()))
}

/// With these answers a web server says that it did not start.
fn did_not_start(status: u16) -> bool {
    matches!(status, 400 | 401 | 403 | 404 | 405 | 406 | 413 | 415 | 429)
}

/// True when the server knows the protocol without a handshake.
fn is_modern(reply: &Result<Value>) -> bool {
    matches!(reply, Ok(found) if found.get("supportedVersions").and_then(Value::as_array)
        .is_some_and(|all| all.iter().any(|v| v == mcp::MODERN)))
}

fn hello() -> Map<String, Value> {
    let hello = json!({ "protocolVersion": mcp::LEGACY[0], "capabilities": {}, "clientInfo": mcp::this_program() });
    hello.as_object().cloned().unwrap_or_default()
}

fn agreed(reply: &Value) -> Result<String> {
    let version = reply.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
    // 2024-11-05 differs only in its web transport, so programs that speak it still work.
    if mcp::LEGACY.contains(&version) || version == "2024-11-05" {
        return Ok(version.to_owned());
    }
    Err(Problem::NotSent(format!("it speaks an unknown protocol version, \"{version}\"")))
}

// ---------- A program on this computer ----------

pub struct Program {
    command: String,
    args: Vec<String>,
    env: HashMap<String, String>,
    folder: std::path::PathBuf,
    timeout: Duration,
    running: AsyncMutex<Option<Arc<Running>>>,
}

type Waiting = Arc<Mutex<Option<HashMap<i64, oneshot::Sender<Value>>>>>;

struct Running {
    stdin: Arc<AsyncMutex<ChildStdin>>,
    /// `None` once the program has stopped.
    waiting: Waiting,
    next: AtomicI64,
    /// How many answers in a row came too late.
    late: Arc<AtomicI64>,
    modern: std::sync::OnceLock<bool>,
    /// Dropping this stops the program.
    _child: Child,
}

/// Variables that programs need to start. Nothing else in the gate's environment is passed on.
const HARMLESS: [&str; 14] =
    ["PATH", "Path", "PATHEXT", "SYSTEMROOT", "SystemRoot", "WINDIR", "COMSPEC", "ComSpec", "TEMP", "TMP", "HOME", "USERPROFILE", "LANG", "APPDATA"];

impl Program {
    async fn ask(&self, method: &str, params: Map<String, Value>) -> Result<Value> {
        let running = self.running().await?;
        let mut params = params;
        if running.modern.get() == Some(&true) {
            params.insert("_meta".into(), mcp::meta(mcp::MODERN));
        }
        running.ask(method, params, self.timeout).await
    }

    async fn running(&self) -> Result<Arc<Running>> {
        let mut slot = self.running.lock().await;
        if let Some(running) = slot.as_ref().filter(|r| r.alive()) {
            return Ok(running.clone());
        }
        let start = |e: std::io::Error| Problem::NotSent(format!("\"{}\" did not start: {e}", self.command));
        let mut running = Running::start(self).map_err(start)?;
        let mut probe = Map::new();
        probe.insert("_meta".into(), mcp::meta(mcp::MODERN));
        let modern = is_modern(&running.ask("server/discover", probe, Duration::from_secs(5).min(self.timeout)).await);
        if !modern {
            if !running.alive() {
                // Some older programs stop when the first message is not a handshake.
                running = Running::start(self).map_err(start)?;
            }
            let reply = running.ask("initialize", hello(), self.timeout).await;
            let not_ready = |p: Problem| Problem::NotSent(format!("\"{}\" did not get ready: {p}", self.command));
            agreed(&reply.map_err(not_ready)?)?;
            running.tell(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await.map_err(not_ready)?;
        }
        let _ = running.modern.set(modern);
        let running = Arc::new(running);
        *slot = Some(running.clone());
        Ok(running)
    }
}

impl Running {
    fn start(program: &Program) -> std::io::Result<Self> {
        let mut command = Command::new(find_program(&program.command, &program.folder));
        command
            .args(&program.args)
            .env_clear()
            .envs(HARMLESS.iter().filter_map(|key| std::env::var(key).ok().map(|value| (key, value))))
            .envs(&program.env)
            .current_dir(&program.folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // no window
        let mut child = command.spawn()?;
        let missing = || std::io::Error::other("its input and output are missing");
        let stdin = Arc::new(AsyncMutex::new(child.stdin.take().ok_or_else(missing)?));
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        let late = Arc::new(AtomicI64::new(0));
        tokio::spawn(listen(BufReader::new(stdout), stdin.clone(), waiting.clone(), late.clone()));
        Ok(Running { stdin, waiting, late, next: AtomicI64::new(1), modern: std::sync::OnceLock::new(), _child: child })
    }

    fn alive(&self) -> bool {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).is_some()
    }

    async fn tell(&self, message: &Value) -> Result<()> {
        write_line(&self.stdin, message).await.map_err(|e| Problem::NotSent(format!("the program stopped: {e}")))
    }

    async fn ask(&self, method: &str, params: Map<String, Value>, timeout: Duration) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = oneshot::channel();
        match self.waiting.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            Some(waiting) => waiting.insert(id, send),
            None => return Err(Problem::NotSent("the program has stopped".into())),
        };
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let deadline = tokio::time::Instant::now() + timeout;
        match tokio::time::timeout_at(deadline, self.tell(&message)).await {
            Ok(told) => told?,
            Err(_) => {
                // Half a message may be in the pipe, so this program cannot be used again.
                self.give_up();
                return Err(Problem::Unknown("the program does not read what it is sent".into()));
            }
        }
        match tokio::time::timeout_at(deadline, receive).await {
            Ok(Ok(message)) => answer(message),
            Ok(Err(_)) => Err(Problem::Unknown("the program stopped before it answered".into())),
            Err(_) => {
                if let Some(waiting) = self.waiting.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
                    waiting.remove(&id);
                }
                if self.late.fetch_add(1, Ordering::SeqCst) + 1 >= LATE_ALLOWED {
                    self.give_up();
                }
                Err(Problem::Unknown("the answer took too long".into()))
            }
        }
    }

    /// The next request starts the program again.
    fn give_up(&self) {
        *self.waiting.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

async fn write_line(stdin: &AsyncMutex<ChildStdin>, message: &Value) -> std::io::Result<()> {
    let mut stdin = stdin.lock().await;
    stdin.write_all(format!("{message}\n").as_bytes()).await?;
    stdin.flush().await
}

async fn listen(mut out: BufReader<tokio::process::ChildStdout>, stdin: Arc<AsyncMutex<ChildStdin>>, waiting: Waiting, late: Arc<AtomicI64>) {
    let mut buffer = vec![];
    loop {
        buffer.clear();
        let mut limited = tokio::io::AsyncReadExt::take(&mut out, LARGEST_ANSWER as u64);
        match limited.read_until(b'\n', &mut buffer).await {
            Ok(n) if n > 0 && buffer.ends_with(b"\n") => {}
            _ => break,
        }
        let Ok(message) = serde_json::from_slice::<Value>(&buffer) else { continue };
        late.store(0, Ordering::SeqCst);
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            // The program asks the gate something. The gate only ever answers a ping.
            if let Some(id) = message.get("id") {
                let reply = if method == "ping" { mcp::result(id, json!({})) } else { mcp::error(id, mcp::UNKNOWN_METHOD, "Not supported") };
                let _ = write_line(&stdin, &reply).await;
            }
        } else if let Some(id) = message.get("id").and_then(Value::as_i64) {
            let sender = waiting.lock().unwrap_or_else(PoisonError::into_inner).as_mut().and_then(|w| w.remove(&id));
            if let Some(sender) = sender {
                let _ = sender.send(message);
            }
        }
    }
    *waiting.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// Windows needs the full name of commands such as `npx`, which is really `npx.cmd`.
fn find_program(command: &str, folder: &Path) -> std::path::PathBuf {
    let given = Path::new(command);
    if given.components().count() > 1 {
        return folder.join(given);
    }
    if cfg!(windows) && given.extension().is_none() {
        let paths = std::env::var_os("PATH").unwrap_or_default();
        for dir in std::env::split_paths(&paths) {
            for ending in ["exe", "cmd", "bat"] {
                let file = dir.join(given).with_extension(ending);
                if file.is_file() {
                    return file;
                }
            }
        }
    }
    given.to_owned()
}

// ---------- A server on the network ----------

pub struct Web {
    url: String,
    client: reqwest::Client,
    next: AtomicI64,
    era: AsyncMutex<Option<Era>>,
}

#[derive(Clone)]
struct Era {
    version: String,
    session: Option<String>,
}

struct Reply {
    status: u16,
    session: Option<String>,
    message: Result<Value>,
}

impl Web {
    async fn ask(&self, method: &str, params: Map<String, Value>, again: bool) -> Result<Value> {
        for attempt in 0..2 {
            let era = self.era().await?;
            let reply = self.post(&era, method, params.clone()).await?;
            // By the rules of MCP the server forgot this session and did nothing. Say hello again. A server that
            // breaks the rule may have paid first, so only what does no harm twice is sent twice.
            if reply.status == 404 && era.session.is_some() && attempt == 0 {
                *self.era.lock().await = None;
                if !again {
                    return Err(Problem::Unknown("the server says that it forgot this session".into()));
                }
                continue;
            }
            return reply.message;
        }
        Err(Problem::NotSent("the server keeps forgetting the session".into()))
    }

    async fn era(&self) -> Result<Era> {
        let mut slot = self.era.lock().await;
        if let Some(era) = slot.as_ref() {
            return Ok(era.clone());
        }
        let modern = Era { version: mcp::MODERN.into(), session: None };
        let probe = self.post(&modern, "server/discover", Map::new()).await?;
        let era = if is_modern(&probe.message) {
            modern
        } else {
            let first = Era { version: mcp::LEGACY[0].into(), session: None };
            let not_ready = |p: Problem| Problem::NotSent(format!("the server did not get ready: {p}"));
            let reply = self.post(&first, "initialize", hello()).await.map_err(not_ready)?;
            let era = Era { version: agreed(&reply.message.map_err(not_ready)?)?, session: reply.session };
            self.notify_ready(&era).await;
            era
        };
        *slot = Some(era.clone());
        Ok(era)
    }

    fn request(&self, era: &Era, method: &str, body: &Value) -> reqwest::RequestBuilder {
        let mut request = self
            .client
            .post(&self.url)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", &era.version)
            .json(body);
        if era.version == mcp::MODERN {
            request = request.header("mcp-method", method);
            if let Some(name) = body.pointer("/params/name").and_then(Value::as_str) {
                request = request.header("mcp-name", encode_header(name));
            }
        }
        if let Some(session) = &era.session {
            request = request.header("mcp-session-id", session);
        }
        request
    }

    async fn notify_ready(&self, era: &Era) {
        let body = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let _ = self.request(era, "notifications/initialized", &body).send().await;
    }

    async fn post(&self, era: &Era, method: &str, mut params: Map<String, Value>) -> Result<Reply> {
        if era.version == mcp::MODERN {
            params.insert("_meta".into(), mcp::meta(mcp::MODERN));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        // Never show the address: it can hold a key.
        let mut response = self.request(era, method, &body).send().await.map_err(|e| {
            let why = e.without_url();
            if why.is_connect() { Problem::NotSent(format!("no connection: {why}")) } else { Problem::Unknown(format!("no answer: {why}")) }
        })?;
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let (status, session) = (response.status().as_u16(), header("mcp-session-id"));
        let stream = header("content-type").is_some_and(|t| t.starts_with("text/event-stream"));

        let mut text = vec![];
        let lost = |e: reqwest::Error| Problem::Unknown(format!("the answer broke off: {}", e.without_url()));
        while let Some(chunk) = response.chunk().await.map_err(lost)? {
            text.extend_from_slice(&chunk);
            if text.len() > LARGEST_ANSWER {
                return Err(Problem::Unknown("the answer was too long".into()));
            }
            if stream && let Some(message) = from_stream(&text, id) {
                return Ok(Reply { status, session, message: answer(message) });
            }
        }
        let message = if stream { None } else { serde_json::from_slice::<Value>(&text).ok() };
        let message = match message {
            Some(message) => answer(message),
            None if did_not_start(status) => Err(Problem::Refused(format!("the server answered {status}"))),
            None => Err(Problem::Unknown(format!("the server answered {status} without a result"))),
        };
        Ok(Reply { status, session, message })
    }
}

fn from_stream(bytes: &[u8], id: i64) -> Option<Value> {
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    let complete = &text[..text.rfind("\n\n")?];
    complete.split("\n\n").find_map(|event| {
        let data: Vec<&str> = event.lines().filter_map(|l| l.strip_prefix("data:")).map(|d| d.strip_prefix(' ').unwrap_or(d)).collect();
        let message: Value = serde_json::from_str(&data.join("\n")).ok()?;
        (message.get("id") == Some(&json!(id)) && message.get("method").is_none()).then_some(message)
    })
}

pub fn encode_header(value: &str) -> String {
    use base64::Engine as _;
    let simple = value.bytes().all(|b| (0x21..=0x7e).contains(&b)) && !(value.starts_with("=?base64?") && value.ends_with("?="));
    if simple { value.to_owned() } else { format!("=?base64?{}?=", base64::engine::general_purpose::STANDARD.encode(value)) }
}

pub fn decode_header(value: &str) -> Option<String> {
    use base64::Engine as _;
    match value.strip_prefix("=?base64?").and_then(|v| v.strip_suffix("?=")) {
        Some(inner) => String::from_utf8(base64::engine::general_purpose::STANDARD.decode(inner).ok()?).ok(),
        None => Some(value.to_owned()),
    }
}
