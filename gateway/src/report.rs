//! What the staff screens show: the status of each promise, and the replay of past activity.

use crate::config::Tool;
use crate::doubt;
use crate::engine::{DAY, Engine};
use crate::store::{self, part};
use keptgate_core::{Action, Decision, Facts, Label, Mode, Promise, Settings, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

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
    // Every tool that some agent has. The gate's own ones are described here, and not by staff.
    let names: BTreeSet<&String> = config.agents.values().flatten().filter(|name| !name.starts_with("kept.")).collect();
    let all: Vec<(&String, &Tool)> = names.into_iter().filter_map(|name| Some((name, config.tools.get(name)?))).collect();
    let connected: Vec<(&String, &Tool)> = all.iter().filter(|(_, tool)| types.contains(&tool.action)).copied().collect();
    // A payment that the settings call something else would leave no payment tool at all.
    let wrong_types = all.iter().flat_map(|(name, tool)| doubt::wrong_type(promise, name, tool, engine.approved.get(*name).map(|a| &a.definition)));
    if connected.is_empty() {
        return [format!("No agent has {what} here, so Kept protects nothing yet.")].into_iter().chain(wrong_types).collect();
    }
    let mut why: Vec<String> = vec![];
    match engine.settings.mode(promise) {
        Mode::Enforce => {}
        Mode::Watch => why.push("It is only being watched, so it stops nothing.".into()),
    }
    let mut need = |fine: bool, otherwise: &str| {
        if !fine {
            why.push(otherwise.to_owned())
        }
    };
    let shell = "Staff have not confirmed that agents have no shell, browser or other tools outside the gate.";
    need(
        !connected.iter().any(|(name, _)| engine.is_sdk(name)),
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
            for (name, code) in connected.iter().filter_map(|(name, t)| Some((name, t.unchecked_bank_code()?))) {
                let ours = if doubt::may_be_our_bank(code) { " If it is about your own bank, name it in checked instead." } else { "" };
                let code = format!(
                    "{name} takes \"{code}\", a bank code that the gate does not check. Fill it in from the supplier file, with from_file.{ours}"
                );
                need(false, &code);
            }
            need(
                config.suppliers.as_ref().is_none_or(|s| !s.staff.is_empty()),
                "There is no list of the staff who may add a supplier, so every payment waits for a person. Set staff in [suppliers].",
            );
            need(c.supplier_file_is_protected, "Staff have not confirmed that only they can change the supplier file.");
            // Only what staff wrote can become a new account.
            let adds_accounts = connected.iter().any(|(_, t)| t.action == Action::PayeeChange);
            for (name, _) in all.iter().filter(|(_, t)| adds_accounts && t.label == Label::Staff && !t.only_staff_can_write) {
                need(
                    false,
                    &format!(
                        "{name} counts as written by staff. If a person has checked that nobody else can write there, set only_staff_can_write = true."
                    ),
                );
            }
        }
        Promise::P2 => {
            need(
                c.no_other_way_to_refund,
                "Staff have not confirmed that agents have no other way to refund, such as store credit or a bank transfer.",
            );
            // The order says what the customer paid.
            let in_smallest = connected.iter().filter(|_| config.orders.as_ref().is_some_and(|o| o.total_in_smallest_unit));
            in_smallest.filter_map(|(name, t)| doubt::wrong_decimals(name, t, &config.company)).for_each(|unit| need(false, &unit));
        }
        Promise::P3 => {
            need(config.limit().is_some(), "Staff have not set a payment limit.");
            for (name, date) in connected.iter().filter_map(|(name, t)| Some((name, t.unmarked_date()?))) {
                let date = format!(
                    "{name} takes a date, or can pay again and again, and the gate does not look at that. Name \"{date}\" in date or repeats, or in checked if it is something else."
                );
                need(false, &date);
            }
            let in_smallest = connected.iter().filter(|(_, t)| t.amount_in_smallest_unit);
            in_smallest.filter_map(|(name, t)| doubt::wrong_decimals(name, t, &config.company)).for_each(|unit| need(false, &unit));
            need(
                c.all_payments_pass_the_gate,
                "Staff have not confirmed that all agent payments pass the gate, so the daily total could be too low.",
            );
        }
        Promise::P4 => {
            need(all.iter().any(|(_, t)| !t.private.is_empty()), "No tool that an agent has says which fields hold customer data.");
            need(
                !all.iter().any(|(name, tool)| engine.is_sdk(name) && tool.reads_customer_data()),
                "Customer data is read inside the agent's own program, and the gate knows only what that program reports.",
            );
            // Two people can have one name.
            let is_name = |field: &str| crate::values::plain(field).ends_with("NAME") && !crate::values::plain(field).ends_with("USERNAME");
            let is_shared = |t: &Tool, c: &String| t.private.contains(c) && !t.contact.contains(c) && !doubt::is_a_number(c);
            let by_name = |t: &Tool| t.customer.as_ref().is_some_and(|c| !t.checked.contains(c) && (is_name(c) || is_shared(t, c)));
            need(
                !config.tools.values().any(by_name),
                "A tool tells customers apart by a private field such as their name, and two people can share that. Use a customer number, or name the field in checked if nobody shares it.",
            );
            need(c.private_fields_are_listed, "Staff have not confirmed that every private field is listed.");
            for (name, file) in connected.iter().filter_map(|(name, t)| Some((name, t.unmarked_file()?))) {
                let file = format!(
                    "With \"{file}\", {name} can send a file that the gate cannot look into. List that argument in unseen, or in checked if it is something else."
                );
                need(false, &file);
            }
            // A customer's own mail holds their number too, and it has no fields that say so.
            let open = |t: &Tool| t.label <= Label::Customer && t.private.is_empty() && t.may_hold_customer_data.is_none();
            let open: Vec<&str> = all.iter().filter(|(_, t)| open(t)).map(|(name, _)| name.as_str()).collect();
            need(
                open.is_empty(),
                &format!(
                    "Outsiders write what {} returns, so customer data can be in it, and the gate would not know. Set may_hold_customer_data to true, or to false if no customer or agent can write there.",
                    open.join(" or ")
                ),
            );
            need(
                c.no_tool_sends_data_as_a_side_effect,
                "Staff have not confirmed that no tool sends data as a side effect, such as a calendar invitation.",
            );
            need(
                c.model_provider_is_approved,
                "The company that runs the AI model sees customer data, and staff have not approved it as a processor.",
            );
            need(
                config.gate.task_hours.is_none() || c.agents_forget_after_task_hours,
                "With task_hours, the gate forgets after some hours that an agent has read customer data. An agent that still remembers it could then send it out in other words. Take task_hours out, or let staff confirm that the agents start with an empty memory by then.",
            );
            for (name, field) in all.iter().filter_map(|(name, t)| Some((name, t.written_by.as_ref().filter(|f| !t.checked.contains(*f))?))) {
                need(
                    doubt::is_writer(field),
                    &format!(
                        "For {name}, written_by is \"{field}\", and that does not sound like the sender. If the address in it is not the one of whoever wrote everything in the record, one customer's words could go to another. Name it in checked if it is."
                    ),
                );
            }
            doubt::shared_places(&config.company, &config.processors).iter().for_each(|place| need(false, place));
        }
        Promise::P5 => {
            need(c.no_direct_database_access, "Staff have not confirmed that agents have no direct access to a database.");
            need(c.overwrites_count_as_deletes, "Staff have not confirmed that tools which overwrite data are described as deletes.");
            need(c.no_cleanup_job_outside_the_gate, "Staff have not confirmed that no cleanup job removes data by itself.");
        }
    }
    why.extend(wrong_types);
    why.extend(connected.iter().flat_map(|(name, tool)| doubt::not_looked_at(promise, name, tool)));
    why.extend(all.iter().filter_map(|(name, tool)| never_seen(engine, promise, name, tool)));
    why.extend(all.iter().filter_map(|(name, tool)| not_listed(engine, promise, name, tool)));
    if matches!(promise, Promise::P1 | Promise::P4) {
        why.extend(all.iter().filter_map(|(name, tool)| doubt::keeps_things(name, tool, engine.approved.get(*name).map(|a| &a.definition))));
    }
    why.extend(old_list(engine, &all));
    why.extend(engine.trouble());
    why
}

/// A field that no record ever had. Then the settings call it something else than the tool does.
fn never_seen(engine: &Engine, promise: Promise, name: &str, tool: &Tool) -> Option<String> {
    let (fields, matters) = match promise {
        // Without the right name, what an outsider wrote would count as from staff.
        Promise::P1 if tool.label == Label::Staff => (&tool.outside_fields, "What stands there under another name counts as from staff"),
        Promise::P4 => (&tool.private, "If it has another name, the gate does not know that this is customer data"),
        _ => return None,
    };
    let seen = match engine.store().fields_of(name, &tool.named_fields().collect::<Vec<_>>()) {
        Ok(None) => return None, // nothing came back yet
        Ok(Some(seen)) => seen,
        Err(why) => return Some(format!("It is not known which fields {name} has: {why}.")),
    };
    let missing: Vec<String> = fields.iter().filter(|f| !seen.contains(*f) && !tool.checked.contains(*f)).map(|f| format!("\"{f}\"")).collect();
    let missing = Some(missing.join(" or ")).filter(|m| !m.is_empty())?;
    Some(format!("No record from {name} ever had a field {missing}. {matters}. If the name is right, add it to checked."))
}

/// Fields in the records of this tool that sound like the data of a person, although the settings do not say so.
fn not_listed(engine: &Engine, promise: Promise, name: &str, tool: &Tool) -> Option<String> {
    // Everything from such a tool counts as customer data already.
    if promise != Promise::P4 || tool.may_hold_customer_data == Some(true) {
        return None;
    }
    let seen = engine.store().fields_of(name, &tool.named_fields().collect::<Vec<_>>()).ok()??; // the reason before this one speaks of errors
    let open = |field: &&String| doubt::is_personal(field) && !tool.private.contains(*field) && !tool.checked.contains(*field);
    let open: Vec<String> = seen.iter().filter(open).map(|field| format!("\"{field}\"")).collect();
    let open = Some(open.join(" and ")).filter(|open| !open.is_empty())?;
    Some(format!(
        "Records from {name} have {open}, and the gate does not know that this is customer data. Name it in private, or in checked if it is none."
    ))
}

/// Has a named person looked at the coverage list, and has nothing changed since?
fn old_list(engine: &Engine, all: &[(&String, &Tool)]) -> Option<String> {
    let c = &engine.config.coverage;
    if c.confirmed_by.trim().is_empty() || c.confirmed_on.trim().is_empty() {
        return Some("Nobody has put their name and a date on the coverage list.".into());
    }
    let Some(day) = crate::values::day(&c.confirmed_on) else {
        return Some("The date on the coverage list is not a date. Write confirmed_on like 2027-02-01.".into());
    };
    // Somewhere on earth it is tomorrow already, and somewhere else it is still yesterday.
    let today = engine.now().div_euclid(DAY);
    if day > today + 1 {
        return Some("The date on the coverage list lies in the future.".into());
    }
    if day < today - 366 {
        return Some("The coverage list was confirmed more than a year ago. Look through it again, and change confirmed_on.".into());
    }
    let looked_until = (day + 1) * DAY + DAY / 2;
    let in_use = |name: &&String| all.iter().any(|(one, _)| one == name) || engine.lookups().any(|one| one == *name);
    let newer = engine.approved.iter().filter(|(name, tool)| in_use(name) && tool.approved_at >= looked_until).map(|(name, _)| name).next()?;
    Some(format!("{newer} was approved after somebody confirmed the coverage list. Look through the list again, and change confirmed_on."))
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
        // A person said yes to this. With the new settings they would have been shown the new reasons as well.
        if let Some(mut yes) = facts.approval.take() {
            yes.reasons = Some(engine.rules.decide(&facts, &settings).asks());
            facts.approval = Some(yes);
        }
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
