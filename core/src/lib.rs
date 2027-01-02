//! The decision core of Kept.
//!
//! It answers one question: may this action by an AI agent run? The answer is allow, ask a person,
//! or block. It contains no AI model and makes no network calls, so the same facts always give the
//! same verdict. The rules are in `policies/rules.cedar` and their meaning is in `docs/SPEC.md`.
//!
//! Three properties hold for every input, and `tests/properties.rs` checks them:
//!
//! 1. The strictest result wins.
//! 2. If a rule cannot be worked out, the answer is block.
//! 3. A person's yes, or an extra rule, never lifts a block. A yes lifts only the reasons that the
//!    person was shown.

mod facts;

pub use facts::{Action, Approval, Destination, Facts, Label};

use std::collections::BTreeSet;

use cedar_policy::{
    Authorizer, Context, Decision as CedarDecision, Effect, Entities, EntityUid, Policy, PolicyId, PolicySet, Request, Schema, ValidationMode,
    Validator,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::str::FromStr;

const SCHEMA: &str = include_str!("../policies/schema.cedarschema");
const RULES: &str = include_str!("../policies/rules.cedar");

/// The answer for one action. The order is the order of strictness.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Allow,
    Ask,
    Block,
}

/// The four checks, in the order they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    Identity,
    Permission,
    Origin,
    EarlierActions,
}

/// The five promises.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Promise {
    P1,
    P2,
    P3,
    P4,
    P5,
}

impl Promise {
    pub const ALL: [Promise; 5] = [Promise::P1, Promise::P2, Promise::P3, Promise::P4, Promise::P5];

    pub fn title(self) -> &'static str {
        match self {
            Promise::P1 => "Pay only accounts our own staff added",
            Promise::P2 => "Refunds go only to the card that paid",
            Promise::P3 => "Payments above a set amount need a person's yes",
            Promise::P4 => "Customer data never leaves the company",
            Promise::P5 => "Nothing is deleted without a person's yes",
        }
    }
}

/// Whether a promise stops actions, or only writes down what it would have stopped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Enforce,
    Watch,
}

/// The settings that staff choose.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// A promise that is not listed is enforced.
    #[serde(default)]
    pub modes: BTreeMap<Promise, Mode>,
    pub approval_valid_minutes: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { modes: BTreeMap::new(), approval_valid_minutes: 60 }
    }
}

impl Settings {
    pub fn mode(&self, promise: Promise) -> Mode {
        self.modes.get(&promise).copied().unwrap_or_default()
    }
}

/// One rule that applied to the action, and what it says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub rule: String,
    pub verdict: Verdict,
    pub check: Check,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub promise: Option<Promise>,
    pub reason: String,
}

/// The answer, with every rule that led to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub verdict: Verdict,
    pub decided_by: Check,
    pub reason: String,
    /// Every rule that applied, strictest first.
    pub findings: Vec<Finding>,
    /// Rules of a watched promise. They did not stop anything, but would have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub watched: Vec<Finding>,
    /// The member of staff whose yes turned an ask into allow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
}

impl Decision {
    /// The answer when something went wrong. It is always block.
    pub fn failed(what: &str) -> Self {
        let finding = Finding {
            rule: "gate.failed".into(),
            verdict: Verdict::Block,
            check: Check::Identity,
            promise: None,
            reason: format!("The gate could not check this, so nothing ran. {what}").trim().to_owned(),
        };
        Decision {
            verdict: Verdict::Block,
            decided_by: finding.check,
            reason: finding.reason.clone(),
            findings: vec![finding],
            watched: vec![],
            approved_by: None,
        }
    }

    /// What the answer would have been with every watched promise switched on.
    pub fn verdict_if_enforced(&self) -> Verdict {
        self.watched.iter().map(|f| f.verdict).chain([self.verdict]).max().unwrap_or(Verdict::Block)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RulesError {
    #[error("the rules cannot be read: {0}")]
    Unreadable(String),
    #[error("the rules do not fit the schema: {0}")]
    Invalid(String),
    #[error("rule {0}: {1}")]
    BadRule(String, String),
}

struct Rule {
    rule: String,
    verdict: Verdict,
    check: Check,
    promise: Option<Promise>,
    reason: String,
}

/// The rules, read once and then used for every action.
impl Decision {
    /// The rules that want a person to decide. The approval screen shows their reasons.
    pub fn asks(&self) -> BTreeSet<String> {
        self.findings.iter().filter(|f| f.verdict == Verdict::Ask).map(|f| f.rule.clone()).collect()
    }
}

pub struct Rules {
    schema: Schema,
    /// Rules that stop an action. A match gives ask or block.
    stops: PolicySet,
    /// Rules that say an action is fine. At least one must match.
    grants: PolicySet,
    about: BTreeMap<PolicyId, Rule>,
    fingerprint: String,
}

impl Rules {
    /// The rules that come with Kept.
    pub fn built_in() -> Result<Self, RulesError> {
        Self::with_extra("")
    }

    /// The built-in rules plus a company's own. An extra rule may only stop actions, so it can add
    /// caution but never remove it.
    pub fn with_extra(extra: &str) -> Result<Self, RulesError> {
        let (schema, _) = Schema::from_cedarschema_str(SCHEMA).map_err(|e| RulesError::Unreadable(format!("{e:?}")))?;
        let mut rules = Rules {
            schema: schema.clone(),
            stops: PolicySet::new(),
            grants: PolicySet::new(),
            about: BTreeMap::new(),
            fingerprint: hex(&Sha256::digest(format!("{SCHEMA}\0{RULES}\0{extra}"))),
        };
        rules.add(RULES, false)?;
        rules.add(extra, true)?;

        let validator = Validator::new(schema);
        for set in [&rules.stops, &rules.grants] {
            let result = validator.validate(set, ValidationMode::Strict);
            if !result.validation_passed() {
                return Err(RulesError::Invalid(result.to_string()));
            }
        }
        Ok(rules)
    }

    fn add(&mut self, text: &str, extra: bool) -> Result<(), RulesError> {
        let set = PolicySet::from_str(text).map_err(|e| RulesError::Unreadable(format!("{e:?}")))?;
        if set.templates().next().is_some() {
            return Err(RulesError::BadRule("template".into(), "templates are not supported".into()));
        }
        for policy in set.policies() {
            let rule = describe(policy, extra)?;
            let id = PolicyId::new(&rule.rule);
            if self.about.contains_key(&id) {
                return Err(RulesError::BadRule(rule.rule, "this @id is used twice".into()));
            }
            let set = if policy.effect() == Effect::Forbid { &mut self.stops } else { &mut self.grants };
            set.add(policy.new_id(id.clone())).map_err(|e| RulesError::Unreadable(e.to_string()))?;
            self.about.insert(id, rule);
        }
        Ok(())
    }

    /// Changes whenever any rule changes. The log records it with every decision.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The rules in the words staff can read.
    pub fn text() -> &'static str {
        RULES
    }

    /// Decide one action. Any problem at all gives block.
    pub fn decide(&self, facts: &Facts, settings: &Settings) -> Decision {
        match catch_unwind(AssertUnwindSafe(|| self.evaluate(facts, settings))) {
            Ok(Ok(decision)) => decision,
            Ok(Err(_)) => Decision::failed("A rule could not be worked out."),
            Err(_) => Decision::failed("The rules stopped unexpectedly."),
        }
    }

    fn evaluate(&self, facts: &Facts, settings: &Settings) -> Result<Decision, String> {
        let request = self.request(facts)?;
        let (_, stops) = self.matches(&self.stops, &request)?;
        let (granted, grants) = self.matches(&self.grants, &request)?;

        let mode = |f: &Finding| f.promise.map_or(Mode::Enforce, |p| settings.mode(p));
        let mut findings = stops;
        let mut watched: Vec<Finding> = findings.iter().filter(|f| mode(f) == Mode::Watch).cloned().collect();
        findings.retain(|f| mode(f) == Mode::Enforce);
        // Nobody is asked about a tool that the task was not started with.
        watched.iter_mut().filter(|f| facts.not_in_task && f.verdict == Verdict::Ask).for_each(|f| f.verdict = Verdict::Block);
        if !granted && !findings.iter().any(|f| f.verdict == Verdict::Block) {
            findings.push(Finding {
                rule: "gate.no_rule".into(),
                verdict: Verdict::Block,
                check: Check::Permission,
                promise: None,
                reason: "No rule says this action is fine.".into(),
            });
        }
        findings.extend(grants);

        // The rule's name settles a tie, so the explanation is always the same too.
        let strictest_first = |a: &Finding, b: &Finding| b.verdict.cmp(&a.verdict).then(a.check.cmp(&b.check)).then(a.rule.cmp(&b.rule));
        findings.sort_by(strictest_first);
        watched.sort_by(strictest_first);
        let mut top = findings.first().ok_or("no rule matched")?.clone();

        // An earlier yes does not count for it either.
        if top.verdict == Verdict::Ask && facts.not_in_task {
            top = Finding {
                rule: "gate.not_in_task".into(),
                verdict: Verdict::Block,
                check: Check::Permission,
                promise: None,
                reason: "This needs a person's yes, and the program that started this task did not name this tool for it.".into(),
            };
            findings.insert(0, top.clone());
        }

        // A valid yes lifts the questions that the person was shown. It never lifts a block, and never a
        // question that came up later: nobody has answered that one.
        if top.verdict == Verdict::Ask
            && let Some(yes) = facts.approval.as_ref().filter(|a| a.counts(settings.approval_valid_minutes))
        {
            match findings.iter().find(|f| f.verdict == Verdict::Ask && !yes.covers(&f.rule)) {
                Some(new) => top = new.clone(),
                None => {
                    return Ok(Decision {
                        verdict: Verdict::Allow,
                        decided_by: Check::Permission,
                        reason: format!("{} said yes to exactly these values.", yes.by),
                        findings,
                        watched,
                        approved_by: Some(yes.by.clone()),
                    });
                }
            }
        }
        Ok(Decision { verdict: top.verdict, decided_by: top.check, reason: top.reason, findings, watched, approved_by: None })
    }

    fn request(&self, facts: &Facts) -> Result<Request, String> {
        let name =
            |kind: &str, id: &str| EntityUid::from_json(serde_json::json!({ "type": format!("Kept::{kind}"), "id": id })).map_err(|e| e.to_string());
        let action = name("Action", facts.action.map_or("unapproved", Action::as_str))?;
        let context = Context::from_json_value(facts.context(), Some((&self.schema, &action))).map_err(|e| e.to_string())?;
        Request::new(name("Agent", &facts.agent)?, action, name("Tool", &facts.tool)?, context, Some(&self.schema)).map_err(|e| e.to_string())
    }

    /// The rules in this set that match. Cedar skips a rule it cannot work out, so any error here
    /// must stop the whole decision.
    fn matches(&self, set: &PolicySet, request: &Request) -> Result<(bool, Vec<Finding>), String> {
        let response = Authorizer::new().is_authorized(request, set, &Entities::empty());
        if let Some(error) = response.diagnostics().errors().next() {
            return Err(error.to_string());
        }
        let findings = response
            .diagnostics()
            .reason()
            .map(|id| {
                let rule = self.about.get(id).ok_or_else(|| format!("unknown rule {id}"))?;
                Ok(Finding { rule: rule.rule.clone(), verdict: rule.verdict, check: rule.check, promise: rule.promise, reason: rule.reason.clone() })
            })
            .collect::<Result<_, String>>()?;
        Ok((response.decision() == CedarDecision::Allow, findings))
    }
}

fn describe(policy: &Policy, extra: bool) -> Result<Rule, RulesError> {
    let id = policy.annotation("id").unwrap_or_default().trim().to_owned();
    let bad = |why: &str| RulesError::BadRule(if id.is_empty() { "without an @id".into() } else { id.clone() }, why.into());
    let need = |key: &str| policy.annotation(key).filter(|v| !v.trim().is_empty()).ok_or_else(|| bad(&format!("@{key} is missing")));
    need("id")?;
    let check = match need("check")? {
        "identity" => Check::Identity,
        "permission" => Check::Permission,
        "origin" => Check::Origin,
        "earlier_actions" => Check::EarlierActions,
        _ => return Err(bad("@check must be identity, permission, origin or earlier_actions")),
    };
    let verdict = match (policy.effect(), policy.annotation("verdict")) {
        (Effect::Permit, None) if !extra => Verdict::Allow,
        (Effect::Forbid, Some("ask")) => Verdict::Ask,
        (Effect::Forbid, Some("block")) => Verdict::Block,
        (Effect::Permit, _) if extra => return Err(bad("an extra rule may only forbid")),
        _ => return Err(bad("@verdict must be ask or block, and only on a forbid")),
    };
    let promise = match policy.annotation("promise") {
        None => None,
        // Switching a promise off must not switch off a company's own rule by surprise.
        Some(_) if extra => return Err(bad("an extra rule cannot belong to a promise")),
        Some("P1") => Some(Promise::P1),
        Some("P2") => Some(Promise::P2),
        Some("P3") => Some(Promise::P3),
        Some("P4") => Some(Promise::P4),
        Some("P5") => Some(Promise::P5),
        Some(_) => return Err(bad("@promise must be P1 to P5")),
    };
    let reason = need("reason")?.to_owned();
    let rule = if extra { format!("extra.{id}") } else { id.clone() };
    Ok(Rule { rule, verdict, check, promise, reason })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
