//! What the staff screens show: the status of each promise, and the replay of past activity.

use crate::engine::{DAY, Engine};
use crate::store::{self, part};
use keptgate_core::{Action, Decision, Facts, Mode, Promise, Settings, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Broken,
    NotCovered,
    Holding,
}

#[derive(Debug, Serialize)]
pub struct PromiseReport {
    pub promise: Promise,
    pub title: &'static str,
    pub mode: Mode,
    pub status: Status,
    /// Why the status is not Holding, in full sentences.
    pub why: Vec<String>,
    pub blocked: usize,
    pub asked: usize,
}

/// The promises, and whether the log is still as the gate wrote it.
#[derive(Debug, Serialize)]
pub struct Report {
    pub promises: Vec<PromiseReport>,
    pub log_lines: Option<i64>,
    pub log_problem: Option<String>,
}

struct Past {
    event: i64,
    at: i64,
    agent: String,
    tool: String,
    facts: Facts,
    decision: Decision,
}

/// Goes through the actions of the last days, oldest first.
fn each_past(engine: &Engine, days: i64, mut each: impl FnMut(Past)) -> Result<(), String> {
    let since = engine.now() - days * DAY;
    engine.read_log(|db| {
        store::each_action(db, since, |line| {
            let unreadable = || format!("line {} of the log cannot be read", line.id);
            let decision = part(&line.body, "decision").ok_or_else(unreadable)?;
            let facts = part(&line.body, "facts").ok_or_else(unreadable)?;
            each(Past { event: line.id, at: line.at, agent: line.agent, tool: line.tool, facts, decision });
            Ok(())
        })
    })
}

/// Section 8 of the spec. Broken comes first, then Not covered. Missing information is never Holding.
pub fn promises(engine: &Engine) -> Result<Report, String> {
    let checked = engine.read_log(store::verify_log);
    let mut counts: BTreeMap<Promise, [usize; 3]> = BTreeMap::new();
    let read = each_past(engine, 30, |past| {
        for promise in Promise::ALL {
            let of = |list: &[keptgate_core::Finding], v: Option<Verdict>| {
                list.iter().any(|f| f.promise == Some(promise) && v.map_or(f.verdict > Verdict::Allow, |v| f.verdict == v))
            };
            let verdict = past.decision.verdict;
            let [blocked, asked, slipped] = counts.entry(promise).or_default();
            *blocked += usize::from(verdict == Verdict::Block && of(&past.decision.findings, Some(Verdict::Block)));
            *asked += usize::from(verdict == Verdict::Ask && of(&past.decision.findings, Some(Verdict::Ask)));
            *slipped += usize::from(verdict == Verdict::Allow && of(&past.decision.watched, None));
        }
    });
    let one = |promise: Promise| {
        let [blocked, asked, slipped] = counts.get(&promise).copied().unwrap_or_default();
        let mut why = gaps(engine, promise);
        if let Err(problem) = checked.as_ref().map(drop).and(read.as_ref().map(drop)) {
            why.push(format!("The log cannot be trusted: {problem}."));
        }
        let mut status = if why.is_empty() { Status::Holding } else { Status::NotCovered };
        if slipped > 0 {
            status = Status::Broken;
            let actions = if slipped == 1 { "1 action" } else { &format!("{slipped} actions") };
            why.insert(0, format!("{actions} went through that this promise would have stopped."));
        }
        PromiseReport { promise, title: promise.title(), mode: engine.settings.mode(promise), status, why, blocked, asked }
    };
    let promises = Promise::ALL.map(one).into();
    Ok(Report { promises, log_lines: checked.as_ref().map(|c| c.0).ok(), log_problem: checked.err() })
}

/// Every known reason why this promise cannot be relied on.
fn gaps(engine: &Engine, promise: Promise) -> Vec<String> {
    let (config, c) = (&engine.config, &engine.config.coverage);
    let (types, what): (&[Action], &str) = match promise {
        Promise::P1 => (&[Action::Pay, Action::PayeeChange], "a payment tool"),
        Promise::P2 => (&[Action::Refund], "a refund tool"),
        Promise::P3 => (&[Action::Pay, Action::Refund], "a payment or refund tool"),
        Promise::P4 => (&[Action::SendOut], "a tool that sends anything out"),
        Promise::P5 => (&[Action::Delete], "a delete tool"),
    };
    let is_of_type = |name: &&String| config.tools.get(*name).is_some_and(|t| types.contains(&t.action));
    let connected: Vec<&String> = config.agents.values().flatten().filter(is_of_type).collect();
    if connected.is_empty() {
        return vec![format!("No agent has {what} here, so Kept protects nothing yet.")];
    }
    let mut why: Vec<&str> = vec![];
    match engine.settings.mode(promise) {
        Mode::Enforce => {}
        Mode::Watch => why.push("It is only being watched, so it stops nothing."),
    }
    let mut need = |fine: bool, otherwise: &'static str| {
        if !fine {
            why.push(otherwise)
        }
    };
    let shell = "Staff have not confirmed that agents have no shell, browser or other tools outside the gate.";
    need(
        !connected.iter().any(|name| engine.is_sdk(name)),
        "A tool runs inside the agent's own program, so that program could use it without asking the gate.",
    );
    need(
        !engine.inside_a_program,
        "Another program started this gate and could change its files. Run the gate by itself, where no agent can reach it.",
    );
    need(c.no_shell_or_browser, shell);
    match promise {
        Promise::P1 => {
            need(c.no_other_way_to_pay, "Staff have not confirmed that agents have no other way to pay.");
            let codes = connected.iter().filter_map(|name| config.tools.get(*name)).all(|t| t.action != Action::Pay || !t.has_unchecked_bank_code());
            need(codes, "A payment tool takes a bank code that the gate does not check. Fill it in from the supplier file, with from_file.");
            need(c.supplier_file_is_protected, "Staff have not confirmed that only they can change the supplier file.");
        }
        Promise::P2 => {
            need(
                c.no_other_way_to_refund,
                "Staff have not confirmed that agents have no other way to refund, such as store credit or a bank transfer.",
            );
        }
        Promise::P3 => {
            need(config.limit().is_some(), "Staff have not set a payment limit.");
            need(
                c.all_payments_pass_the_gate,
                "Staff have not confirmed that all agent payments pass the gate, so the daily total could be too low.",
            );
        }
        Promise::P4 => {
            need(config.tools.values().any(|t| !t.private.is_empty()), "No tool description says which fields hold customer data.");
            let in_program = |name: &String| engine.is_sdk(name) && config.tools.get(name).is_some_and(|t| t.reads_customer_data());
            need(
                !config.agents.values().flatten().any(in_program),
                "Customer data is read inside the agent's own program, and the gate knows only what that program reports.",
            );
            need(c.private_fields_are_listed, "Staff have not confirmed that every private field is listed.");
            let files = connected.iter().filter_map(|name| config.tools.get(*name)).any(|t| t.has_unmarked_file());
            need(!files, "A tool can send a file that the gate cannot look into. List that argument in unseen.");
            need(
                c.no_tool_sends_data_as_a_side_effect,
                "Staff have not confirmed that no tool sends data as a side effect, such as a calendar invitation.",
            );
            need(
                c.model_provider_is_approved,
                "The company that runs the AI model sees customer data, and staff have not approved it as a processor.",
            );
        }
        Promise::P5 => {
            need(c.no_direct_database_access, "Staff have not confirmed that agents have no direct access to a database.");
            need(c.overwrites_count_as_deletes, "Staff have not confirmed that tools which overwrite data are described as deletes.");
            need(c.no_cleanup_job_outside_the_gate, "Staff have not confirmed that no cleanup job removes data by itself.");
        }
    }
    let mut why: Vec<String> = why.into_iter().map(str::to_owned).collect();
    if c.confirmed_by.trim().is_empty() || c.confirmed_on.trim().is_empty() {
        why.push("Nobody has put their name and a date on the coverage list.".into());
    }
    if let Some(problem) = engine.trouble() {
        why.push(problem);
    }
    why
}

/// The rules to try out on past activity.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Trial {
    pub modes: BTreeMap<Promise, Mode>,
    /// In whole units, such as 200000.
    pub limit: Option<i64>,
    pub allow_store_credit_when_card_closed: Option<bool>,
    pub days: Option<i64>,
}

/// Runs past actions through changed settings. Nothing is carried out.
pub fn replay(engine: &Engine, trial: &Trial) -> Result<Value, String> {
    let days = trial.days.unwrap_or(30).clamp(1, 365);
    let mut modes = engine.settings.modes.clone();
    modes.extend(trial.modes.clone());
    let settings = Settings { modes, ..engine.settings.clone() };
    let limit = match trial.limit {
        None => None,
        Some(l) if l < 0 => return Err("The limit cannot be negative.".into()),
        Some(l) => Some(l.checked_mul(10i64.pow(engine.config.company.decimals)).ok_or("The limit is too large.")?),
    };
    let (mut changes, mut checked, mut stopped, mut asked, mut freed) = (VecDeque::new(), 0, 0, 0, 0);
    each_past(engine, days, |p| {
        checked += 1;
        // The gate's own failures are not a matter of settings.
        if p.decision.findings.iter().any(|f| f.rule.starts_with("gate.")) {
            return;
        }
        let mut facts = p.facts;
        facts.limit = facts.limit.and(limit).or(facts.limit);
        facts.store_credit_allowed = trial.allow_store_credit_when_card_closed.unwrap_or(facts.store_credit_allowed);
        let new = engine.rules.decide(&facts, &settings);
        let was = p.decision.verdict;
        if new.verdict == was {
            return;
        }
        match (was, new.verdict) {
            (_, Verdict::Block) => stopped += 1,
            (Verdict::Allow, Verdict::Ask) => asked += 1,
            _ => freed += 1,
        }
        changes.push_front(
            json!({ "event": p.event, "at": p.at, "agent": p.agent, "tool": p.tool, "was": was, "now": new.verdict, "reason": new.reason }),
        );
        changes.truncate(200);
    })?;
    Ok(json!({ "days": days, "checked": checked, "would_block": stopped, "would_ask": asked, "would_allow": freed, "changes": changes }))
}
