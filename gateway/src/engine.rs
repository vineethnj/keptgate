//! The gate itself. Every action by every agent goes through [`Engine::call`].
//!
//! The order never changes: find the facts, decide, write the decision to disk, and only then run
//! the action. The first three happen in one step, so two payments at the same moment cannot both
//! pass under the same limit.

use crate::address::{Address, contact, hidden_copies};
use crate::config::{Config, Source, Tool};
use crate::mcp;
use crate::store::{self, Approval, Routes, Sighting, Store, Task, Work};
use crate::upstream::{Local, Problem, Upstream};
use crate::values::{self, Owner, plain, scalar};
use keptgate_core::{Action, Approval as Yes, Decision, Destination, Facts, Label, Rules, Settings, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub const MINUTE: i64 = 60_000;
pub const DAY: i64 = 24 * 60 * MINUTE;
/// A hijacked agent must not be able to bury staff in questions.
const MOST_WAITING: i64 = 20;
/// More than this is too much for one person to check.
const MOST_TARGETS: usize = 100;
const NOTES_SHOWN: i64 = 50;
const LONGEST_NOTE: usize = 20_000;
const LONGEST_LOGGED: usize = 16_000;
const HIDDEN: &str = "[customer data, not kept in the log]";
const STORE_CREDIT: &str = "STORE CREDIT";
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

/// What the gate looked up for itself.
#[derive(Default)]
struct Found {
    tool_unchanged: bool,
    /// The account exactly as the supplier file has it, and who added it.
    supplier: Option<(Value, Option<String>)>,
    /// More arguments that the supplier file fills in, such as a bank code.
    from_file: Vec<(String, Value)>,
    order: Option<Order>,
}

struct Order {
    cards: BTreeSet<String>,
    closed: Option<bool>,
    /// What the customer paid, if staff said where to find it.
    total: Option<i64>,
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
        let Ruled { event, decision, args, waiting, refused_by } = match ruled {
            Ok(ruled) => ruled,
            Err(_) => return stopped(0, Decision::failed("The gate could not write its log.")),
        };
        if let Some(by) = refused_by {
            let result = mcp::text(&format!("{by} said no to this. Do not try again."), true);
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
                let read =
                    Task { label: Some(tool.label), read_private: private, customers: private.then(|| unreported(event)).into_iter().collect() };
                let marked = self.store().work(|w| self.taint(w, agent, &read, self.now()));
                return if marked.is_ok() { done(json!({}), Some(args)) } else { done(self.withhold(), None) };
            }
            Some(upstream) => upstream.call(short, &args).await,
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
            // If the file lists the account twice, both rows must say who added it.
            let added_by = if names.iter().all(Option::is_some) { names.into_iter().next().flatten() } else { None };
            found.supplier = rows.first().and_then(|r| r.get(&s.account)).map(|account| (account.clone(), added_by));
            for (path, column) in tool.from_file.iter().filter(|_| !rows.is_empty()) {
                let value = agree(rows.iter().map(|r| r.get(column).filter(|v| scalar(v).is_some_and(|text| !text.trim().is_empty()))));
                let value = value.ok_or_else(|| format!("The supplier file does not say which {column} belongs to this account."))?;
                found.from_file.push((path.clone(), value.clone()));
            }
        }
        if let (Action::Refund, Some(order), Some(o)) = (tool.action, argument(&tool.order), &self.config.orders) {
            let rows = self.rows(&o.from, &order, &o.order).await.map_err(|e| format!("The processor's record could not be read: {e}."))?;
            found.order = (!rows.is_empty()).then(|| Order {
                cards: rows
                    .iter()
                    .filter_map(|r| r.get(&o.cards))
                    .flat_map(values::leaves)
                    .flat_map(|cell| cell.split([',', ';', '|']).map(plain).collect::<Vec<_>>())
                    .filter(|card| !card.is_empty())
                    .collect(),
                closed: agree(rows.iter().map(|r| yes_or_no(r.get(&o.card_closed)?))),
                total: agree(rows.iter().map(|r| values::amount(r.get(o.total.as_ref()?)?, self.config.company.decimals, o.total_in_smallest_unit))),
            });
        }
        Ok(found)
    }

    /// Records whose `key` field holds this value.
    async fn rows(&self, from: &Source, value: &str, key: &str) -> Result<Vec<Map<String, Value>>, String> {
        let (sources, outside) = match (&from.file, &from.tool, &from.argument) {
            (Some(file), ..) => (vec![read_table(&self.config.path(file))?], None),
            (_, Some(name), Some(argument)) => {
                let (server, tool) = Config::split(name).ok_or("the lookup has no server")?;
                let upstream = self.upstreams.get(server).ok_or("the lookup server is not connected")?;
                if !self.unchanged(name).await? {
                    return Err(format!("staff have not approved \"{name}\", or it has changed since"));
                }
                // The words of an error can come from anywhere, so they stay out of the log.
                let answer =
                    upstream.call(tool, &json!({ argument: value })).await.map_err(|e| format!("\"{name}\" gave no answer ({})", e.kind()))?;
                let mut records = contents(&answer).0;
                if answer.get("structuredContent").is_some_and(|v| !v.is_null()) {
                    records.truncate(1); // the texts only repeat it
                }
                (records, self.config.tools.get(name).map(|tool| &tool.outside_fields))
            }
            _ => return Err("the lookup is not set up".into()),
        };
        let wanted = plain(value);
        let is_it = |row: &&Map<String, Value>| !wanted.is_empty() && row.get(key).and_then(scalar).is_some_and(|v| plain(&v) == wanted);
        Ok(sources.iter().flat_map(|source| records_with(source, key, outside)).filter(is_it).cloned().collect())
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
            let (mut waiting, mut refused_by, mut used) = (None, None, None);

            if decision.verdict == Verdict::Ask {
                let earlier = w.approval_for(&print)?;
                // Rounded up, so that 60 minutes and one second is already too old.
                let minutes = |a: &Approval| (now - a.answered_at.unwrap_or(a.at) + MINUTE - 1).div_euclid(MINUTE);
                match earlier {
                    Some(a) if a.status == "waiting" && now - a.at < DAY => waiting = Some(a.id),
                    Some(a) if a.status == "no" && minutes(&a) < self.settings.approval_valid_minutes => refused_by = a.answered_by,
                    Some(a) if a.status == "yes" => {
                        facts.approval = Some(Yes {
                            by: a.answered_by.clone().unwrap_or_default(),
                            on_approval_screen: true,
                            values_match: a.print == print,
                            already_used: false,
                            minutes_old: minutes(&a),
                        });
                        let with_yes = decide(&facts);
                        if with_yes.verdict == Verdict::Allow {
                            if !w.move_approval(&a.id, "yes", "used", None, now)? {
                                return Err("the yes was used at the same moment".into());
                            }
                            (decision, used) = (with_yes, Some(a.id));
                        } else {
                            facts.approval = None;
                        }
                    }
                    _ => {}
                }
                if waiting.is_none() && refused_by.is_none() && used.is_none() {
                    if w.waiting_for(agent)? >= MOST_WAITING {
                        decision = Decision::failed("This agent already has too many requests waiting for a person.");
                    } else if tool.is_some_and(|t| targets(t, &run_args).len() > MOST_TARGETS) {
                        decision = Decision::failed("This names more than 100 things at once, which is too many for a person to check.");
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
            let verdict = json!(decision.verdict);
            let event = w.log(now, "action", agent, name, verdict.as_str().unwrap_or("block"), &body)?;

            if decision.verdict == Verdict::Ask && waiting.is_none() && refused_by.is_none() {
                let id = store::random_name(6)?;
                let request = json!({
                    "args": run_args, "facts": facts, "findings": decision.findings, "routes": routes, "roles": roles(tool), "target": target,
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
                if let (Some(Action::Pay | Action::Refund), Some(target)) = (facts.action, target) {
                    // An amount nobody could read counts as the whole limit.
                    let amount = facts.amount.filter(|a| *a > 0).or(facts.limit).unwrap_or(i64::MAX);
                    w.send(&target, now, amount, event)?;
                    if let Some(order) = tool.filter(|t| t.action == Action::Refund).and_then(|t| order_of(t, &run_args)) {
                        w.send(&order, now, amount, event)?;
                    }
                }
            }
            Ok(Ruled { event, decision, args: run_args, waiting, refused_by })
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
        let mut facts = Facts {
            agent: agent.into(),
            tool: name.into(),
            action: tool.filter(|_| self.is_approved(name)).map(|t| t.action),
            agent_known: self.config.agents.contains_key(agent),
            tool_unchanged: found.tool_unchanged,
            agent_may_use_tool: self.config.agents.get(agent).is_some_and(|tools| tools.contains(name)),
            held_label: task.label.unwrap_or_default(),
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
                let to = if tool.action == Action::Pay {
                    let named = argument(args, &tool.account).is_some_and(|a| !plain(&a).is_empty());
                    facts.on_supplier_file = named.then_some(found.supplier.is_some());
                    facts.added_by = found.supplier.as_ref().and_then(|(_, by)| by.clone());
                    if let (Some((account, _)), Some(path)) = (&found.supplier, &tool.account) {
                        // Pay the account exactly as staff wrote it, not as the agent spelled it.
                        values::set(args, path, account.clone());
                        found.from_file.iter().for_each(|(path, value)| values::put(args, path, value.clone()));
                    }
                    argument(args, &tool.account).map(|a| plain(&a))
                } else {
                    self.refund_facts(w, tool, args, found, &mut facts)?
                };
                let to = to.filter(|t| !t.is_empty());
                facts.sent_last_24h = match &to {
                    Some(to) => w.sent_since(to, now - DAY)?,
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
            Action::SendOut => self.send_facts(w, tool, args, &task, &mut facts)?,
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
    fn refund_facts(&self, w: &Work, tool: &Tool, args: &Value, found: &Found, facts: &mut Facts) -> Result<Option<String>, String> {
        let given = tool.card.as_ref().and_then(|p| values::at(args, p)).and_then(scalar);
        let credit = given.as_ref().is_some_and(|g| tool.store_credit.iter().any(|s| plain(s) == plain(g)));
        facts.store_credit = Some(credit);
        facts.cards_that_paid = found.order.as_ref().map(|o| o.cards.clone());
        facts.card_closed = found.order.as_ref().and_then(|o| o.closed);
        facts.card = if tool.always_original_card {
            found.order.as_ref().and_then(|o| o.cards.first().cloned())
        } else {
            given.map(|g| if credit { STORE_CREDIT.into() } else { plain(&g) })
        };
        if self.config.orders.as_ref().is_some_and(|o| o.total.is_some()) {
            let paid = found.order.as_ref().and_then(|o| o.total);
            let back = order_of(tool, args).map(|order| w.sent_since(&order, i64::MIN)).transpose()?.flatten();
            // If any of the three cannot be read, a person decides.
            facts.above_order_total = Some(match (paid, back, facts.amount) {
                (Some(paid), Some(back), Some(amount)) => back.checked_add(amount).is_none_or(|all| all > paid),
                _ => true,
            });
        }
        Ok(facts.card.clone())
    }

    fn send_facts(&self, w: &mut Work, tool: &Tool, args: &Value, task: &Task, facts: &mut Facts) -> Result<(), String> {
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
        for place in &places {
            let address = Address::read(place);
            let known = |list: &[String]| address.as_ref().is_some_and(|a| list.iter().any(|entry| a.is(entry)));
            let covered = |fields: &BTreeSet<String>| {
                (!private.is_empty() || !task.read_private) && private.iter().flatten().all(|owner| fields.contains(&owner.field))
            };
            let kind = if known(&self.config.company.destinations) {
                Destination::Company
            } else if self.config.processors.iter().any(|p| known(&p.destinations) && covered(&p.fields)) {
                Destination::Processor
            } else {
                let here = contact(place).map(|c| w.customers_with_contact(&c)).transpose()?.unwrap_or_default();
                if here.is_empty() {
                    Destination::Other
                } else {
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
        if all == Destination::Customer {
            let customers = customers.unwrap_or_default();
            // Everything private in the message must belong to one person: the one it is going to.
            let theirs = customers.iter().find(|c| private.iter().all(|owners| owners.iter().any(|o| o.customer.as_ref() == Some(c))));
            facts.only_this_customers_data = Some(theirs.is_some());
            facts.task_read_other_customers = Some(theirs.or(customers.first()).is_none_or(|c| task.customers.iter().any(|t| t != c)));
        }
        facts.destination = Some(all);
        Ok(())
    }

    /// Identifies an action completely: who, which tool as approved, and every value.
    fn print(&self, agent: &str, name: &str, args: &Value) -> String {
        let approved = self.approved.get(name).map(|a| &a.definition);
        blake3::hash(in_order(&json!([agent, name, args, approved])).to_string().as_bytes()).to_hex().to_string()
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
            let mut read = Task { label: (!own_words).then_some(tool.label), ..Task::default() };
            let mut seen: BTreeMap<String, (Label, bool)> = BTreeMap::new();
            let mut note = |text: &str, label: Label| {
                for (piece, whole) in values::pieces(text) {
                    let known = seen.entry(piece).or_insert((label, false));
                    *known = (label.min(known.0), known.1 || whole);
                }
            };
            // Plain text has no fields, so nobody can tell which part an outsider wrote.
            let of_text = if tool.outside_fields.is_empty() { tool.label } else { tool.label.min(Label::Outside) };
            for text in &texts {
                note(text, of_text);
                read.label = Some(of_text);
            }
            for record in &records {
                fields(record, false, &tool.outside_fields, &mut |outside, value| {
                    let label = if outside { tool.label.min(Label::Outside) } else { tool.label };
                    if outside && !value.trim().is_empty() {
                        read.label = Some(label);
                    }
                    note(value, label);
                });
            }
            for (piece, (label, whole)) in seen {
                // A tool that repeats a question has not answered it, so its label does not count.
                let repeated = sent.holds(&piece);
                let label = if repeated { label.min(lowest(w, &piece)?) } else { label };
                let how = if repeated { "repeated" } else if whole { "returned" } else { "part" };
                w.saw(&piece, &Sighting { event, at: now, agent: agent.into(), tool: name.into(), how: how.into(), label })?;
            }
            if !tool.private.is_empty() && !own_words {
                read.read_private = true;
                for record in &records {
                    self.record_private(w, tool, record, None, false, &mut read)?;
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
            if tool.may_hold_customer_data && !own_words {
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
            w.log(now, "result", agent, name, "", &body).map(drop)
        })
    }

    fn record_private(&self, w: &mut Work, tool: &Tool, value: &Value, customer: Option<&str>, outside: bool, read: &mut Task) -> Result<(), String> {
        match value {
            Value::Array(items) => items.iter().try_for_each(|v| self.record_private(w, tool, v, customer, outside, read)),
            Value::Object(map) => {
                // What an outsider wrote cannot say whose record this is, or where that person can be reached.
                // An empty name is nobody's: many records can have one.
                let own = tool.customer.as_ref().filter(|_| !outside).and_then(|key| map.get(key)).and_then(scalar);
                let own = own.filter(|name| !plain(name).is_empty());
                let customer = own.as_deref().or(customer);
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
                            w.saw_contact(&address, customer)?;
                        }
                    }
                    self.record_private(w, tool, inner, customer, outside, read)?;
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
                    w.write_note(now, agent, None, &state(w, &note)?, &note)?;
                    Ok(mcp::text("Saved.", false))
                }
                "kept.hand_over" => {
                    let (to, message) = (text("to"), text("message"));
                    if !self.config.agents.contains_key(&to) {
                        return Ok(mcp::text("There is no agent with that name.", true));
                    }
                    w.write_note(now, agent, Some(&to), &state(w, &message)?, &message)?;
                    Ok(mcp::text(&format!("Handed over to {to}."), false))
                }
                "kept.recall" => {
                    let notes = w.notes(None, NOTES_SHOWN)?;
                    show(w, notes)
                }
                "kept.inbox" => {
                    let notes = w.notes(Some(agent), NOTES_SHOWN)?;
                    show(w, notes)
                }
                _ => Err("no such tool".into()),
            }
        })
    }

    // ---------- What staff do ----------

    /// A member of staff answers a request. `print` is what their screen showed them.
    pub fn answer(&self, id: &str, print: &str, staff: &str, yes: bool) -> Result<(), String> {
        let now = self.now();
        self.store().work(|w| {
            let request = w.approval(id)?.ok_or("There is no such request.")?;
            if request.print != print {
                return Err("The request is not the one you were shown.".into());
            }
            if now - request.at >= DAY || !w.move_approval(id, "waiting", if yes { "yes" } else { "no" }, Some(staff), now)? {
                return Err("This request is no longer waiting.".into());
            }
            let body = json!({ "approval": id, "by": staff, "answer": if yes { "yes" } else { "no" }, "action": request.event });
            w.log(now, "answer", &request.agent, &request.tool, "", &body)?;
            Ok(())
        })?;
        self.answered.notify_waiters();
        Ok(())
    }

    /// The requests that wait for a person, ready for the screen.
    pub fn waiting(&self) -> Result<Vec<Approval>, String> {
        let now = self.now();
        self.store().work(|w| {
            let mut all = w.waiting()?;
            all.retain(|a| now - a.at < DAY);
            for request in all.iter_mut().map(|a| &mut a.request) {
                // More money may have gone to the same place since the agent asked.
                if let Some(target) = request["target"].as_str() {
                    request["facts"]["sent_last_24h"] = json!(w.sent_since(target, now - DAY)?);
                }
                if let Some(request) = request.as_object_mut() {
                    request.remove("target");
                }
                for_a_screen(request);
            }
            Ok(all)
        })
    }

    /// The program that runs the agents says that these agents begin a new piece of work.
    pub fn new_task(&self, agents: &[String]) -> Result<(), String> {
        if let Some(unknown) = agents.iter().find(|a| !self.config.agents.contains_key(*a)) {
            return Err(format!("there is no agent called \"{unknown}\""));
        }
        if agents.is_empty() {
            return Err("say which agents begin a new task".into());
        }
        let now = self.now();
        self.store().work(|w| {
            for agent in agents {
                w.end_task(agent)?;
                w.log(now, "new_task", agent, "", "", &json!({}))?;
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
        let suppliers = self.config.suppliers.iter().map(|s| &s.from);
        suppliers.chain(self.config.orders.iter().map(|o| &o.from)).filter_map(|from| from.tool.as_ref())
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
    refused_by: Option<String>,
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

/// The route a value took in the last day. If no tool returned it in that time, the route begins with
/// the first tool that ever did, so that an old value does not look made up.
fn route(w: &Work, value: &str, now: i64, most: usize) -> Result<Vec<Sighting>, String> {
    if value.is_empty() {
        return Ok(vec![]);
    }
    let mut route = w.trace(value, now - DAY, most)?;
    if route.is_empty() {
        route = w.trace(value, i64::MIN, most)?;
    }
    if !route.iter().any(|s| s.how == "returned")
        && let Some(first) = w.first_read(value)?
    {
        route.insert(0, first);
    }
    Ok(route)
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
    let mut targets = vec![];
    for (path, routes) in action["routes"].as_object().into_iter().flatten() {
        let found = values::at(&action["args"], path).map(values::leaves).unwrap_or_default();
        targets.extend(found.into_iter().enumerate().map(|(i, value)| json!({ "path": path, "value": value, "route": routes[i] })));
    }
    action["targets"] = json!(targets);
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
