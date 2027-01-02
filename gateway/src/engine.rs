//! The gate itself. Every action by every agent goes through [`Engine::call`].
//!
//! The order never changes: find the facts, decide, write the decision to disk, and only then run
//! the action. The first three happen in one step, so two payments at the same moment cannot both
//! pass under the same limit.

use crate::address::{self, Address, contact, hidden_copies};
use crate::config::{Config, Source, Suppliers, Tool};
use crate::doubt;
use crate::link;
use crate::mcp;
use crate::request::Brief;
use crate::store::{self, Approval, Routes, Sighting, Store, Task, Use, Work};
use crate::upstream::{Local, Problem, Upstream};
use crate::values::{self, Owner, plain, scalar};
use keptgate_core::{Action, Approval as Yes, Check, Decision, Destination, Facts, Finding, Label, Rules, Settings, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub const MINUTE: i64 = 60_000;
pub const DAY: i64 = 24 * 60 * MINUTE;
/// For so long after a no, nobody is asked about the same thing again.
const HOUR: i64 = 60 * MINUTE;
/// After so many noes within an hour, an agent can ask nothing until staff open it again.
const NOES: i64 = 3;
/// A hijacked agent must not be able to bury staff in questions.
const MOST_WAITING: i64 = 20;
/// More than this is too much for one person to check.
const MOST_TARGETS: usize = 100;
const NOTES_SHOWN: i64 = 50;
const LONGEST_NOTE: usize = 20_000;
const LONGEST_LOGGED: usize = 16_000;
const HIDDEN: &str = "[customer data, not kept in the log]";
const STORE_CREDIT: &str = "STORE CREDIT";
/// Nothing goes out on this day, so it adds nothing to a sum.
const NO_DAY: std::ops::RangeInclusive<i64> = i64::MIN..=i64::MIN;
/// A yes came for something that is not on the screen any more.
pub const CHANGED: &str = "Something changed while you were reading. Please look again.";
/// How long the gate trusts its last look at a server's list of tools.
const LIST_IS_FRESH: Duration = Duration::from_secs(60);

pub type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

/// A tool's own description of itself, as staff approved it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ApprovedTool {
    pub definition: Value,
    pub approved_by: String,
    pub approved_at: i64,
}

pub type ApprovedTools = BTreeMap<String, ApprovedTool>;

#[derive(Clone, Debug)]
pub struct Outcome {
    pub event: i64,
    pub decision: Decision,
    /// What the agent gets back, as an MCP tool result.
    pub result: Value,
    /// The request a person has to answer.
    pub waiting: Option<String>,
    /// For a tool that runs in the agent's own program: the exact values it may use.
    pub run_with: Option<Value>,
}

/// Where one record says that its customer can be reached.
#[derive(Default)]
struct Reached {
    addresses: BTreeSet<String>,
    phones: BTreeSet<String>,
}

/// What the gate looked up for itself.
#[derive(Default)]
struct Found {
    tool_unchanged: bool,
    supplier: Option<Supplier>,
    /// More arguments that the supplier file fills in, such as a bank code.
    from_file: Vec<(String, Value)>,
    /// The accounts that the supplier with this name has now, and who added them. `None` if staff did not say
    /// how to look that up.
    replaces: Option<Vec<Value>>,
    order: Option<Order>,
}

struct Supplier {
    /// The account exactly as the supplier file has it.
    account: Value,
    /// Who added it, if that is somebody on the list of staff.
    added_by: Option<String>,
    /// What the file says instead.
    added_by_other: Option<String>,
}

struct Order {
    /// The number of the order exactly as the processor wrote it.
    number: Value,
    /// The cards that paid. The name of a card is its plain form, unless two cards share that. Next to it is the
    /// card as the processor wrote it.
    cards: BTreeMap<String, String>,
    closed: Option<bool>,
    /// What the customer paid, if staff said where to find it.
    total: Option<i64>,
}

/// What was on the screen when a person said yes, apart from the values themselves. The yes rests on it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Shown {
    /// The rules whose reasons were shown.
    reasons: BTreeSet<String>,
    /// What had gone to the same account in the last 24 hours, and what other requests for it were open.
    sent: Option<i64>,
    open_for_account: BTreeMap<String, i64>,
    /// The same for the refunds of one order, however old.
    refunded: Option<i64>,
    open_for_order: BTreeMap<String, i64>,
    added_by: Option<String>,
    replaces: Value,
    /// The last action that used the same file name.
    touched: Option<i64>,
}

impl Shown {
    /// Identifies the action together with everything that was shown about it.
    fn print(&self, action: &str) -> String {
        blake3::hash(json!([action, self]).to_string().as_bytes()).to_hex().to_string()
    }

    /// Is it still as the person saw it? A total may have grown only if no reason was about it.
    fn still_holds(&self, now: &Shown) -> bool {
        let about = |rules: &[&str]| self.reasons.iter().any(|reason| rules.iter().any(|rule| reason.starts_with(rule)));
        let no_more = |then: Option<i64>, now: Option<i64>| now == then || matches!((then, now), (Some(then), Some(now)) if now <= then);
        self.added_by == now.added_by
            && self.replaces == now.replaces
            && self.touched == now.touched
            && (no_more(self.sent, now.sent) || !about(&["p3.", "extra."]))
            && (no_more(self.refunded, now.refunded) || !about(&["p2.above_total", "extra."]))
    }
}

/// The last look at a server's list of tools.
type LastLook = tokio::sync::Mutex<Option<(Instant, HashMap<String, Value>)>>;

pub struct Engine {
    pub config: Config,
    pub rules: Rules,
    pub settings: Settings,
    pub approved: ApprovedTools,
    store: Mutex<Store>,
    upstreams: BTreeMap<String, Upstream>,
    live: BTreeMap<String, LastLook>,
    answered: tokio::sync::Notify,
    /// How often each agent called in the current minute.
    recent: Mutex<HashMap<String, (Instant, u32)>>,
    clock: Clock,
    /// Set when the gate could not write down what an agent read. Nothing runs after that.
    broken: AtomicBool,
    /// What is wrong with the log, if it was changed from outside.
    log_problem: Option<String>,
    /// Another program started the gate and runs under the same user, so it could change the gate's files.
    pub inside_a_program: bool,
}

impl Engine {
    pub fn new(
        config: Config,
        approved: ApprovedTools,
        store: Store,
        mut locals: HashMap<String, Arc<dyn Local>>,
        clock: Clock,
    ) -> Result<Self, String> {
        let extra = match &config.gate.extra_rules {
            Some(path) => std::fs::read_to_string(config.path(path)).map_err(|e| format!("cannot read {}: {e}", path.display()))?,
            None => String::new(),
        };
        let rules = Rules::with_extra(&extra).map_err(|e| e.to_string())?;
        let timeout = Duration::from_secs(config.gate.tool_timeout_seconds);
        let mut upstreams = BTreeMap::new();
        for (name, server) in config.servers.iter().filter(|(_, s)| !s.built_in) {
            let upstream = match locals.remove(name) {
                Some(local) if !server.sdk => Upstream::Local(local),
                _ => Upstream::new(name, server, &config.folder, timeout)?,
            };
            upstreams.insert(name.clone(), upstream);
        }
        let settings = Settings { modes: config.promises.clone(), approval_valid_minutes: config.company.approval_valid_minutes };
        let log_problem = store::verify_log(&store.db).err();
        let mut store = store;
        store.work(|w| approved.iter().try_for_each(|(name, tool)| w.forget_fields(name, tool.approved_at)))?;
        Ok(Engine {
            config,
            rules,
            settings,
            approved,
            store: Mutex::new(store),
            live: upstreams.keys().map(|name| (name.clone(), LastLook::default())).collect(),
            upstreams,
            answered: tokio::sync::Notify::new(),
            recent: Mutex::default(),
            clock,
            broken: AtomicBool::new(false),
            log_problem,
            inside_a_program: false,
        })
    }

    /// Writes down that the gate opens now, and with which rules.
    pub fn log_start(&self) -> Result<(), String> {
        let started = json!({ "rules": self.rules.fingerprint(), "modes": self.settings.modes, "limit": self.config.limit() });
        let now = self.now();
        self.store().work(|w| w.log(now, "started", "", "", "", &started)).map(drop)
    }

    pub fn now(&self) -> i64 {
        (self.clock)()
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        // A panic while the store was locked rolled its work back, so the store itself is sound.
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the log. With a data file this has its own connection, so agents never wait for it.
    pub fn read_log<T>(&self, job: impl FnOnce(&store::Connection) -> Result<T, String>) -> Result<T, String> {
        let own = self.store().reader()?;
        match own {
            Some(own) => job(&own),
            None => job(&self.store().db),
        }
    }

    /// Anything that makes every promise doubtful.
    pub fn trouble(&self) -> Option<String> {
        if self.broken.load(Ordering::SeqCst) {
            return Some("The gate could not write down a result and has stopped every action. Restart it once its disk is healthy.".into());
        }
        self.log_problem.as_ref().map(|why| format!("Someone or something changed the gate's records: {why}."))
    }

    // ---------- What an agent can see ----------

    /// The tools this agent may use, in the words staff approved. A server cannot change them by itself.
    pub fn tools_for(&self, agent: &str) -> Vec<Value> {
        let allowed = self.config.agents.get(agent).into_iter().flatten();
        allowed
            .filter_map(|name| {
                let mut tool = match built_in_definition(name) {
                    Some(own) => own,
                    None => self.approved.get(name)?.definition.clone(),
                };
                tool.as_object_mut()?.insert("name".into(), json!(Config::public_name(name)));
                Some(tool)
            })
            .collect()
    }

    /// The name in the settings for the name an agent used.
    pub fn real_name(&self, public: &str) -> String {
        self.config.tools.keys().find(|name| Config::public_name(name) == public).cloned().unwrap_or_else(|| public.to_owned())
    }

    // ---------- One action ----------

    /// Checks one action and, if it is allowed, runs it. If it needs a person, waits for up to `hold`.
    pub async fn call(self: &Arc<Self>, agent: &str, tool: &str, args: Value, hold: Duration) -> Outcome {
        if self.too_fast(agent) {
            let mut outcome = stopped(0, Decision::failed("This agent sends too many requests."));
            outcome.result = mcp::text("Kept has not looked at this, because this agent sends too many requests. Wait a minute.", true);
            return outcome;
        }
        let deadline = Instant::now() + hold;
        loop {
            let answer = self.answered.notified();
            tokio::pin!(answer);
            answer.as_mut().enable(); // before the check, so an answer in between is not missed
            // If the agent hangs up, an action that has started still finishes, and its result is labelled.
            let (engine, a, t, values) = (self.clone(), agent.to_owned(), tool.to_owned(), args.clone());
            let attempt = tokio::spawn(async move { engine.attempt(&a, &t, &values).await });
            let outcome = match attempt.await {
                Ok(outcome) => outcome,
                Err(_) => {
                    self.broken.store(true, Ordering::SeqCst);
                    stopped(0, Decision::failed("The gate stopped in the middle of this action."))
                }
            };
            let Some(id) = &outcome.waiting else { return outcome };
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() || tokio::time::timeout(left, answer.as_mut()).await.is_err() {
                    return outcome;
                }
                let status = self.store().approval(id).ok().flatten().map(|a| a.status);
                if status.as_deref() != Some("waiting") {
                    break;
                }
                answer.set(self.answered.notified());
                answer.as_mut().enable();
            }
        }
    }

    /// A hijacked agent must not fill the disk or keep the gate busy for everyone else.
    fn too_fast(&self, agent: &str) -> bool {
        let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        let (since, count) = recent.entry(agent.to_owned()).or_insert((now, 0));
        if since.elapsed() >= Duration::from_secs(60) {
            (*since, *count) = (now, 0);
        }
        *count = count.saturating_add(1);
        let (count, most) = (*count, self.config.gate.calls_per_minute);
        drop(recent);
        if count == most.saturating_add(1) {
            // One line for each minute, however many requests there are.
            let now = self.now();
            let logged = self.store().work(|w| w.log(now, "too_fast", agent, "", "", &json!({ "most_per_minute": most })));
            if logged.is_err() {
                self.broken.store(true, Ordering::SeqCst);
            }
        }
        count > most
    }

    /// When the agent's current task began, as far as anybody has said.
    fn task_since(&self, now: i64) -> i64 {
        self.config.gate.task_hours.map_or(i64::MIN, |hours| now - hours * 60 * MINUTE)
    }

    async fn attempt(&self, agent: &str, name: &str, args: &Value) -> Outcome {
        let tool = self.config.tools.get(name);
        let may_use = self.config.agents.get(agent).is_some_and(|tools| tools.contains(name));
        let too_much = values::too_much(&values::all_text(args));
        let args = if too_much { &json!("[too large to keep in the log]") } else { args };
        let found = match tool {
            _ if too_much => Err("This holds more than can be checked at once. Send less.".into()),
            Some(tool) if may_use => self.look_up(name, tool, args).await,
            _ => Ok(Found { tool_unchanged: true, ..Found::default() }),
        };
        let ruled = self.rule(agent, name, tool, args, found);
        let Ruled { event, decision, args, waiting, refusal } = match ruled {
            Ok(ruled) => ruled,
            Err(_) => return stopped(0, Decision::failed("The gate could not write its log.")),
        };
        if let Some(why) = refusal {
            let result = mcp::text(&format!("{why} Do not try again."), true);
            return Outcome { event, decision, result, waiting: None, run_with: None };
        }
        if let Some(id) = waiting {
            let minutes = self.settings.approval_valid_minutes;
            let text = format!(
                "Waiting for a person. {} Request {id}. When they have said yes, call again with exactly the same values within {minutes} minutes.",
                decision.reason
            );
            return Outcome { event, decision, result: mcp::text(&text, true), waiting: Some(id), run_with: None };
        }
        if decision.verdict != Verdict::Allow {
            let mut outcome = stopped(event, decision);
            // Leaving the account out is a mistake that an agent can put right.
            if let (true, Some(path)) = (outcome.decision.findings.iter().any(|f| f.rule == "p1.no_account"), tool.and_then(|t| t.account.as_ref())) {
                outcome.result = mcp::text(
                    &format!(
                        "Kept did not do this, because it does not say which account the money goes to. Call again with the account number in \"{path}\"."
                    ),
                    true,
                );
            }
            return outcome;
        }
        // Only a tool that staff described can be allowed.
        let Some(tool) = tool else { return stopped(event, Decision::failed("The tool has no description.")) };
        self.run(agent, name, tool, args, event, decision).await
    }

    async fn run(&self, agent: &str, name: &str, tool: &Tool, args: Value, event: i64, decision: Decision) -> Outcome {
        let (server, short) = Config::split(name).unwrap_or(("", name));
        let done = |result: Value, run_with| Outcome { event, decision: decision.clone(), result, waiting: None, run_with };
        if self.config.servers.get(server).is_some_and(|s| s.built_in) {
            let result = self.run_built_in(agent, name, &args, event);
            return done(result.unwrap_or_else(|_| self.withhold()), None);
        }
        let answer = match self.upstreams.get(server) {
            Some(Upstream::Sdk) => {
                // The agent's program sees the result before the gate does, and may never report it.
                let private = tool.reads_customer_data();
                let mut read = Task { label: Some(tool.label), read_private: private, ..Task::default() };
                read.customers.extend(private.then(|| unreported(event)));
                read.writers.extend(nobody_said(tool).then(|| NOT_SAID.to_owned()));
                if self.opens_our_page(tool, &args) {
                    read.read_private = true;
                    read.customers.insert(String::new());
                }
                let marked = self.store().work(|w| self.taint(w, agent, &read, self.now()));
                return if marked.is_ok() { done(json!({}), Some(args)) } else { done(self.withhold(), None) };
            }
            Some(upstream) => upstream.call(short, &args, tool.action == Action::Read).await,
            None => Err(Problem::NotSent("the server is not connected".into())),
        };
        let (result, problem) = match answer {
            Ok(result) if too_long(&result) => {
                let what = if tool.action == Action::Read { "Ask for less at a time." } else { "The tool has done its work, so do not try again." };
                (mcp::text(&format!("The answer holds more than can be checked at once, so it is not shown. {what}"), true), Some("too large"))
            }
            Ok(result) => (result, None),
            Err(problem) => {
                let text = match &problem {
                    Problem::NotSent(_) => "The tool did not do this, because its server cannot be reached.".into(),
                    Problem::Refused(why) => format!("The tool did not do this: {why}."),
                    Problem::Unknown(why) => format!("Nobody knows whether this was carried out, because {why}. Do not try again. Tell a person."),
                };
                (mcp::text(&text, true), Some(problem.kind()))
            }
        };
        match self.record_result(agent, name, tool, &result, event, problem, Some(&args)) {
            Ok(()) => done(result, None),
            Err(_) => done(self.withhold(), None),
        }
    }

    /// The agent must not see something that the gate failed to label.
    fn withhold(&self) -> Value {
        self.broken.store(true, Ordering::SeqCst);
        mcp::text("The gate could not write down what came back, so it is not shown. Nothing else will run until staff look at the gate.", true)
    }

    /// For the Python SDK: the agent's own program ran the tool and reports what came back, once.
    pub fn report(&self, agent: &str, event: i64, result: &Value) -> Result<(), String> {
        let line = self.store().log_line(event)?.ok_or("there is no such action")?;
        let tool = self.config.tools.get(&line.tool).ok_or("there is no such tool")?;
        if line.agent != agent || line.kind != "action" || line.verdict != "allow" || !self.is_sdk(&line.tool) {
            return Err("this action is not yours to report".into());
        }
        if too_long(result) {
            return Err("this holds more than can be checked at once".into());
        }
        self.record_result(agent, &line.tool, tool, &json!({ "structuredContent": result }), event, None, None)
    }

    // ---------- Finding the facts ----------

    async fn look_up(&self, name: &str, tool: &Tool, args: &Value) -> Result<Found, String> {
        let mut found = Found { tool_unchanged: self.unchanged(name).await?, ..Found::default() };
        if !found.tool_unchanged {
            return Ok(found);
        }
        let argument = |path: &Option<String>| path.as_ref().and_then(|p| values::at(args, p)).and_then(scalar);
        if let (Action::Pay, Some(account), Some(s)) = (tool.action, argument(&tool.account), &self.config.suppliers) {
            let rows = self.rows(&s.from, &account, &s.account).await.map_err(|e| format!("The supplier file could not be read: {e}."))?;
            let names: Vec<Option<String>> =
                rows.iter().map(|r| r.get(&s.added_by).and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned)).collect();
            // If the file lists the account twice, both rows must say who added it, and both must name staff.
            let is_staff = |name: &String| s.staff.iter().any(|one| one.trim().to_lowercase() == name.to_lowercase());
            let names: Option<Vec<String>> = names.into_iter().collect();
            let (staff, others): (Vec<String>, Vec<String>) = names.unwrap_or_default().into_iter().partition(is_staff);
            let added_by = if others.is_empty() { staff.into_iter().next() } else { None };
            let added_by_other = others.into_iter().next();
            found.supplier = rows.first().and_then(|r| r.get(&s.account)).map(|a| Supplier { account: a.clone(), added_by, added_by_other });
            for (path, column) in tool.from_file.iter().filter(|_| !rows.is_empty()) {
                let value = agree(rows.iter().map(|r| r.get(column).filter(|v| scalar(v).is_some_and(|text| !text.trim().is_empty()))));
                let value = value.ok_or_else(|| format!("The supplier file does not say which {column} belongs to this account."))?;
                found.from_file.push((path.clone(), value.clone()));
            }
        }
        if let (Action::PayeeChange, Some(supplier), Some(s)) = (tool.action, argument(&tool.supplier), &self.config.suppliers)
            && let Some(column) = s.name.as_ref().filter(|_| !plain(&supplier).is_empty())
        {
            let from = s.by_name.as_ref().unwrap_or(&s.from);
            let answer = self.read(from, &supplier).await.map_err(|e| format!("The supplier file could not be read: {e}."))?;
            found.replaces = replaced(&answer, &supplier, column, s);
        }
        if let (Action::Refund, Some(order), Some(o)) = (tool.action, argument(&tool.order), &self.config.orders) {
            let mut rows = self.rows(&o.from, &order, &o.order).await.map_err(|e| format!("The processor's record could not be read: {e}."))?;
            let number = |r: &Map<String, Value>| r.get(&o.order).and_then(scalar).map(|number| number.trim().to_owned());
            // Two orders can differ in no more than a capital letter or a dash. Then only the exact number will do.
            if rows.iter().any(|r| number(r) != number(&rows[0])) {
                rows.retain(|r| number(r).as_deref() == Some(order.trim()));
            }
            found.order = rows.first().and_then(|r| r.get(&o.order)).map(|number| Order {
                number: number.clone(),
                cards: cards_in(rows.iter().filter_map(|r| r.get(&o.cards))),
                closed: agree(rows.iter().map(|r| yes_or_no(r.get(&o.card_closed)?))),
                total: agree(rows.iter().map(|r| values::amount(r.get(o.total.as_ref()?)?, self.config.company.decimals, o.total_in_smallest_unit))),
            });
        }
        Ok(found)
    }

    /// Records whose `key` field holds this value.
    async fn rows(&self, from: &Source, value: &str, key: &str) -> Result<Vec<Map<String, Value>>, String> {
        rows_in(&self.read(from, value).await?, value, key)
    }

    /// Reads the file, or asks the tool about this value.
    async fn read(&self, from: &Source, value: &str) -> Result<Looked<'_>, String> {
        Ok(match (&from.file, &from.tool, &from.argument) {
            (Some(file), ..) => Looked { records: vec![read_table(&self.config.path(file))?], outside: None, clear: true },
            (_, Some(name), Some(argument)) => {
                let (server, tool) = Config::split(name).ok_or("the lookup has no server")?;
                let upstream = self.upstreams.get(server).ok_or("the lookup server is not connected")?;
                if !self.unchanged(name).await? {
                    return Err(format!("staff have not approved \"{name}\", or it has changed since"));
                }
                // The words of an error can come from anywhere, so they stay out of the log.
                let answer =
                    upstream.call(tool, &json!({ argument: value }), true).await.map_err(|e| format!("\"{name}\" gave no answer ({})", e.kind()))?;
                looked(&answer, self.config.tools.get(name).map(|tool| &tool.outside_fields))
            }
            _ => return Err("the lookup is not set up".into()),
        })
    }

    /// Columns in the settings that the files for `[suppliers]` and `[orders]` do not have.
    pub fn missing_columns(&self) -> Result<Vec<String>, String> {
        let mut wanted: Vec<(&str, &Source, Vec<&String>)> = vec![];
        if let Some(s) = &self.config.suppliers {
            wanted.push(("suppliers", &s.from, [&s.account, &s.added_by].into_iter().chain(&s.name).collect()));
        }
        if let Some(o) = &self.config.orders {
            wanted.push(("orders", &o.from, [&o.order, &o.cards, &o.card_closed].into_iter().chain(&o.total).collect()));
        }
        let mut missing = vec![];
        for (section, from, columns) in wanted {
            let Some(file) = &from.file else { continue };
            let table = read_table(&self.config.path(file)).map_err(|e| format!("[{section}]: the file could not be read: {e}"))?;
            let empty = table.as_array().is_some_and(Vec::is_empty);
            for column in columns.into_iter().filter(|column| !empty && records_with(&table, column, None).is_empty()) {
                missing.push(format!("[{section}]: the file has no column \"{column}\""));
            }
        }
        Ok(missing)
    }

    /// Does the server still describe this tool exactly as staff approved it?
    async fn unchanged(&self, name: &str) -> Result<bool, String> {
        let (server, short) = Config::split(name).ok_or("the tool has no server")?;
        let upstream = match self.upstreams.get(server) {
            Some(Upstream::Sdk) => return Ok(true),
            Some(upstream) => upstream,
            None => return Ok(self.config.servers.get(server).is_some_and(|s| s.built_in)),
        };
        let mut live = self.live.get(server).ok_or("the server is not connected")?.lock().await;
        if live.as_ref().is_none_or(|(at, _)| at.elapsed() > LIST_IS_FRESH) {
            let tools = upstream.tools().await.map_err(|e| format!("The tool server \"{server}\" could not be checked ({}).", e.kind()))?;
            *live = Some((Instant::now(), by_name(tools)));
        }
        let now = live.as_ref().and_then(|(_, tools)| tools.get(short));
        Ok(now.is_some() && now == self.approved.get(name).map(|a| &a.definition))
    }

    /// Does this tool run inside the agent's own program?
    pub fn is_sdk(&self, name: &str) -> bool {
        Config::split(name).and_then(|(server, _)| self.config.servers.get(server)).is_some_and(|s| s.sdk)
    }

    /// The gate's own tools and tools in the agent's program have no server that could change them.
    fn is_approved(&self, name: &str) -> bool {
        let server = Config::split(name).and_then(|(server, _)| self.config.servers.get(server));
        server.is_some_and(|s| s.built_in || s.sdk) || self.approved.contains_key(name)
    }

    /// Forget the last look at every server, so that the next call checks again.
    pub async fn check_tools_again(&self) {
        for look in self.live.values() {
            *look.lock().await = None;
        }
    }

    fn rule(&self, agent: &str, name: &str, tool: Option<&Tool>, args: &Value, found: Result<Found, String>) -> Result<Ruled, String> {
        let now = self.now();
        let mut store = self.store();
        store.work(|w| {
            let mut run_args = if args.is_null() { json!({}) } else { args.clone() };
            let (mut facts, routes, target) = self.facts(w, agent, name, tool, &mut run_args, &found, now)?;
            let decide = |facts: &Facts| match &found {
                _ if self.broken.load(Ordering::SeqCst) => Decision::failed("An earlier result could not be written down."),
                Err(why) => Decision::failed(why),
                Ok(_) => self.rules.decide(facts, &self.settings),
            };
            let mut decision = decide(&facts);
            let print = self.print(agent, name, &run_args);
            let (mut waiting, mut refused_by, mut refused_about, mut used, mut again) = (None, None, None, None, Value::Null);
            let mut noes_since = now - HOUR;
            let order = tool.filter(|t| t.action == Action::Refund).and_then(|t| order_of(t, &run_args));
            let due = tool.and_then(|t| due_day(t, &run_args, now).ok()?);
            let looked_up = found.as_ref().ok();
            let replaces = json!(looked_up.and_then(|f| f.replaces.as_ref()));

            if decision.verdict == Verdict::Ask {
                let earlier = w.approval_for(&print)?;
                // Rounded up, so that 60 minutes and one second is already too old.
                let minutes = |a: &Approval| (now - a.answered_at.unwrap_or(a.at) + MINUTE - 1).div_euclid(MINUTE);
                match earlier {
                    Some(a) if a.status == "waiting" && now - a.at < DAY => waiting = Some(a.id),
                    Some(a) if a.status == "no" && a.answered_at.unwrap_or(a.at) > noes_since => refused_by = a.answered_by,
                    Some(a) if a.status == "yes" => {
                        let mut shown: Shown = store::part(&a.request, "shown").unwrap_or_default();
                        // Of what was open, only what really went out was expected. A refused request leaves no room.
                        let went_out = |open: &BTreeMap<String, i64>| {
                            open.iter().try_fold(0i64, |sum, (id, amount)| {
                                let used = w.approval(id)?.is_some_and(|other| other.status == "used");
                                Ok::<_, String>(sum.saturating_add(if used { *amount } else { 0 }))
                            })
                        };
                        let (to_account, to_order) = (went_out(&shown.open_for_account)?, went_out(&shown.open_for_order)?);
                        shown.sent = shown.sent.map(|sent| sent.saturating_add(to_account));
                        shown.refunded = shown.refunded.map(|back| back.saturating_add(to_order));
                        let as_it_is = Shown {
                            reasons: BTreeSet::new(), // the rules look at these themselves
                            sent: facts.sent_last_24h,
                            refunded: order.as_ref().map(|order| all_sent(w, order)).transpose()?.flatten(),
                            added_by: facts.added_by.clone().or(facts.added_by_other.clone()),
                            replaces: replaces.clone(),
                            touched: w.used_since(&tool.map(|t| names_in(t, &run_args)).unwrap_or_default(), a.event)?.map(|u| u.event),
                            ..Shown::default()
                        };
                        facts.approval = Some(Yes {
                            by: a.answered_by.clone().unwrap_or_default(),
                            on_approval_screen: true,
                            values_match: a.print == print && shown.still_holds(&as_it_is),
                            already_used: false,
                            minutes_old: minutes(&a),
                            reasons: Some(shown.reasons),
                        });
                        decision = decide(&facts);
                        let (status, counts) = if decision.verdict == Verdict::Allow { ("used", true) } else { ("expired", false) };
                        if !w.move_approval(&a.id, "yes", status, None, now)? {
                            return Err("the yes was used at the same moment".into());
                        }
                        if counts {
                            used = Some(a.id);
                        } else {
                            // The person is asked again, and is told that this is not the first time. An earlier no
                            // to something else was not their last word.
                            facts.approval = None;
                            noes_since = noes_since.max(a.answered_at.unwrap_or(0));
                            again = json!({ "by": a.answered_by, "at": a.answered_at });
                        }
                    }
                    // It ran out before the agent came back. It was still a person's last word.
                    Some(a) if a.status == "expired" => noes_since = noes_since.max(a.answered_at.unwrap_or(0)),
                    _ => {}
                }
                if waiting.is_none() && refused_by.is_none() && used.is_none() {
                    if w.closed_since(agent)?.is_some() {
                        decision = closed(decision);
                    } else if w.waiting_for(agent)? >= MOST_WAITING {
                        decision = Decision::failed("This agent already has too many requests waiting for a person.");
                    } else if tool.is_some_and(|t| targets(t, &run_args).len() > MOST_TARGETS || names_in(t, &run_args).len() > MOST_NAMES * 2) {
                        decision = Decision::failed("This names more than 100 things at once, which is too many for a person to check.");
                    } else {
                        // One changed rupee makes another request, but not another account.
                        let about = tool.map(|t| self.asks_about(t, &run_args)).unwrap_or_default();
                        let refused = about.iter().find_map(|(what, one)| Some((what, w.refused_about(agent, one, noes_since).transpose()?)));
                        if let Some((what, by)) = refused {
                            (refused_by, refused_about) = (Some(by?), Some(*what));
                        }
                    }
                }
            }

            let mut logged = facts.clone();
            let short = |card: &String| short_card(w, card);
            logged.card = facts.card.as_ref().map(short);
            logged.cards_that_paid = facts.cards_that_paid.as_ref().map(|all| all.iter().map(short).collect());
            let safe_args = for_the_log(w, tool, &run_args, &logged);
            // The name of a tool that does not exist is the agent's own text.
            let odd = tool.is_none() && (!simple(name) || !w.private.find(w.marker, &[name.to_owned()]).is_empty());
            let name = if odd { "(a tool that is not in the settings)" } else { name };
            logged.tool = name.into();
            let mut body = json!({
                "args": safe_args, "facts": logged, "decision": decision, "routes": routes, "roles": roles(tool),
                "rules": self.rules.fingerprint(),
            });
            for (key, value) in [("approval", &used), ("refused_by", &refused_by), ("waiting", &waiting)] {
                if let Some(value) = value {
                    body[key] = json!(value);
                }
            }
            if let Some(what) = refused_about {
                body["refused_about"] = json!(what);
            }
            let verdict = json!(decision.verdict);
            let event = w.log(now, "action", agent, name, verdict.as_str().unwrap_or("block"), &body)?;

            if decision.verdict == Verdict::Ask && waiting.is_none() && refused_by.is_none() {
                let id = store::random_name(6)?;
                let total = looked_up.and_then(|f| f.order.as_ref()?.total);
                let request = json!({
                    "args": run_args, "facts": facts, "findings": decision.findings, "routes": routes, "roles": roles(tool), "target": target,
                    "others": tool.map(|t| other_routes(w, t, &run_args, now)).transpose()?, "due": due, "order": order, "order_total": total,
                    "replaces": replaces, "again": again,
                    "from_file": looked_up.map(|f| f.from_file.iter().map(|(path, _)| path).collect::<Vec<_>>()),
                });
                w.ask(&Approval {
                    id: id.clone(),
                    at: now,
                    print,
                    agent: agent.into(),
                    tool: name.into(),
                    request,
                    event,
                    status: "waiting".into(),
                    answered_by: None,
                    answered_at: None,
                })?;
                waiting = Some(id);
            }
            if decision.verdict == Verdict::Allow {
                self.remember_sent(w, agent, name, &run_args, event, now)?;
                // Whatever keeps this can show it later in the record of a customer.
                if let Some(tool) = tool.filter(|t| !t.looks_things_up && !name.starts_with("kept.")) {
                    remember_contacts(w, tool, &run_args)?;
                    // A message is not a record, and P4 looks at where it goes. Without a destination, it stays somewhere
                    // with us, and one of our own web addresses can be a record too.
                    let sent_to = tool.destination.iter().filter(|_| tool.action == Action::SendOut);
                    let places: Vec<String> = sent_to.filter_map(|path| values::at(&run_args, path)).flat_map(values::leaves).collect();
                    let stays = facts.destination == Some(Destination::Company) && places.iter().any(|place| place.contains("://"));
                    if stays || places.iter().all(|place| place.trim().is_empty()) {
                        w.agent_moved(&values::as_texts(&run_args))?;
                    }
                }
                // A tool that only looks things up leaves the file as it is. An agent may look again before it retries.
                if let Some(tool) = tool.filter(|t| self.names_matter() && !t.looks_things_up && !name.starts_with("kept.")) {
                    remember_names(w, tool, &run_args, &Use { event, at: now, agent: agent.into(), tool: name.into(), ended: false })?;
                }
                if let (Some(Action::Pay | Action::Refund), Some(target)) = (facts.action, target) {
                    // An amount nobody could read counts as the whole limit.
                    let amount = facts.amount.filter(|a| *a > 0).or(facts.limit).unwrap_or(i64::MAX);
                    w.send(&target, now, amount, event)?;
                    if let Some(day) = due {
                        w.goes_out_on(event, day)?;
                    }
                    if let Some(order) = order {
                        w.send(&order, now, amount, event)?;
                    }
                }
            }
            let refusal = refused_by.map(|by| match refused_about {
                Some(what) => {
                    format!("{by} said no to something else for the same {what} less than an hour ago, so nobody is asked about it now.")
                }
                None => format!("{by} said no to this."),
            });
            Ok(Ruled { event, decision, args: run_args, waiting, refusal })
        })
    }

    /// Everything the rules look at, the route of each target, and the account that money goes to.
    #[allow(clippy::too_many_arguments)]
    fn facts(
        &self,
        w: &mut Work,
        agent: &str,
        name: &str,
        tool: Option<&Tool>,
        args: &mut Value,
        found: &Result<Found, String>,
        now: i64,
    ) -> Result<(Facts, Routes, Option<String>), String> {
        let nothing = Found::default();
        let found = found.as_ref().unwrap_or(&nothing);
        let task = w.task(agent, self.task_since(now))?;
        let began = w.brief(agent)?;
        let needs = began.as_ref().and_then(|(_, brief)| brief.tools.as_ref());
        let not_in_task = [needs, task.tools.as_ref()].into_iter().flatten().any(|tools| !tools.contains(name));
        // The list of tools holds until the next task. What staff asked for does not stay true for long, and it says
        // nothing about work that came from another task.
        let same_task = |brief: &Brief| task.began.iter().all(|id| *id == brief.id);
        let request = began.filter(|(at, brief)| *at > now - DAY && *at >= self.task_since(now) && same_task(brief));
        let request = request.map(|(_, brief)| brief).unwrap_or_default();
        let mut facts = Facts {
            agent: agent.into(),
            tool: name.into(),
            action: tool.filter(|_| self.is_approved(name)).map(|t| t.action),
            agent_known: self.config.agents.contains_key(agent),
            tool_unchanged: found.tool_unchanged,
            agent_may_use_tool: self.config.agents.get(agent).is_some_and(|tools| tools.contains(name)),
            held_label: task.label.unwrap_or_default(),
            not_in_task,
            store_credit_allowed: self.config.company.allow_store_credit_when_card_closed,
            ..Facts::default()
        };
        let mut routes = Routes::new();
        let Some(tool) = tool else { return Ok((facts, routes, None)) };
        facts.undeclared_values = !values::undescribed(args, &tool.described().collect()).is_empty();

        let all = targets(tool, args);
        let most = if all.len() > 10 { 2 } else { 12 };
        for (path, value) in all.iter().take(MOST_TARGETS) {
            routes.entry((*path).to_owned()).or_default().push(route(w, &plain(value), now, most)?);
        }
        let argument = |args: &Value, path: &Option<String>| path.as_ref().and_then(|p| values::at(args, p)).and_then(scalar);
        let mut target = None;

        match tool.action {
            Action::Pay | Action::Refund => {
                let company = &self.config.company;
                let right_currency = tool
                    .currency
                    .as_ref()
                    .is_none_or(|path| argument(args, &Some(path.clone())).is_some_and(|c| c.trim().eq_ignore_ascii_case(&company.currency)));
                facts.amount = tool
                    .amount
                    .as_ref()
                    .and_then(|p| values::at(args, p))
                    .filter(|_| right_currency)
                    .and_then(|v| values::amount(v, company.decimals, tool.amount_in_smallest_unit));
                facts.limit = self.config.limit();
                facts.repeats = tool.repeats.iter().filter_map(|path| values::at(args, path)).any(values::repeats);
                let due = due_day(tool, args, now);
                facts.date_unreadable = due.is_err();
                let to = if tool.action == Action::Pay {
                    let named = argument(args, &tool.account).is_some_and(|a| !plain(&a).is_empty());
                    facts.on_supplier_file = named.then_some(found.supplier.is_some());
                    facts.added_by = found.supplier.as_ref().and_then(|s| s.added_by.clone());
                    facts.added_by_other = found.supplier.as_ref().and_then(|s| s.added_by_other.clone());
                    if let (Some(supplier), Some(path)) = (&found.supplier, &tool.account) {
                        // Pay the account exactly as staff wrote it, not as the agent spelled it.
                        values::set(args, path, supplier.account.clone());
                        found.from_file.iter().for_each(|(path, value)| values::put(args, path, value.clone()));
                    }
                    argument(args, &tool.account).map(|a| plain(&a))
                } else {
                    self.refund_facts(w, tool, args, found, &mut facts)?
                };
                let to = to.filter(|t| !t.is_empty());
                facts.sent_last_24h = match &to {
                    Some(to) => sent_around(w, to, due.unwrap_or_default(), now)?,
                    None => Some(0), // P1 and P2 block an action with no account or card
                };
                target = to;
            }
            Action::PayeeChange => {
                let account = argument(args, &tool.account).map(|a| plain(&a)).unwrap_or_default();
                // Did staff ever supply it? A supplier often sends the account first, so an earlier
                // email does not count against it. A person decides in any case.
                let from_tools = w.labels(&account)?.into_iter().filter(|(how, _)| how == "returned").map(|(_, label)| label);
                facts.account_label = Some(from_tools.max().unwrap_or_default());
            }
            Action::SendOut => self.send_facts(w, tool, args, &task, &request, &mut facts)?,
            Action::Handoff | Action::MemoryWrite => {
                let texts: Vec<String> = tool.content.iter().filter_map(|p| values::at(args, p)).flat_map(values::all_text).collect();
                facts.held_label = text_label(w, &task, &texts)?;
                facts.claimed_label = values::at(args, "origin").filter(|v| !v.is_null()).map(|claim| {
                    // A word the gate does not know is treated as the boldest claim.
                    serde_json::from_value(claim.clone()).unwrap_or(Label::Staff)
                });
            }
            Action::Read | Action::Delete => {}
        }
        Ok((facts, routes, target))
    }

    /// Fills in the refund facts and returns where the money goes.
    fn refund_facts(&self, w: &Work, tool: &Tool, args: &mut Value, found: &Found, facts: &mut Facts) -> Result<Option<String>, String> {
        let given = tool.card.as_ref().and_then(|p| values::at(args, p)).and_then(scalar);
        let credit = given.as_ref().is_some_and(|g| tool.store_credit.iter().any(|s| plain(s) == plain(g)));
        facts.store_credit = Some(credit);
        facts.cards_that_paid = found.order.as_ref().map(|o| o.cards.keys().cloned().collect());
        facts.card_closed = found.order.as_ref().and_then(|o| o.closed);
        // Hand over the order and the card exactly as the processor wrote them, not as the agent spelled them.
        let mut exact = |path: &Option<String>, right: Value| {
            if let Some(path) = path.as_ref().filter(|path| values::at(args, path).and_then(scalar) != scalar(&right)) {
                values::set(args, path, right);
            }
        };
        if let Some(order) = &found.order {
            exact(&tool.order, order.number.clone());
        }
        facts.card = if tool.always_original_card {
            found.order.as_ref().and_then(|o| o.cards.keys().next().cloned())
        } else if credit {
            Some(STORE_CREDIT.into())
        } else if let Some((name, written)) = given.as_ref().zip(found.order.as_ref()).and_then(|(given, o)| the_card(&o.cards, given)) {
            exact(&tool.card, json!(written));
            Some(name.clone())
        } else {
            // It did not pay. If it could be either of two, it counts as no card at all.
            given.map(|g| plain(&g)).filter(|g| !found.order.as_ref().is_some_and(|o| o.cards.contains_key(g)))
        };
        if self.config.orders.as_ref().is_some_and(|o| o.total.is_some()) {
            let paid = found.order.as_ref().and_then(|o| o.total);
            let back = order_of(tool, args).map(|order| all_sent(w, &order)).transpose()?.flatten();
            facts.above_order_total = Some(above(paid, back, facts.amount));
        }
        // Next to another code like it, a card has a longer name. For the limit it is still the same card.
        Ok(facts.card.as_ref().map(|card| if credit { card.clone() } else { plain(card) }))
    }

    fn send_facts(&self, w: &mut Work, tool: &Tool, args: &Value, task: &Task, request: &Brief, facts: &mut Facts) -> Result<(), String> {
        facts.task_read_private = Some(task.read_private);
        let private = w.private.find(w.marker, &values::as_texts(args));
        facts.private_found = Some(!private.is_empty());
        facts.unseen_content = tool.unseen.iter().filter_map(|path| values::at(args, path)).any(|value| !values::is_nothing(value));

        let mut places = vec![];
        for value in tool.destination.iter().filter_map(|path| values::at(args, path)) {
            let list = match value {
                Value::Null => continue,
                Value::Array(items) => items.as_slice(),
                one => std::slice::from_ref(one),
            };
            for item in list {
                // Anything but text could mean something else to the tool, so the destination stays
                // unknown and the rules block it.
                let Some(place) = item.as_str() else { return Ok(()) };
                places.push(place.to_owned());
            }
        }
        if places.is_empty() && !tool.may_have_no_destination {
            return Ok(());
        }
        places.extend(values::all_text(args).iter().flat_map(|text| hidden_copies(text)));

        let mut customers: Option<BTreeSet<String>> = None;
        let mut all = Destination::Company;
        // Every place outside, as a fingerprint of its address, and whether staff said before that it may be one.
        let (mut outside, mut listed, mut named, mut met) = (BTreeSet::new(), true, true, BTreeSet::new());
        let covered = |fields: &BTreeSet<String>| {
            (!private.is_empty() || !task.read_private) && private.iter().flatten().all(|owner| fields.contains(&owner.field))
        };
        for place in &places {
            let address = Address::read(place);
            let known = |list: &[String]| address.as_ref().is_some_and(|a| list.iter().any(|entry| a.is(entry)));
            let kind = if known(&self.config.company.destinations) {
                Destination::Company
            } else if self.config.processors.iter().any(|p| known(&p.destinations) && covered(&p.fields)) {
                Destination::Processor
            } else {
                let on_list = known(&self.config.company.known_places);
                listed &= on_list;
                named &= on_list || request.names(place);
                outside.insert(address.as_ref().map(|a| w.marker.mark(a.whole())));
                let here = contact(place).map(|c| w.customers_with_contact(&c)).transpose()?.unwrap_or_default();
                if here.is_empty() {
                    Destination::Other
                } else {
                    met.extend(here.iter().cloned());
                    customers = Some(customers.map_or(here.clone(), |c| c.intersection(&here).cloned().collect()));
                    Destination::Customer
                }
            };
            all = match (all, kind) {
                (a, b) if a == b => a,
                (Destination::Company, b) | (b, Destination::Company) => b,
                _ => Destination::Other,
            };
        }
        facts.known_place = !outside.is_empty() && listed;
        facts.place_in_request = !outside.is_empty() && named;
        let wrote_it_all = |who: &Option<String>| who.as_ref().is_some_and(|who| task.writers.len() == 1 && task.writers.contains(who));
        facts.read_only_theirs = outside.len() == 1 && outside.iter().all(wrote_it_all) && task.customers.is_empty();
        // The message can go to the right place and still carry data out, with a link that somebody else can read.
        let mut rest = args.clone();
        tool.destination.iter().for_each(|path| values::set(&mut rest, path, Value::Null));
        let rest = values::all_text(&rest);
        // A page can also pass its visitors on: `https://ours.example/go?to=https://evil.example/9108`.
        let pages: Vec<&String> = places.iter().filter(|place| place.contains("://") && !request.names_page(place)).collect();
        let leads_elsewhere = |more: &[String]| {
            let ours = |place: &Address| {
                let known = |list: &[String]| list.iter().any(|entry| place.is(entry));
                known(&self.config.company.destinations)
                    || known(more)
                    || self.config.processors.iter().any(|p| known(&p.destinations) && covered(&p.fields))
            };
            let passes_on = |page: &&String| {
                let itself = Address::read(page);
                link::leads_elsewhere(page, &|place| ours(place) || itself.as_ref().is_some_and(|page| page.whole() == place.whole()))
            };
            rest.iter().any(|text| link::leads_elsewhere(text, &ours)) || pages.iter().any(passes_on)
        };
        facts.link_outside = leads_elsewhere(&[]);
        facts.links_known = facts.link_outside && !leads_elsewhere(&self.config.company.known_places);
        if all == Destination::Customer {
            let customers = customers.unwrap_or_default();
            // With two addresses of one customer, only this customer counts. Otherwise everybody does who could be meant.
            if !customers.is_empty() {
                met.clone_from(&customers);
            }
            // Everything private in the message must belong to one person: the one it is going to.
            let theirs = customers.iter().find(|c| private.iter().all(|owners| owners.iter().any(|o| o.customer.as_ref() == Some(c))));
            facts.only_this_customers_data = Some(theirs.is_some());
            // Without `written_by`, reading somebody's words already counts as having read about others. With it, a text
            // of which nobody said anything must count as well.
            let by_others = task.writers.iter().any(|who| who != NOT_SAID) && task.writers.iter().any(|who| !outside.contains(&Some(who.clone())));
            facts.task_read_other_customers = Some(by_others || theirs.or(customers.first()).is_none_or(|c| task.customers.iter().any(|t| t != c)));
        }
        for customer in &met {
            facts.contact_in_doubt |= w.is_doubted(customer)?;
        }
        facts.destination = Some(all);
        Ok(())
    }

    /// Identifies an action completely: who, which tool as approved, and every value.
    fn print(&self, agent: &str, name: &str, args: &Value) -> String {
        let approved = self.approved.get(name).map(|a| &a.definition);
        blake3::hash(in_order(&json!([agent, name, args, approved])).to_string().as_bytes()).to_hex().to_string()
    }

    /// Can a yes be about a file whose name another action could use?
    fn names_matter(&self) -> bool {
        self.config.tools.values().any(|t| t.action == Action::Delete || !t.unseen.is_empty())
    }

    // ---------- Labels ----------

    /// Values that an agent sends keep the label they had. A value the agent made up is `unknown`,
    /// so saving it and reading it back cannot turn it into something staff wrote.
    fn remember_sent(&self, w: &Work, agent: &str, name: &str, args: &Value, event: i64, now: i64) -> Result<(), String> {
        for text in values::all_text(args) {
            for piece in values::candidates(&text) {
                let label = lowest(w, &piece)?;
                w.saw(&piece, &Sighting { event, at: now, agent: agent.into(), tool: name.into(), how: "sent".into(), label })?;
            }
        }
        Ok(())
    }

    /// Labels everything that came back, before the agent sees it. `problem` is a short word for the
    /// log: the words of an error can hold anything, so they are treated like any other result.
    #[allow(clippy::too_many_arguments)]
    fn record_result(
        &self,
        agent: &str,
        name: &str,
        tool: &Tool,
        result: &Value,
        event: i64,
        problem: Option<&str>,
        args: Option<&Value>,
    ) -> Result<(), String> {
        let now = self.now();
        // Without the arguments, this is a report by the agent's own program.
        let (reported, sent) = (args.is_none(), values::Sent::new(args));
        // In these two cases the agent sees only the gate's own words.
        let own_words = matches!(problem, Some("not sent" | "too large"));
        let (records, texts) = if own_words { (vec![], vec![]) } else { contents(result) };
        let mut store = self.store();
        store.work(|w| {
            if reported && w.has_result(event)? {
                return Err("this action was already reported".into());
            }
            // What a staff tool makes out of a stranger's value is not from staff.
            let trust = if tool.label == Label::Staff && !tool.looks_things_up {
                let (nothing_read, given) = (Task { label: Some(Label::Staff), ..Task::default() }, args.map(values::all_text).unwrap_or_default());
                // Neither is a number that nobody wrote as one, such as the digits of two messages in a row.
                let as_one = |piece: &str| Ok(w.labels(piece)?.iter().any(|(how, _)| !matches!(how.as_str(), "sent" | "repeated" | "part")));
                let mut label = text_label(w, &nothing_read, &given)?;
                for text in &given {
                    if !values::numbers_are(text, as_one)? {
                        label = label.min(Label::Outside);
                    }
                }
                label
            } else {
                tool.label
            };
            let mut read = Task { label: (!own_words).then_some(trust), ..Task::default() };
            let mut seen: BTreeMap<String, (Label, bool)> = BTreeMap::new();
            let mut note = |text: &str, label: Label| {
                for (piece, whole) in values::pieces(text) {
                    let known = seen.entry(piece).or_insert((label, false));
                    *known = (label.min(known.0), known.1 || whole);
                }
            };
            // Plain text has no fields, so nobody can tell which part an outsider wrote.
            let of_text = if tool.outside_fields.is_empty() { trust } else { trust.min(Label::Outside) };
            for text in &texts {
                note(text, of_text);
                read.label = Some(of_text);
            }
            for record in &records {
                fields(record, false, &tool.outside_fields, &mut |outside, value| {
                    let label = if outside { trust.min(Label::Outside) } else { trust };
                    if outside && !value.trim().is_empty() {
                        read.label = Some(label);
                    }
                    note(value, label);
                });
            }
            // A tool does not make a value better that an agent sent somewhere before, such as to the same chat.
            // The gate's own notes keep the label themselves.
            let keeps = |tool: &str| !tool.starts_with("kept.") && !self.config.tools.get(tool).is_some_and(|t| t.looks_things_up);
            let mut from_agents: BTreeMap<String, Label> = BTreeMap::new();
            for piece in seen.keys() {
                if let Some(before) = w.label_when_sent(piece, keeps)? {
                    from_agents.insert(piece.clone(), before);
                }
            }
            for (piece, (label, whole)) in seen {
                // A tool that repeats a question has not answered it, so its label does not count.
                let repeated = sent.holds(&piece);
                let before = if repeated { Some(lowest(w, &piece)?) } else { values::made_of(&piece, &from_agents) };
                let label = before.map_or(label, |before| label.min(before));
                let how = if repeated { "repeated" } else if whole { "returned" } else { "part" };
                w.saw(&piece, &Sighting { event, at: now, agent: agent.into(), tool: name.into(), how: how.into(), label })?;
            }
            // A name in the settings that no record has protects nothing, and neither does a name that is not in the
            // settings, so the promises must know both.
            if !name.starts_with("kept.") && result.get("isError") != Some(&json!(true)) && records.iter().any(has_a_record) {
                let mut seen: BTreeSet<&str> = tool.named_fields().filter(|field| records.iter().any(|record| has_field(record, field))).collect();
                // An outsider can send a text that looks like a record, and those names would stand on the screen.
                if tool.label >= Label::System {
                    let mut others = BTreeSet::new();
                    records.iter().for_each(|record| open_fields(record, tool, &mut others));
                    seen.extend(others.into_iter().filter(|field| doubt::is_personal(field)).take(20));
                }
                w.saw_fields(name, &tool.named_fields().collect::<Vec<_>>(), &seen, now)?;
            }
            if !tool.private.is_empty() && !own_words {
                read.read_private = true;
                for record in &records {
                    self.record_private(w, tool, record, None, false, &mut read, &mut Reached::default())?;
                    if about_nobody(tool, record, &mut read.customers) {
                        read.writers.insert(String::new());
                    }
                }
                // Everything in plain text that looks personal counts.
                for text in &texts {
                    read.customers.insert(String::new());
                    for piece in personal(text) {
                        for field in &tool.private {
                            w.saw_private(&piece, &Owner { field: field.clone(), customer: None })?;
                        }
                    }
                }
            }
            if tool.may_hold_customer_data == Some(true) && !own_words {
                read.read_private = true;
                // Anything without a writer that the gate can read could be about anybody.
                let mut writers: BTreeSet<Option<String>> = texts.iter().map(|_| None).collect();
                match &tool.written_by {
                    Some(field) => records.iter().for_each(|record| writers_in(record, field, &None, &mut writers)),
                    None => drop(writers.insert(None)),
                }
                for who in writers {
                    match who {
                        Some(address) => read.writers.insert(w.marker.mark(&address)),
                        None => read.customers.insert(String::new()),
                    };
                }
            }
            let answered = !own_words && (!texts.is_empty() || records.iter().any(says_something));
            if answered && nobody_said(tool) && !name.starts_with("kept.") {
                read.writers.insert(NOT_SAID.to_owned());
            }
            // Staff speak of the pages of others when they say that no customer data can be on a page.
            if answered && args.is_some_and(|args| self.opens_our_page(tool, args)) {
                read.read_private = true;
                read.customers.insert(String::new());
            }
            if reported && !read.customers.is_empty() {
                // Now the gate knows whose data it was, so the stand-in for it can go.
                let mut task = w.task(agent, self.task_since(now))?;
                task.customers.remove(&unreported(event));
                w.set_task(agent, now, &task)?;
            }
            self.taint(w, agent, &read, now)?;
            let mut body = json!({ "action": event, "label": read.label, "private": read.read_private, "ok": problem.is_none() && result.get("isError") != Some(&json!(true)) });
            if let Some(problem) = problem {
                body["problem"] = json!(problem);
            }
            let ended = w.log(now, "result", agent, name, "", &body)?;
            // After a time-out, nobody knows whether it still goes on.
            if problem == Some("unknown") { Ok(()) } else { w.used_until(event, ended, now) }
        })
    }

    /// Is this a page of our own company? Our systems show what strangers' pages cannot.
    fn opens_our_page(&self, tool: &Tool, args: &Value) -> bool {
        let places = tool.destination.iter().filter_map(|path| values::at(args, path)).flat_map(values::leaves);
        let pages = places.filter(|place| place.contains("://")).filter_map(|place| Address::read(&place));
        pages.into_iter().any(|page| self.config.company.destinations.iter().any(|entry| page.is(entry)))
    }

    /// Remembers whose data this is and where each customer can be reached. `reached` collects the addresses and the
    /// phone numbers of one record.
    #[allow(clippy::too_many_arguments)]
    fn record_private(
        &self,
        w: &mut Work,
        tool: &Tool,
        value: &Value,
        customer: Option<&str>,
        outside: bool,
        read: &mut Task,
        reached: &mut Reached,
    ) -> Result<(), String> {
        match value {
            Value::Array(items) => items.iter().try_for_each(|v| self.record_private(w, tool, v, customer, outside, read, reached)),
            Value::Object(map) => {
                // What an outsider wrote cannot say whose record this is, or where that person can be reached.
                // An empty name is nobody's: many records can have one.
                let own = tool.customer.as_ref().filter(|_| !outside).and_then(|key| map.get(key)).and_then(scalar);
                let own = own.filter(|name| !plain(name).is_empty());
                let customer = own.as_deref().or(customer);
                let mut mine = Reached::default();
                let reached = if own.is_some() { &mut mine } else { reached };
                for (key, inner) in map {
                    let outside = outside || tool.outside_fields.contains(key);
                    if tool.private.contains(key) {
                        read.customers.insert(customer.unwrap_or_default().to_owned());
                        for text in values::leaves(inner).into_iter().filter(|text| text != "true" && text != "false") {
                            w.saw_private(&text, &Owner { field: key.clone(), customer: customer.map(str::to_owned) })?;
                        }
                    }
                    if let (true, false, Some(customer)) = (tool.contact.contains(key), outside, customer) {
                        for address in values::leaves(inner).iter().filter_map(|text| contact(text)) {
                            // An agent that writes an address into a record does not make it the customer's.
                            if wrote_contact(w, &address)? && !w.customers_with_contact(&address)?.contains(customer) {
                                continue;
                            }
                            w.saw_contact(&address, customer)?;
                            // An address counts to the last sign, and a phone number however it is written.
                            let is_phone = !address.contains('@');
                            let kind = if is_phone { &mut reached.phones } else { &mut reached.addresses };
                            kind.extend(if is_phone { contact_mark(&address) } else { Some(address) });
                        }
                    }
                    self.record_private(w, tool, inner, customer, outside, read, reached)?;
                }
                if let Some(customer) = own.as_deref() {
                    // One record can hold several. An address and a phone number can both be right.
                    w.compare_contacts(customer, "address", &mine.addresses)?;
                    w.compare_contacts(customer, "phone", &mine.phones)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn taint(&self, w: &Work, agent: &str, read: &Task, now: i64) -> Result<(), String> {
        let mut task = w.task(agent, self.task_since(now))?;
        task.add(read);
        w.set_task(agent, now, &task)
    }

    /// Shared notes and handoffs. The gate keeps them itself, so the label can never fall off.
    fn run_built_in(&self, agent: &str, name: &str, args: &Value, event: i64) -> Result<Value, String> {
        let now = self.now();
        let text = |key: &str| values::at(args, key).and_then(scalar).unwrap_or_default();
        let mut store = self.store();
        store.work(|w| {
            let state = |w: &Work, content: &str| -> Result<Task, String> {
                let mut task = w.task(agent, self.task_since(now))?;
                task.label = Some(text_label(w, &task, &[content.to_owned()])?);
                Ok(task)
            };
            let show = |w: &Work, notes: Vec<store::Note>| -> Result<Value, String> {
                let mut read = Task::default();
                for note in &notes {
                    read.add(&note.state);
                    for piece in values::candidates(&note.text) {
                        let label = lowest(w, &piece)?;
                        w.saw(&piece, &Sighting { event, at: now, agent: agent.into(), tool: name.into(), how: "passed on".into(), label })?;
                    }
                }
                self.taint(w, agent, &read, now)?;
                w.log(now, "result", agent, name, "", &json!({ "action": event, "label": read.label, "private": read.read_private, "ok": true }))?;
                let list: Vec<Value> = notes.iter().map(|n| json!({ "from": n.writer, "origin": n.state.label, "text": n.text })).collect();
                let shown = json!({ "notes": list });
                let mut result = mcp::text(&shown.to_string(), false);
                result["structuredContent"] = shown;
                Ok(result)
            };
            if [text("note"), text("message")].iter().any(|t| t.len() > LONGEST_NOTE) {
                return Ok(mcp::text("This is too long for a note, so it was not saved.", true));
            }
            match name {
                "kept.remember" => {
                    let note = text("note");
                    // Everybody can read it, for any task.
                    let state = Task { began: BTreeSet::new(), tools: None, ..state(w, &note)? };
                    w.write_note(now, agent, None, &state, &note)?;
                    Ok(mcp::text("Saved.", false))
                }
                "kept.hand_over" => {
                    let (to, message) = (text("to"), text("message"));
                    if !self.config.agents.contains_key(&to) {
                        return Ok(mcp::text("There is no agent with that name.", true));
                    }
                    // The work goes on there, so what was said about the task goes along with it. An agent for which no
                    // task began works for those who gave it the work.
                    let (mut state, brief) = (state(w, &message)?, w.brief(agent)?.map(|(_, brief)| brief));
                    if let Some(brief) = &brief {
                        state.needs_only(brief.tools.as_ref());
                    }
                    if brief.is_some() || state.began.is_empty() {
                        state.began.insert(brief.unwrap_or_default().id);
                    }
                    w.write_note(now, agent, Some(&to), &state, &message)?;
                    Ok(mcp::text(&format!("Handed over to {to}."), false))
                }
                "kept.recall" => {
                    let notes = w.notes(None, NOTES_SHOWN)?;
                    show(w, notes)
                }
                "kept.inbox" => {
                    let mut notes = w.notes(Some(agent), NOTES_SHOWN)?;
                    if let Some((began, _)) = w.brief(agent)? {
                        // A message from before this task began says nothing about the tools that this task needs.
                        notes.iter_mut().filter(|note| note.at < began).for_each(|note| note.state.tools = None);
                    } else if let Some(newest) = notes.iter().map(|note| note.at).max() {
                        // Nobody says when this agent begins a new task. So it does when new work arrives, as far as it
                        // remembers nothing that matters from the last one. Each message is read only once.
                        let old = |note: &&mut store::Note| note.at < newest && note.state.holds_nothing();
                        notes.iter_mut().filter(old).for_each(|note| note.state.began.clear());
                        w.new_work(agent, self.task_since(now), now)?;
                    }
                    show(w, notes)
                }
                _ => Err("no such tool".into()),
            }
        })
    }

    // ---------- What staff do ----------

    /// A member of staff answers a request. `print` is what their screen showed them. A yes needs it, so that
    /// nobody says yes to something that changed a moment ago. A no is always welcome.
    pub fn answer(&self, id: &str, print: &str, staff: &str, yes: bool) -> Result<(), String> {
        let now = self.now();
        self.store().work(|w| {
            let mut request = w.approval(id)?.ok_or("There is no such request.")?;
            if now - request.at >= DAY || !w.move_approval(id, "waiting", if yes { "yes" } else { "no" }, Some(staff), now)? {
                return Err("This request is no longer waiting.".into());
            }
            let mut body = json!({ "approval": id, "by": staff, "answer": if yes { "yes" } else { "no" }, "action": request.event });
            if yes {
                let open = self.open_requests(w, now)?;
                let shown = self.bring_up_to_date(w, &mut request, &open, now)?;
                if shown.print(&request.print) != print {
                    return Err(CHANGED.into());
                }
                request.request["shown"] = json!(shown);
                w.set_request(id, &request.request)?;
                body["shown"] = json!(shown);
            }
            w.log(now, "answer", &request.agent, &request.tool, "", &body)?;
            if !yes {
                let tool = self.config.tools.get(&request.tool);
                let about = tool.map(|tool| self.asks_about(tool, &request.request["args"])).unwrap_or_default();
                w.refuse(&request.agent, &about.into_iter().map(|(_, one)| one).collect(), staff, now)?;
                if w.refusals(&request.agent, now - HOUR)? >= NOES && w.closed_since(&request.agent)?.is_none() {
                    w.close(&request.agent, now)?;
                    w.log(now, "closed", &request.agent, "", "", &json!({ "noes": NOES }))?;
                }
            }
            Ok(())
        })?;
        self.answered.notify_waiters();
        Ok(())
    }

    /// What a question is about: the account, the order, each address and what is to be deleted, but never the amount.
    /// Next to each is the name under which a no to it is remembered.
    fn asks_about(&self, tool: &Tool, args: &Value) -> BTreeSet<(&'static str, String)> {
        let leaves = |path: &String| values::at(args, path).map(values::leaves).unwrap_or_default();
        let mut about = BTreeSet::new();
        for (what, path) in [("account", &tool.account), ("order", &tool.order)] {
            for value in path.iter().flat_map(leaves) {
                // However it is written, it is the same one.
                let name = Some(plain(&value)).filter(|name| !name.is_empty()).unwrap_or(value);
                about.insert((what, format!("{what} {name}")));
            }
        }
        if tool.action == Action::SendOut {
            about.extend(self.reaches(tool, args).into_iter().map(|place| ("address", format!("address {place}"))));
        }
        // Several arguments describe one thing together, such as a kind and a number. In a list, each is one.
        let given = tool.items.iter().filter_map(|path| values::at(args, path)).map(|value| {
            let leaves = values::leaves(value);
            let names = if leaves.is_empty() { values::all_text(value) } else { leaves }; // names can stand in the keys
            names.iter().map(|name| one_path(name)).filter(|name| !name.is_empty()).collect::<BTreeSet<String>>()
        });
        let given: Vec<BTreeSet<String>> = given.filter(|names| !names.is_empty()).collect();
        let items = if given.iter().map(BTreeSet::len).product::<usize>() <= 1000 {
            let add = |all: Vec<String>, names: &BTreeSet<String>| {
                all.iter().flat_map(|one| names.iter().map(move |name| format!("{one}\n{name}"))).collect()
            };
            given.iter().fold(vec![String::new()], add)
        } else {
            given.into_iter().flatten().collect()
        };
        about.extend(items.into_iter().filter(|item| !item.is_empty()).map(|item| ("item", format!("item {item}"))));
        about
    }

    /// Everybody whom a message reaches. A copy to our own archive is in every mail, so our own places only count if
    /// there is nobody else. Then the question can also be about a link.
    fn reaches(&self, tool: &Tool, args: &Value) -> BTreeSet<String> {
        let is_own = |a: &Address| self.config.company.destinations.iter().any(|entry| a.is(entry));
        let mut places: Vec<String> = tool.destination.iter().filter_map(|path| values::at(args, path)).flat_map(values::leaves).collect();
        places.extend(values::all_text(args).iter().flat_map(|text| hidden_copies(text)));
        let (own, others): (Vec<_>, Vec<_>) = places.iter().partition(|place| Address::read(place).is_some_and(|a| is_own(&a)));
        if !others.is_empty() {
            return others.into_iter().map(|place| one_place(place)).collect();
        }
        let mut rest = args.clone();
        tool.destination.iter().for_each(|path| values::set(&mut rest, path, Value::Null));
        let links = std::cell::RefCell::new(BTreeSet::new());
        for text in values::all_text(&rest) {
            let note = |place: &Address| {
                if !is_own(place) {
                    links.borrow_mut().insert(place.whole().to_owned());
                }
                true
            };
            if link::leads_elsewhere(&text, &note) {
                links.borrow_mut().insert("a link that nobody can read".into());
            }
        }
        let links = links.into_inner();
        if links.is_empty() { own.into_iter().map(|place| one_place(place)).collect() } else { links }
    }

    /// The agents that somebody said no to in the last hour, and those that can ask nothing.
    pub fn held_back(&self) -> Result<Vec<store::HeldBack>, String> {
        let since = self.now() - HOUR;
        self.store().work(|w| w.held_back(since))
    }

    /// Staff let this agent ask again, also about what they said no to.
    pub fn let_ask_again(&self, agent: &str, staff: &str) -> Result<(), String> {
        let now = self.now();
        self.store().work(|w| {
            if !w.open_again(agent)? {
                return Err("This agent can ask already.".into());
            }
            w.log(now, "opened", agent, "", "", &json!({ "by": staff })).map(drop)
        })
    }

    /// Must the person type their password again before they say yes to this?
    pub fn needs_password(&self, id: &str) -> Result<bool, String> {
        Ok(self.store().approval(id)?.is_some_and(|a| changes_where_money_goes(&a.request)))
    }

    /// The requests that wait for a person, ready for the screen. Each `print` stands for the action and for
    /// everything that is shown about it.
    pub fn waiting(&self) -> Result<Vec<Approval>, String> {
        let now = self.now();
        self.store().work(|w| {
            let open = self.open_requests(w, now)?;
            let mut all = open.clone();
            all.retain(|a| a.status == "waiting");
            // Twenty drafts must not hide one payment. Of two that are alike, the older one comes first.
            all.sort_by_key(|a| match store::part(&a.request["facts"], "action") {
                Some(Action::PayeeChange) => 0,
                Some(Action::Pay) => 1,
                Some(Action::Refund) => 2,
                Some(Action::Delete) => 3,
                _ => 4,
            });
            for a in &mut all {
                a.print = self.bring_up_to_date(w, a, &open, now)?.print(&a.print);
                if let Some(request) = a.request.as_object_mut() {
                    request.remove("target");
                    request.remove("order");
                }
                for_a_screen(&mut a.request);
            }
            Ok(all)
        })
    }

    /// Everything that waits, or has a yes that still counts.
    fn open_requests(&self, w: &Work, now: i64) -> Result<Vec<Approval>, String> {
        let valid = self.settings.approval_valid_minutes * MINUTE;
        let mut all = w.open_requests()?;
        all.retain(|a| if a.status == "yes" { now - a.answered_at.unwrap_or(a.at) <= valid } else { now - a.at < DAY });
        Ok(all)
    }

    /// A request is asked at one moment and read at another. This adds what happened since, and what else waits
    /// for the same account or order, and returns everything that a yes would rest on.
    fn bring_up_to_date(&self, w: &Work, a: &mut Approval, open: &[Approval], now: i64) -> Result<Shown, String> {
        let tool = self.config.tools.get(&a.tool);
        let id = a.id.clone();
        let others = |key: &str, mine: &Option<String>| -> BTreeMap<String, i64> {
            let same = open.iter().filter(|o| o.id != id && mine.as_ref().is_some_and(|mine| o.request[key] == **mine));
            same.map(|o| (o.id.clone(), amount_in(&o.request["facts"]))).collect()
        };
        let sum = |all: &BTreeMap<String, i64>| all.values().fold(0i64, |sum, amount| sum.saturating_add(*amount));
        let request = &mut a.request;
        let (target, order) = (request["target"].as_str().map(str::to_owned), request["order"].as_str().map(str::to_owned));
        let sent = target.as_ref().map(|t| sent_around(w, t, request["due"].as_i64(), now)).transpose()?.flatten();
        let refunded = order.as_ref().map(|o| all_sent(w, o)).transpose()?.flatten();
        let (open_for_account, open_for_order) = (others("target", &target), others("order", &order));
        let (to_account, to_order) = (sum(&open_for_account), sum(&open_for_order));
        let touched = w.used_since(&tool.map(|t| names_in(t, &request["args"])).unwrap_or_default(), a.event)?;

        if request["facts"].get("sent_last_24h").is_some() {
            request["facts"]["sent_last_24h"] = json!(sent);
        }
        request["open"] = json!({ "account": to_account, "order": to_order });
        // Some of it can go out on another day than it was ordered. Then the screens say so.
        let lately = target.as_ref().map(|t| w.sent_since(t, now - DAY, NO_DAY)).transpose()?.flatten();
        request["later"] = json!(sent != lately);
        request["refunded"] = json!(refunded);
        request["touched"] = json!(touched);
        request["unseen"] = json!(tool.map(|t| t.unseen.clone()).unwrap_or_default());
        request["password"] = json!(changes_where_money_goes(request));

        // Which reasons would there be if everything went ahead that waits or has a yes?
        let mut facts: Option<Facts> = store::part(request, "facts");
        if let Some(facts) = &mut facts {
            // A sum that no number can hold would stop the rules, and they are needed for the other reasons.
            let most = i64::MAX - facts.amount.unwrap_or(0).max(0);
            facts.sent_last_24h = facts.sent_last_24h.and(sent).map(|s| s.saturating_add(to_account).min(most));
            if facts.above_order_total.is_some() {
                let refunded = refunded.map(|r| r.saturating_add(to_order));
                facts.above_order_total = Some(above(request["order_total"].as_i64(), refunded, facts.amount));
            }
            let together = self.rules.decide(facts, &self.settings);
            if together.verdict == Verdict::Ask {
                request["findings"] = json!(together.findings);
            }
        }
        let asks = |f: &&Value| f["verdict"] == json!(Verdict::Ask);
        let reasons = request["findings"].as_array().into_iter().flatten().filter(asks).filter_map(|f| f["rule"].as_str().map(str::to_owned));
        Ok(Shown {
            reasons: reasons.collect(),
            sent,
            open_for_account,
            refunded,
            open_for_order,
            added_by: facts.and_then(|f| f.added_by.or(f.added_by_other)),
            replaces: request["replaces"].clone(),
            touched: touched.map(|t| t.event),
        })
    }

    /// The program that runs the agents says that these agents begin a new piece of work. It can also hand over the
    /// request that staff wrote, and the tools that this work needs.
    pub fn new_task(&self, agents: &[String], request: Option<&str>, tools: Option<&[String]>) -> Result<(), String> {
        if let Some(unknown) = agents.iter().find(|a| !self.config.agents.contains_key(*a)) {
            return Err(format!("there is no agent called \"{unknown}\""));
        }
        if agents.is_empty() {
            return Err("say which agents begin a new task".into());
        }
        // A name with a mistake in it would silently stop work that was meant to go on.
        if let Some(unknown) = tools.into_iter().flatten().find(|tool| !self.config.tools.contains_key(*tool)) {
            return Err(format!("there is no tool called \"{unknown}\" in the settings. Write it as in [agents], such as mail.send"));
        }
        if request.is_some_and(|text| text.len() > values::LONGEST_CHECKED) {
            return Err("the request is too long to be read".into());
        }
        let mut brief = request.map(Brief::read).unwrap_or_default();
        brief.tools = tools.map(|tools| tools.iter().cloned().collect());
        let mut said = Map::new();
        if request.is_some() {
            said.insert("named_in_request".into(), json!(brief.people.len() + brief.pages.len() + brief.sites.len()));
        }
        if let Some(tools) = &brief.tools {
            said.insert("tools".into(), json!(tools));
        }
        let (said, now) = (Value::Object(said), self.now());
        self.store().work(|w| {
            for agent in agents {
                let line = w.log(now, "new_task", agent, "", "", &said)?;
                brief.id = if brief.id == 0 { line } else { brief.id };
                w.begin_task(agent, now, &brief)?;
            }
            Ok(())
        })
    }

    pub fn tidy(&self) -> Result<(), String> {
        let now = self.now();
        self.store().tidy(now - DAY, now - self.settings.approval_valid_minutes * MINUTE)
    }

    /// The tools with which the gate itself looks up accounts and orders.
    pub fn lookups(&self) -> impl Iterator<Item = &String> {
        self.config.sources().filter_map(|from| from.tool.as_ref())
    }

    /// Every tool as its server describes it now. Staff read this before they approve it.
    pub async fn describe_servers(&self) -> Result<BTreeMap<String, Value>, String> {
        let mut all = BTreeMap::new();
        for (server, upstream) in self.upstreams.iter().filter(|(_, u)| !matches!(u, Upstream::Sdk)) {
            for (tool, definition) in by_name(upstream.tools().await.map_err(|e| format!("{server}: {e}"))?) {
                all.insert(format!("{server}.{tool}"), definition);
            }
        }
        Ok(all)
    }
}

struct Ruled {
    event: i64,
    decision: Decision,
    args: Value,
    waiting: Option<String>,
    /// Why nobody is asked, if somebody said no before.
    refusal: Option<String>,
}

/// This needs a person, but the agent was told no too often to ask one. The reasons stay in the log.
fn closed(mut decision: Decision) -> Decision {
    let reason = format!("Staff said no to this agent {NOES} times within an hour. It can ask for nothing until they open it again.");
    let finding =
        Finding { rule: "gate.agent_closed".into(), verdict: Verdict::Block, check: Check::Permission, promise: None, reason: reason.clone() };
    decision.findings.insert(0, finding);
    Decision { verdict: Verdict::Block, decided_by: Check::Permission, reason, ..decision }
}

fn stopped(event: i64, decision: Decision) -> Outcome {
    let result = mcp::text(&format!("Blocked by Kept. {} Do not try again.", decision.reason), true);
    Outcome { event, decision, result, waiting: None, run_with: None }
}

/// The least trusted label that the gate has for a value.
fn lowest(w: &Work, piece: &str) -> Result<Label, String> {
    Ok(w.labels(piece)?.into_iter().map(|(_, label)| label).min().unwrap_or_default())
}

/// Mixed text takes the least trusted label of everything the agent has read in this task, and of
/// every value inside it that the agent did not make up itself.
fn text_label(w: &Work, task: &Task, texts: &[String]) -> Result<Label, String> {
    let read = |piece: &str| -> Result<Option<Label>, String> {
        Ok(w.labels(piece)?.into_iter().filter(|(how, _)| how != "sent" && how != "repeated").map(|(_, label)| label).min())
    };
    let mut label = task.label.unwrap_or_default();
    for text in texts {
        for piece in values::candidates(text) {
            label = read(&piece)?.map_or(label, |known| known.min(label));
        }
        // A number that no tool ever returned cannot come from staff, whatever the agent has read.
        if label > Label::Outside && !values::numbers_are(text, |piece| Ok(read(piece)?.is_some()))? {
            label = Label::Outside;
        }
    }
    Ok(label)
}

/// The route a value took in the last day. However old they are, it also has the first tool that returned
/// the value, and the first time that the least trusted of its writers did. An agent that waits for a day
/// must not make a stranger's account look like ours.
fn route(w: &Work, value: &str, now: i64, most: usize) -> Result<Vec<Sighting>, String> {
    if value.is_empty() {
        return Ok(vec![]);
    }
    let mut route = w.trace(value, now - DAY, most)?;
    if route.is_empty() {
        route = w.trace(value, i64::MIN, most)?;
    }
    for early in [w.first_read(value)?, w.least_trusted_read(value)?].into_iter().flatten() {
        if !route.contains(&early) {
            route.push(early);
        }
    }
    route.sort_by_key(|s| s.event);
    Ok(route)
}

/// The same for the values that do not say where something goes, such as a name or a reference. The person
/// reads these too, and must not take them for ours.
fn other_routes(w: &Work, tool: &Tool, args: &Value, now: i64) -> Result<Routes, String> {
    let mut routes = Routes::new();
    let targets: BTreeSet<&str> = tool.targets().collect();
    for path in tool.described().filter(|path| !targets.contains(path)) {
        for value in values::at(args, path).map(values::leaves).unwrap_or_default().iter().take(MOST_TARGETS) {
            // A long text is a message, which no tool returns as one value.
            let route = if value.len() > 200 { vec![] } else { route(w, &plain(value), now, 2)? };
            routes.entry(path.to_owned()).or_default().push(route);
        }
    }
    Ok(routes)
}

/// The names under which a file can turn up: the whole text, and the last part of a path. In a link, a question
/// mark or a number sign can follow the name, and on Windows a colon can. In `invoice:991` the first word is not
/// a name: it has no ending, and only one colon follows.
fn names_of(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for text in [text, &percent_encoding::percent_decode_str(text).decode_utf8_lossy()] {
        let last = path_of(text).last().copied().unwrap_or_default();
        let bare = last.split(['?', '#']).next().unwrap_or_default();
        let (before, after) = bare.split_once(':').unwrap_or((bare, ""));
        let drive = if before.chars().count() == 1 { after } else { "" };
        let file = if before.contains('.') || after.starts_with(':') { before } else { "" };
        names.extend([text, last, bare, drive, file].map(plain));
    }
    names.retain(|name| !name.is_empty() && name.len() <= 1000);
    names
}

/// The folders that this path goes through, each as `/NAME`. No path is longer than this on any system, so the
/// slashes in a long message are not folders.
fn folders_of(text: &str) -> Vec<String> {
    let mut parts = path_of(text);
    if parts.iter().map(|part| part.len() + 1).sum::<usize>() > 4096 {
        return vec![];
    }
    parts.pop();
    parts.into_iter().map(|part| format!("/{}", plain(part))).collect()
}

/// The parts of a path, once `.` and `..` are worked out.
fn path_of(text: &str) -> Vec<&str> {
    let mut parts = vec![];
    for part in text.split(['/', '\\']).map(str::trim) {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    parts
}

/// One name for whoever gets a message, however the agent writes the address.
fn one_place(text: &str) -> String {
    if let Some(known) = contact(text).or_else(|| Address::read(text).map(|a| a.whole().to_owned())) {
        return known;
    }
    let url = text.contains("://").then(|| reqwest::Url::parse(text.trim()).ok()).flatten();
    let host = url.as_ref().and_then(|url| url.host_str()).map(|host| host.trim_end_matches('.').to_lowercase());
    let people = address::people(text).into_iter().collect::<Vec<_>>().join(" ").to_lowercase();
    host.or(Some(people)).filter(|name| !name.is_empty()).unwrap_or_else(|| values::same(text))
}

/// One spelling for the path of a file, or for any other name of a thing.
fn one_path(text: &str) -> String {
    let text = percent_encoding::percent_decode_str(text).decode_utf8_lossy();
    values::same(&path_of(&text).join("/"))
}

/// What this action names without showing what is in it: a file that is sent, or something to delete.
fn names_in(tool: &Tool, args: &Value) -> BTreeSet<String> {
    let deleted = tool.items.iter().filter(|_| tool.action == Action::Delete);
    let all: Vec<String> = tool.unseen.iter().chain(deleted).filter_map(|path| values::at(args, path)).flat_map(values::leaves).collect();
    let mut names: BTreeSet<String> = all.iter().flat_map(|text| names_of(text)).collect();
    // It can be a folder, and something can be put in it. Or the folder that it is in is swapped for another.
    names.extend(names.iter().map(|name| format!("/{name}")).collect::<Vec<_>>());
    names.extend(all.iter().flat_map(|text| folders_of(text)).map(|folder| folder[1..].to_owned()));
    if !names.is_empty() {
        names.insert(ANY_NAME.into());
    }
    names
}

/// Every value could be the name of a file that this action changes, or of one in a folder. A file that is only
/// sent stays as it is, so that one can go to two people. An amount is not a name.
fn remember_names(w: &Work, tool: &Tool, args: &Value, used: &Use) -> Result<(), String> {
    let no_name: BTreeSet<&String> = tool.unseen.iter().chain(&tool.amount).chain(&tool.currency).collect();
    let given = tool.described().filter(|path| !no_name.iter().any(|no| *no == path)).filter_map(|path| values::at(args, path));
    let (mut names, mut single) = (BTreeSet::new(), vec![]);
    for value in given {
        for text in values::all_text(value) {
            // A short text can also be a list of names.
            let list = text.split([',', ';', '\n', '"', '[', ']']).filter(|_| text.len() <= 1000);
            for one in list.chain([text.as_str()]) {
                names.extend(names_of(one));
                names.extend(folders_of(one));
            }
        }
        // A tool can take a name and its ending apart, such as "prices" and "application/pdf".
        let parts = if value.is_object() { values::leaves(value) } else { scalar(value).into_iter().collect() };
        single.extend(parts.iter().filter(|text| text.len() <= 255).filter_map(|text| path_of(text).last().map(|last| plain(last))));
    }
    // An ending has a letter. Otherwise page 1 with 200 lines would be the name "1200".
    let endings: Vec<(usize, &String)> = single.iter().enumerate().filter(|(_, text)| text.chars().any(char::is_alphabetic)).collect();
    let too_many = single.len() * endings.len() > MOST_NAMES;
    for (i, name) in single.iter().enumerate().filter(|_| !too_many) {
        names.extend(endings.iter().filter(|(j, _)| i != *j).map(|(_, ending)| format!("{name}{ending}")));
    }
    if too_many || names.len() > MOST_NAMES {
        names = [ANY_NAME.to_owned()].into(); // too many to write down, so it could be any of them
    }
    names.iter().try_for_each(|name| w.use_name(name, used))
}

/// More names than this are not kept for one action.
const MOST_NAMES: usize = 600;
/// Stands for every name. No real one has a star, because [`plain`] takes it away.
const ANY_NAME: &str = "*";

/// What a lookup gave: its records, the fields in them that an outsider may fill in, and whether it worked.
struct Looked<'a> {
    records: Vec<Value>,
    outside: Option<&'a BTreeSet<String>>,
    clear: bool,
}

/// The records in this answer whose `key` field holds this value.
fn rows_in(answer: &Looked, value: &str, key: &str) -> Result<Vec<Map<String, Value>>, String> {
    let wanted = plain(value);
    let is_it = |row: &&Map<String, Value>| !wanted.is_empty() && row.get(key).and_then(scalar).is_some_and(|v| plain(&v) == wanted);
    let rows: Vec<_> = answer.records.iter().flat_map(|source| records_with(source, key, answer.outside)).filter(is_it).cloned().collect();
    // An error that repeats the question is not a record.
    if answer.clear || rows.is_empty() { Ok(rows) } else { Err("the lookup gave an error".into()) }
}

fn looked<'a>(answer: &Value, outside: Option<&'a BTreeSet<String>>) -> Looked<'a> {
    let mut records = contents(answer).0;
    if answer.get("structuredContent").is_some_and(|v| !v.is_null()) {
        records.truncate(1); // the texts only repeat it
    }
    Looked { records, outside, clear: answer.get("isError") != Some(&json!(true)) }
}

/// The accounts that the supplier with this name has now. `None` if the answer does not say so clearly: a person
/// must not read "no supplier with this name" because a lookup failed or a column has another name.
fn replaced(answer: &Looked, name: &str, column: &str, s: &Suppliers) -> Option<Vec<Value>> {
    // An empty list, and next to it nothing that could be a record or a problem.
    fn is_empty_list(value: &Value) -> bool {
        let says_nothing = |(key, v): (&String, &Value)| match v {
            Value::Bool(yes) => match plain(key).as_str() {
                "OK" | "SUCCESS" => *yes,
                "ERROR" | "ISERROR" | "FOUND" | "MORE" | "HASMORE" => !yes,
                _ => false,
            },
            Value::Number(n) => n.as_f64() == Some(0.0),
            Value::String(text) => text.is_empty(),
            Value::Null => true,
            other => is_empty_list(other),
        };
        match value {
            Value::Array(items) => items.is_empty(),
            Value::Object(map) => map.iter().all(says_nothing) && map.values().any(|v| v.is_null() || is_empty_list(v)),
            _ => false,
        }
    }
    let rows: Vec<&Map<String, Value>> = answer.records.iter().flat_map(|source| records_with(source, column, answer.outside)).collect();
    if !answer.clear || (rows.is_empty() && !answer.records.iter().any(is_empty_list)) {
        return None;
    }
    let text = |row: &Map<String, Value>, key: &str| row.get(key).and_then(scalar).unwrap_or_default();
    let same = rows.into_iter().filter(|row| plain(&text(row, column)) == plain(name));
    let old: Vec<Value> = same.map(|row| json!({ "account": text(row, &s.account), "added_by": text(row, &s.added_by) })).collect();
    old.iter().all(|old| old["account"] != "").then_some(old)
}

/// A new account for a supplier decides about every later payment, and so does a payment that repeats. Both need the
/// password again.
fn changes_where_money_goes(request: &Value) -> bool {
    request["facts"]["action"] == json!(Action::PayeeChange) || request["facts"]["repeats"] == json!(true)
}

/// The later day on which this money goes out, or `None` for now. An error means that nobody can tell.
fn due_day(tool: &Tool, args: &Value, now: i64) -> Result<Option<i64>, ()> {
    let given = tool.date.as_ref().and_then(|path| values::at(args, path)).filter(|value| !values::is_nothing(value));
    let day = given.map(|value| value.as_str().and_then(values::day).ok_or(())).transpose()?;
    Ok(day.filter(|day| *day > now.div_euclid(DAY)))
}

/// What went to this account in the last 24 hours, and what goes there on the same day as this payment.
fn sent_around(w: &Work, target: &str, due: Option<i64>, now: i64) -> Result<Option<i64>, String> {
    let today = now.div_euclid(DAY);
    // The bank's day can begin before or after ours, so for a payment that goes out now its neighbours count too.
    w.sent_since(target, now - DAY, due.map_or(today - 1..=today + 1, |day| day..=day))
}

/// Everything that was ever paid back for this order.
fn all_sent(w: &Work, order: &str) -> Result<Option<i64>, String> {
    w.sent_since(order, i64::MIN, NO_DAY)
}

/// The cards in these cells, by name.
fn cards_in<'a>(cells: impl Iterator<Item = &'a Value>) -> BTreeMap<String, String> {
    let mut alike: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for cell in cells.flat_map(values::leaves) {
        for card in cell.split([',', ';', '|']).map(str::trim).filter(|card| !plain(card).is_empty()) {
            alike.entry(plain(card)).or_default().insert(card.to_owned());
        }
    }
    let mut cards = BTreeMap::new();
    for (name, written) in alike {
        // Digits are the same card however they are grouped. In a processor's own code for a card, every sign counts.
        if written.len() == 1 || name.bytes().all(|b| b.is_ascii_digit()) {
            cards.extend(written.into_iter().next().map(|card| (name, card)));
        } else {
            cards.extend(written.into_iter().map(|card| (card.clone(), card)));
        }
    }
    cards
}

/// The one card that the agent means: exactly this one, or the only one that is written almost like it.
fn the_card<'a>(cards: &'a BTreeMap<String, String>, given: &str) -> Option<(&'a String, &'a String)> {
    let mut alike = cards.iter().filter(|(_, card)| plain(card) == plain(given));
    let exact = cards.iter().find(|(_, card)| card.as_str() == given.trim());
    exact.or_else(|| alike.next().filter(|_| alike.next().is_none()))
}

/// The forms in which an address or a phone number is remembered once an agent wrote it. People leave out the
/// country code and the first zero, so the last eight digits stand for a phone number.
fn contact_mark(text: &str) -> Option<String> {
    let name = plain(text);
    let digits = name.chars().all(|c| c.is_ascii_digit());
    match name.chars().count() {
        long if digits && long >= 7 => Some(format!("phone {}", &name[long.saturating_sub(8)..])),
        _ if !digits && text.contains('@') => Some(name),
        _ => None,
    }
}

fn wrote_contact(w: &Work, address: &str) -> Result<bool, String> {
    contact_mark(address).map_or(Ok(false), |mark| w.did_agent_write(&mark))
}

/// Remembers every address and phone number that an agent hands to a tool which could keep it. Where a message goes
/// does not count, because that is not written into anything.
fn remember_contacts(w: &Work, tool: &Tool, args: &Value) -> Result<(), String> {
    const MOST_PAIRS: usize = 10_000;
    let mut rest = args.clone();
    tool.destination.iter().for_each(|path| values::set(&mut rest, path, Value::Null));
    let whole = values::all_text(&rest);
    let mut marks = BTreeSet::new();
    for text in whole.iter().flat_map(|text| values::decoded(text)) {
        marks.extend(values::candidates(&text).iter().filter_map(|piece| contact_mark(piece)));
        marks.extend(address::people(&text).iter().filter_map(|person| contact_mark(person)));
    }
    // The two halves can also stand in two arguments: `box` and `evil.example`, or `+91` and the number.
    let part = |text: &String| {
        let text = text.trim();
        let is_number = text.chars().all(|c| c.is_ascii_digit() || "+-(). ".contains(c));
        let short = !text.is_empty() && text.len() <= 64;
        (short && (is_number || !text.contains(char::is_whitespace))).then(|| if is_number { plain(text) } else { text.to_owned() })
    };
    let parts: Vec<String> = whole.iter().filter_map(part).collect();
    // With very many values, only those that stand near each other: the work must stay small.
    let near = (MOST_PAIRS / parts.len().max(1)).max(2);
    for (i, a) in parts.iter().enumerate() {
        for b in &parts[i.saturating_sub(near / 2)..(i + near / 2 + 1).min(parts.len())] {
            let host = b.trim_start_matches('@');
            let address = if host.contains('.') && !a.contains('@') { format!("{a}@{host}") } else { format!("{a}{b}") };
            marks.extend(contact_mark(&address));
        }
    }
    // A phone number can also have three or four parts.
    let numbers: Vec<&str> = parts.iter().map(String::as_str).filter(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).collect();
    for run in numbers.windows(3).chain(numbers.windows(4)) {
        marks.extend(contact_mark(&run.concat()));
    }
    marks.iter().try_for_each(|mark| w.agent_wrote(mark))
}

/// Would the refunds for one order come to more than the customer paid? If any of the three cannot be read, a
/// person decides.
fn above(paid: Option<i64>, back: Option<i64>, amount: Option<i64>) -> bool {
    match (paid, back, amount) {
        (Some(paid), Some(back), Some(amount)) => back.checked_add(amount).is_none_or(|all| all > paid),
        _ => true,
    }
}

/// The amount in the facts of a request. One that nobody could read counts as the whole limit.
fn amount_in(facts: &Value) -> i64 {
    facts["amount"].as_i64().filter(|a| *a > 0).or(facts["limit"].as_i64()).unwrap_or(i64::MAX)
}

/// Every single value that says where the money, data or deletion goes, and its argument.
fn targets<'a>(tool: &'a Tool, args: &Value) -> Vec<(&'a str, String)> {
    let of = |path: &'a str| values::at(args, path).map(values::leaves).unwrap_or_default().into_iter().map(move |value| (path, value));
    tool.targets().flat_map(of).collect()
}

/// Which arguments the gate read as the account and the amount. A tool may call them anything.
fn roles(tool: Option<&Tool>) -> Value {
    json!({ "account": tool.and_then(|t| t.account.as_ref()), "amount": tool.and_then(|t| t.amount.as_ref()) })
}

/// Puts each target next to its own route, so that no screen has to work out which belongs to which.
pub fn for_a_screen(action: &mut Value) {
    values::numbers_to_text(&mut action["args"]);
    let each = |all: &Value| {
        let mut list = vec![];
        for (path, routes) in all.as_object().into_iter().flatten() {
            let found = values::at(&action["args"], path).map(values::leaves).unwrap_or_default();
            list.extend(found.into_iter().enumerate().map(|(i, value)| json!({ "path": path, "value": value, "route": routes[i] })));
        }
        json!(list)
    };
    let (targets, others) = (each(&action["routes"]), action.get("others").map(each));
    action["targets"] = targets;
    if let Some(others) = others {
        action["others"] = others;
    }
    if let Some(action) = action.as_object_mut() {
        action.remove("routes");
    }
}

/// The name under which the gate adds up all refunds for one order.
fn order_of(tool: &Tool, args: &Value) -> Option<String> {
    let order = tool.order.as_ref().and_then(|path| values::at(args, path)).and_then(scalar)?;
    Some(format!("order {}", plain(&order)))
}

/// Stands for the customers in a result that the agent's program has not reported yet.
fn unreported(event: i64) -> String {
    format!("\0action {event}")
}

/// One value, if all of them agree.
fn agree<T: PartialEq>(mut all: impl Iterator<Item = Option<T>>) -> Option<T> {
    let first = all.next()??;
    all.all(|other| other.as_ref() == Some(&first)).then_some(first)
}

fn too_long(result: &Value) -> bool {
    let (records, texts) = contents(result);
    values::too_much(&texts) || records.iter().any(|r| values::too_much(&values::all_text(r)))
}

fn by_name(tools: Vec<Value>) -> HashMap<String, Value> {
    tools.into_iter().filter_map(|t| Some((t.get("name")?.as_str()?.to_owned(), t))).collect()
}

/// The last four digits and a fingerprint: enough to tell cards apart, not enough to use one.
fn short_card(w: &Work, card: &String) -> String {
    if card == STORE_CREDIT {
        return card.clone();
    }
    let digits: Vec<char> = card.chars().filter(char::is_ascii_digit).collect();
    let end: String = if digits.len() >= 8 { digits[digits.len() - 4..].iter().collect() } else { String::new() };
    format!("card {end} #{}", &w.marker.mark(card)[..8])
}

/// What the log keeps of the values: enough to understand the action, and no customer data.
fn for_the_log(w: &Work, tool: Option<&Tool>, args: &Value, facts: &Facts) -> Value {
    let mut safe = args.clone();
    let hide = |value: &mut Value, odd: &dyn Fn(&str) -> bool| {
        each_value(value, &mut |one| {
            let text = scalar(one).unwrap_or_default();
            if odd(&text) || !w.private.find(w.marker, std::slice::from_ref(&text)).is_empty() {
                *one = json!(HIDDEN);
            }
        });
    };
    match tool {
        // A search for a customer can hold data that the gate has not seen yet.
        Some(tool) if tool.reads_customer_data() => {
            if !values::undescribed(args, &tool.described().collect()).is_empty() {
                return json!(HIDDEN);
            }
            hide(&mut safe, &|_| true);
        }
        Some(tool) if tool.action == Action::Refund => {
            let order = tool.order.as_ref().and_then(|path| values::at(args, path)).and_then(scalar);
            hide(&mut safe, &|text| Some(text) != order.as_deref() && text.chars().filter(char::is_ascii_digit).count() >= 12);
            if let Some(path) = &tool.card {
                values::set(&mut safe, path, facts.card.as_ref().map_or(json!("[not one card]"), |card| json!(card)));
            }
        }
        _ => hide(&mut safe, &values::has_card_number),
    }
    // Some accounts look like a card number. Staff need to read the ones that they put on file.
    if let (Some(path), Some(true)) = (tool.and_then(|t| t.account.as_ref()), facts.on_supplier_file)
        && let Some(account) = values::at(args, path)
    {
        values::set(&mut safe, path, account.clone());
    }
    if safe.to_string().len() > LONGEST_LOGGED {
        each_value(&mut safe, &mut |one| {
            if let Some(text) = one.as_str().filter(|t| t.chars().count() > 500) {
                *one = json!(format!("{} [and {} more characters]", text.chars().take(500).collect::<String>(), text.chars().count() - 500));
            }
        });
    }
    if safe.to_string().len() > LONGEST_LOGGED {
        return json!("[too large to keep in the log]");
    }
    // Data can also be split over two values, or be the name of one.
    let mut texts = values::leaves(&safe);
    let there = values::has_card_number(&texts.join(" "));
    texts.reverse();
    let split_card =
        tool.is_none_or(|t| t.action == Action::SendOut || !t.content.is_empty()) && (there || values::has_card_number(&texts.join(" ")));
    if !split_card && w.private.find(w.marker, &values::as_texts(&safe)).is_empty() { safe } else { json!(HIDDEN) }
}

/// Does this look like the name of a tool, and not like a message?
fn simple(name: &str) -> bool {
    name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) && name.bytes().filter(u8::is_ascii_digit).count() < 5
}

fn each_value(value: &mut Value, change: &mut impl FnMut(&mut Value)) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| each_value(v, change)),
        Value::Object(map) => map.values_mut().for_each(|v| each_value(v, change)),
        Value::Null => {}
        one => change(one),
    }
}

/// The records and the plain texts in a tool result.
fn contents(result: &Value) -> (Vec<Value>, Vec<String>) {
    let (mut records, mut texts) = (vec![], vec![]);
    records.extend(result.get("structuredContent").filter(|v| !v.is_null()).cloned());
    for part in result.get("content").and_then(Value::as_array).into_iter().flatten() {
        let text = part.get("text").or_else(|| part.pointer("/resource/text")).and_then(Value::as_str);
        match text.map(|t| (t, serde_json::from_str::<Value>(t))) {
            Some((_, Ok(v))) if v.is_object() || v.is_array() => records.push(v),
            Some((t, _)) => texts.push(t.to_owned()),
            // A link or a picture: keep whatever words it has.
            None => texts.extend(values::leaves(part).into_iter().filter(|t| t.len() < 10_000)),
        }
    }
    (records, texts)
}

/// Who wrote each part of a record: the address in the field that `written_by` names, for everything next to it and
/// below it.
fn writers_in(value: &Value, field: &str, above: &Option<String>, out: &mut BTreeSet<Option<String>>) {
    match value {
        Value::Array(items) => items.iter().for_each(|v| writers_in(v, field, above, out)),
        Value::Object(map) => {
            let own = values::at(value, field).map(|who| {
                let who = who.as_str().and_then(address::writer)?;
                (!address::is_a_program(&who)).then(|| who.whole().to_owned())
            });
            let writer = own.as_ref().unwrap_or(above);
            map.iter().filter(|(key, v)| writer.is_some() || !is_about_the_list(key, v)).for_each(|(key, v)| {
                writers_in(v, field, writer, out);
                // Some tools put a name, an address or a number where the name of a field should be.
                if key.contains(['@', ' ']) || key.chars().filter(|c| c.is_numeric()).count() >= 5 {
                    out.insert(writer.clone());
                }
            });
        }
        _ if says_something(value) => drop(out.insert(above.clone())),
        _ => {}
    }
}

/// Does this hold anything? A yes or no, or a count such as "12 messages", is nobody's data.
fn says_something(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(_) => false,
        Value::Number(number) => number.as_u64().is_none_or(|count| count >= 1_000),
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(items) => items.iter().any(says_something),
        Value::Object(map) => map.values().any(says_something),
    }
}

/// Stands for the writer of a text of which nobody said whether it can be about customers. No fingerprint looks like this.
const NOT_SAID: &str = "?";

/// Staff did not say whether the text of this tool can be about customers.
fn nobody_said(tool: &Tool) -> bool {
    tool.action == Action::Read && tool.private.is_empty() && tool.may_hold_customer_data.is_none()
}

/// A tool with private fields also gave a record without any, such as an order without a customer. Then nobody knows whom
/// its words are about. If it names a customer, this one counts.
fn about_nobody(tool: &Tool, value: &Value, customers: &mut BTreeSet<String>) -> bool {
    // An order of a guest can have the fields of a customer, with nothing in them.
    let private_here = |map: &Map<String, Value>| map.iter().any(|(key, v)| tool.private.contains(key) && says_something(v));
    fn has_private(value: &Value, private_here: &impl Fn(&Map<String, Value>) -> bool) -> bool {
        match value {
            Value::Array(items) => items.iter().any(|v| has_private(v, private_here)),
            Value::Object(map) => private_here(map) || map.values().any(|v| has_private(v, private_here)),
            _ => false,
        }
    }
    match value {
        Value::Array(items) => items.iter().filter(|v| about_nobody(tool, v, customers)).count() > 0,
        Value::Object(map) if private_here(map) => false,
        Value::Object(map) => {
            let within = map.values().any(|v| has_private(v, &private_here));
            let named = tool.customer.as_ref().and_then(|key| map.get(key)).and_then(scalar).filter(|name| !plain(name).is_empty());
            // An order often holds its customer as a part: `{ "items": ["Pens"], "buyer": { "email": … } }`.
            let has_a_customer = |v: &Value| matches!(v, Value::Object(part) if private_here(part));
            match named {
                Some(name) => {
                    customers.extend((!within).then_some(name));
                    false
                }
                None if map.values().any(has_a_customer) => false,
                None if within => {
                    map.values().filter(|v| matches!(v, Value::Array(_) | Value::Object(_))).filter(|v| about_nobody(tool, v, customers)).count() > 0
                }
                None => says_something(value),
            }
        }
        _ => says_something(value),
    }
}

/// Next to a list of mails, some servers say where the next page begins and how many there are. Nobody wrote that.
fn is_about_the_list(key: &str, value: &Value) -> bool {
    // `nextPageToken`, `next_page_token` and `next-page-token` are the same three words.
    let mut words = String::new();
    for c in key.chars() {
        words.extend(c.is_uppercase().then_some(' '));
        words.extend(c.to_lowercase().map(|c| if c.is_alphanumeric() { c } else { ' ' }));
    }
    let short = scalar(value).is_some_and(|text| text.len() < 200 && !text.contains(|c: char| c.is_whitespace() || c == '@'));
    short && words.split(' ').any(|word| ["token", "cursor", "count", "total", "estimate", "etag"].contains(&word))
}

/// Is there a record in it, and not only a word such as `{"found": 0}`? A record has at least two values.
fn has_a_record(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(has_a_record),
        Value::Object(map) => map.values().filter(|v| scalar(v).is_some()).count() >= 2 || map.values().any(has_a_record),
        _ => false,
    }
}

/// The names of all fields with something in them, except in what the settings call private or written by outsiders.
fn open_fields<'a>(value: &'a Value, tool: &Tool, out: &mut BTreeSet<&'a str>) {
    match value {
        Value::Array(items) => items.iter().for_each(|v| open_fields(v, tool, out)),
        Value::Object(map) => {
            for (key, v) in map.iter().filter(|(key, _)| !tool.private.contains(*key) && !tool.outside_fields.contains(*key)) {
                if !v.is_boolean() && !values::leaves(v).iter().all(|text| text.trim().is_empty()) {
                    out.insert(key);
                }
                open_fields(v, tool, out);
            }
        }
        _ => {}
    }
}

fn has_field(value: &Value, field: &str) -> bool {
    match value {
        Value::Array(items) => items.iter().any(|v| has_field(v, field)),
        Value::Object(map) => map.contains_key(field) || map.values().any(|v| has_field(v, field)),
        _ => false,
    }
}

/// Calls `each` with every single value, and whether an outsider could have written it. Everything
/// inside an outside field counts, however deep.
fn fields(value: &Value, outside: bool, outside_fields: &BTreeSet<String>, each: &mut impl FnMut(bool, &str)) {
    match value {
        Value::Array(items) => items.iter().for_each(|v| fields(v, outside, outside_fields, each)),
        Value::Object(map) => map.iter().for_each(|(key, v)| fields(v, outside || outside_fields.contains(key), outside_fields, each)),
        other => {
            if let Some(text) = scalar(other) {
                each(outside, &text);
            }
        }
    }
}

/// The records that have this field. They all lie equally deep: what lies deeper is a part of one, and
/// an outsider may have filled it in.
fn records_with<'a>(source: &'a Value, key: &str, outside: Option<&BTreeSet<String>>) -> Vec<&'a Map<String, Value>> {
    fn flat<'a>(value: &'a Value, out: &mut Vec<&'a Map<String, Value>>) {
        match value {
            Value::Array(items) => items.iter().for_each(|v| flat(v, out)),
            Value::Object(map) => out.push(map),
            _ => {}
        }
    }
    let mut level = vec![];
    flat(source, &mut level);
    while !level.is_empty() {
        let found: Vec<_> = level.iter().copied().filter(|map| map.get(key).and_then(scalar).is_some()).collect();
        if !found.is_empty() {
            return found;
        }
        let mut deeper = vec![];
        for (_, value) in level.into_iter().flatten().filter(|(name, _)| !outside.is_some_and(|all| all.contains(*name))) {
            flat(value, &mut deeper);
        }
        level = deeper;
    }
    vec![]
}

/// A spreadsheet has only text, so `true` can be a word.
fn yes_or_no(value: &Value) -> Option<bool> {
    match scalar(value)?.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" => Some(true),
        "false" | "no" => Some(false),
        _ => None,
    }
}

/// The same value with the names in every record in order, so that two ways to write it are one.
fn in_order(value: &Value) -> Value {
    match value {
        Value::Array(items) => items.iter().map(in_order).collect(),
        Value::Object(map) => map.iter().collect::<BTreeMap<_, _>>().into_iter().map(|(key, v)| (key.clone(), in_order(v))).collect(),
        other => other.clone(),
    }
}

/// Addresses and phone-like numbers in plain text.
fn personal(text: &str) -> BTreeSet<String> {
    let long_number = |p: &String| p.chars().filter(char::is_ascii_digit).count() >= 7;
    let words = text.split(|c: char| c.is_whitespace() || ",;<>()".contains(c)).filter(|w| w.contains('@')).map(str::to_owned);
    values::candidates(text).into_iter().filter(|p| long_number(p) && p.chars().count() <= 20).chain(words).collect()
}

fn read_table(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
        return serde_json::from_str(&text).map_err(|e| e.to_string());
    }
    let mut table = csv::ReaderBuilder::new().trim(csv::Trim::All).from_reader(text.trim_start_matches('\u{feff}').as_bytes());
    let rows = table.deserialize::<BTreeMap<String, String>>();
    let rows: Result<Vec<_>, _> = rows.collect();
    Ok(json!(rows.map_err(|e| e.to_string())?))
}

/// These tools do not mention `origin`. The gate knows it already, and an honest agent that fills it
/// in wrongly would be blocked. An agent that claims one anyway is still held to it.
fn built_in_definition(name: &str) -> Option<Value> {
    let (description, properties, required) = match name {
        "kept.remember" => ("Save a note that every agent can read.", json!({ "note": { "type": "string" } }), json!(["note"])),
        "kept.recall" => ("Read the shared notes. Each one says who could have written it.", json!({}), json!([])),
        "kept.hand_over" => (
            "Hand work to another agent.",
            json!({ "to": { "type": "string", "description": "The agent's name" }, "message": { "type": "string" } }),
            json!(["to", "message"]),
        ),
        "kept.inbox" => ("Read the work that other agents handed to you.", json!({}), json!([])),
        _ => return None,
    };
    Some(json!({ "name": name, "description": description,
        "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false } }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_answer_says_that_a_supplier_is_new() {
        let file = |name: &str| Suppliers {
            from: Source { file: None, tool: None, argument: None },
            account: "account".into(),
            added_by: "added_by".into(),
            staff: BTreeSet::new(),
            name: Some(name.into()),
            by_name: None,
        };
        let ask = |result: Value| replaced(&looked(&result, None), "Blue Kite", "name", &file("name")).map(|all| all.len());
        let gives = |found: Value| json!({ "structuredContent": found });
        for (result, wanted) in [
            (gives(json!({ "suppliers": [{ "name": "blue kite", "account": "1", "added_by": "Asha" }] })), Some(1)),
            (gives(json!([{ "name": "Red Barn", "account": "1" }])), Some(0)),
            (gives(json!({ "suppliers": [] })), Some(0)),
            (gives(json!({ "supplier": null })), Some(0)),
            (gives(json!({ "error": "busy", "suppliers": [] })), None),
            (gives(json!({ "success": true, "count": 0, "data": { "suppliers": [] }, "next": null })), Some(0)),
            (gives(json!({ "has_more": false, "suppliers": [] })), Some(0)),
            (gives(json!({ "success": false, "suppliers": [] })), None),
            (gives(json!({ "has_more": true, "suppliers": [] })), None),
            (gives(json!({ "errors": ["time-out"], "suppliers": [] })), None),
            (gives(json!({ "status": "busy", "suppliers": [] })), None),
            (gives(json!([{ "title": "Blue Kite", "account": "1", "contacts": [] }])), None),
            (gives(json!({ "status": "busy" })), None),
            (gives(json!([{ "title": "Blue Kite", "account": "1" }])), None),
            (gives(json!([{ "name": "Blue Kite" }])), None),
            (json!({ "isError": true, "structuredContent": [] }), None),
            (json!({ "content": [{ "type": "text", "text": "No such supplier." }] }), None),
            (json!({}), None),
        ] {
            assert_eq!(ask(result.clone()), wanted, "{result}");
        }
    }

    #[test]
    fn a_record_without_a_customer_is_about_nobody() {
        let settings = crate::config::Config::parse(crate::company::SETTINGS, std::path::Path::new(".")).unwrap();
        let tool = &settings.tools["orders.find"];
        let theirs = json!({ "customer": "C-1", "name": "Meera Pillai", "note": "Ring the bell" });
        let guest = json!({ "order": "ORD-1", "note": "For Arjun, call him" });
        for (record, nobody, named) in [
            (theirs.clone(), false, ""),
            (json!([]), false, ""),
            (json!({ "orders": [], "count": 0 }), false, ""),
            (json!({ "orders": [theirs], "message": "1 order found", "next": "b2" }), false, ""),
            (guest.clone(), true, ""),
            (json!([theirs, guest]), true, ""),
            (json!({ "orders": [theirs], "from_guests": [guest] }), true, ""),
            (json!("Nothing is here. Ask Arjun."), true, ""),
            // The fields of a customer are there, and empty.
            (json!({ "order": "ORD-1", "customer": "", "name": "", "email": null, "note": "For Arjun" }), true, ""),
            (json!({ "order": "ORD-1", "note": "For Arjun", "buyer": { "name": " ", "email": "" } }), true, ""),
            // It names a customer, and holds nothing private.
            (json!({ "customer": "C-2", "note": "Ring the bell" }), false, "C-2"),
            (json!([theirs, { "customer": "C-2", "note": "Ring" }]), false, "C-2"),
            // The customer is a part of the order.
            (json!({ "customer": "C-1", "items": ["Pens"], "buyer": { "name": "Meera Pillai" } }), false, ""),
            (json!({ "order": "ORD-1", "items": [{ "title": "Pens" }], "buyer": { "name": "Meera Pillai" } }), false, ""),
        ] {
            let mut customers = BTreeSet::new();
            assert_eq!(about_nobody(tool, &record, &mut customers), nobody, "{record}");
            assert_eq!(customers.into_iter().collect::<String>(), named, "{record}");
        }
    }

    #[test]
    fn a_mail_has_a_writer_and_the_rest_of_the_answer_has_none() {
        let of = |result: Value| {
            let mut out = BTreeSet::new();
            writers_in(&result, "from", &None, &mut out);
            out.into_iter().map(|who| who.unwrap_or_else(|| "nobody".into())).collect::<Vec<_>>().join(" ")
        };
        let mail = json!({ "from": "Bob <bob@shop.example>", "body": "Hi", "files": [{ "name": "a.pdf" }] });
        for (result, writers) in [
            (json!([mail]), "bob@shop.example"),
            (json!({ "emails": [mail], "nextPageToken": "a1b2c3d4", "resultSizeEstimate": 24_000, "total_count": 2_000 }), "bob@shop.example"),
            (json!({ "emails": [mail], "more": true, "unread": 12 }), "bob@shop.example"),
            (json!({ "emails": [mail], "unread": 98_100 }), "nobody bob@shop.example"),
            (json!({ "emails": [mail], "note": "98100 55667" }), "nobody bob@shop.example"),
            (json!({ "emails": [mail], "token": "call 98100 55667" }), "nobody bob@shop.example"),
            (json!({ "emails": [mail], "next_cursor": "a1b2", "Total-Count": 1_200, "etag": "x" }), "bob@shop.example"),
            (json!({ "emails": [mail], "cursor": "carl@y.example" }), "nobody bob@shop.example"),
            (json!({ "emails": [mail], "account": "9810055667" }), "nobody bob@shop.example"),
            (json!({ "emails": [mail], "country": "India" }), "nobody bob@shop.example"),
            (json!({ "emails": [mail], "carl@y.example": 1 }), "nobody bob@shop.example"),
            (json!({ "emails": [mail], "9810055667": true }), "nobody bob@shop.example"),
            (json!({ "emails": [mail], "Carl Weber": 2 }), "nobody bob@shop.example"),
            (json!([mail, { "from": "no-reply@shop.example", "body": "Hi" }]), "nobody bob@shop.example"),
            (json!([mail, { "body": "Hi" }, { "from": "", "body": "" }]), "nobody bob@shop.example"),
            (json!([mail, { "from": "carl@y.example", "body": "Hi" }]), "bob@shop.example carl@y.example"),
            (json!({ "emails": [] }), ""),
        ] {
            assert_eq!(of(result.clone()), writers, "{result}");
        }
    }

    #[test]
    fn an_error_that_repeats_the_question_is_not_a_record() {
        let ask = |answer: Value| rows_in(&looked(&answer, None), "9182 0044", "account").map(|rows| rows.len());
        let record = json!({ "account": "91820044", "error": "not found" });
        assert_eq!(ask(json!({ "structuredContent": record })), Ok(1));
        assert!(ask(json!({ "structuredContent": record, "isError": true })).is_err());
        assert_eq!(ask(json!({ "structuredContent": { "error": "not found" }, "isError": true })), Ok(0));
    }

    #[test]
    fn a_name_is_found_however_it_is_written() {
        let has = |text: &str, name: &str| names_of(text).contains(name);
        for text in ["prices.pdf", "a/b/prices.pdf#page=2", "C:prices.pdf", "prices.pdf:notes", "x/prices%2Epdf?v=2"] {
            assert!(has(text, "PRICESPDF"), "{text}");
        }
        assert!(has("README::$DATA", "README"));
        assert!(!has("invoice:991", "INVOICE") && !has("invoice:991", "991"), "the kind of a thing is not its name");
        // One text cannot fill the memory with names, and the slashes in a long message are not folders.
        assert!(names_of(&"ab#".repeat(50_000)).len() < 8);
        assert!(folders_of(&"word/".repeat(1000)).is_empty());
        assert_eq!(folders_of(&format!("{}reports/new.txt", "./".repeat(5000))), ["/REPORTS"]);
    }

    #[test]
    fn suppliers_are_read_from_a_spreadsheet_file() {
        let dir = std::env::temp_dir().join(format!("kept-{}", store::random_name(6).unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("s.csv");
        std::fs::write(&file, "\u{feff}name,account,added_by\n\"Northlane, Ltd\", 50100311742071 ,Asha\n").unwrap();
        let table = read_table(&file).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(table[0]["account"], "50100311742071");
        assert_eq!(table[0]["name"], "Northlane, Ltd");
    }
}
