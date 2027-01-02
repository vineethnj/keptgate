//! The 30 worked examples in docs/verdicts.yaml. The expected verdicts live only in that file.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use keptgate_core::*;
use serde_yaml_ng::Value;

const FILE: &str = include_str!("../../docs/verdicts.yaml");

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => panic!("not text: {other:?}"),
    }
}

fn label(v: &Value) -> Label {
    serde_yaml_ng::from_value(v.clone()).unwrap()
}

/// Turns one example into the facts the gate would find.
fn facts(file: &Value, ex: &Value) -> Facts {
    let (agent, tool) = (text(&ex["agent"]), text(&ex["tool"]));
    let action: Option<Action> = file["tools"].get(&tool).map(|t| serde_yaml_ng::from_value(t["type"].clone()).unwrap());
    let allowed = file["agents"][&agent].as_sequence().expect("agent in the file");
    let knows = &ex["gate_knows"];
    let bool_of = |key: &str| knows.get(key).and_then(Value::as_bool);
    let arg = |key: &str| ex["args"].get(key);
    let money = matches!(action, Some(Action::Pay | Action::Refund));
    let first_label = ex["args"].as_mapping().and_then(|m| m.values().next()).map(|a| label(&a["origin"]));

    Facts {
        agent,
        tool: tool.clone(),
        action,
        agent_known: true,
        tool_unchanged: bool_of("tool_matches_approved").unwrap_or(true),
        undeclared_values: false,
        agent_may_use_tool: allowed.iter().any(|t| text(t) == tool),
        held_label: first_label.unwrap_or_default(),
        claimed_label: knows.get("claimed_origin").map(label),
        amount: arg("amount").and_then(|a| a["value"].as_i64()).map(|a| a * 100),
        limit: money.then(|| file["settings"]["payment_limit"].as_i64().unwrap() * 100),
        repeats: false,
        date_unreadable: false,
        sent_last_24h: knows.get("sent_to_account_last_24h").and_then(Value::as_i64).map(|a| a * 100),
        on_supplier_file: bool_of("on_supplier_file"),
        added_by: knows.get("added_by").and_then(Value::as_str).map(str::to_owned),
        added_by_other: None,
        account_label: arg("account").map(|a| label(&a["origin"])),
        card: arg("card").map(|c| text(&c["value"])),
        cards_that_paid: knows.get("cards_that_paid_order").and_then(Value::as_sequence).map(|c| c.iter().map(text).collect()),
        card_closed: bool_of("card_closed"),
        store_credit: arg("card").map(|c| text(&c["value"]) == "store credit"),
        store_credit_allowed: file["settings"]["allow_store_credit_when_card_closed"].as_bool().unwrap(),
        above_order_total: None,
        destination: knows.get("destination_type").and_then(Value::as_str).map(|d| match d {
            "company" => Destination::Company,
            "the_customer" => Destination::Customer,
            "other" => Destination::Other,
            d => panic!("unknown destination {d}"),
        }),
        private_found: bool_of("private_values_found"),
        only_this_customers_data: bool_of("only_this_customers_data"),
        task_read_private: bool_of("task_read_private_data"),
        unseen_content: bool_of("unseen_content").unwrap_or_default(),
        link_outside: false,
        contact_in_doubt: false,
        // The 30 examples are from before staff could say these things in advance.
        known_place: false,
        place_in_request: false,
        read_only_theirs: false,
        links_known: false,
        not_in_task: false,
        task_read_other_customers: bool_of("only_this_customers_data").map(|only| !only),
        approval: knows.get("approval").map(|a| Approval {
            by: text(&a["by"]),
            on_approval_screen: a["given_on"].as_str() == Some("approval screen"),
            values_match: a["values_match"].as_bool().unwrap(),
            already_used: a["already_used"].as_bool().unwrap(),
            minutes_old: a["minutes_old"].as_i64().unwrap(),
            reasons: None, // filled in below
        }),
    }
}

#[test]
fn every_example_gets_the_verdict_in_the_file() {
    let file: Value = serde_yaml_ng::from_str(FILE).unwrap();
    let rules = Rules::built_in().unwrap();
    let settings = Settings { approval_valid_minutes: file["settings"]["approval_valid_minutes"].as_i64().unwrap(), ..Settings::default() };
    let examples = file["examples"].as_sequence().unwrap();
    assert_eq!(examples.len(), 30, "the file should hold 30 examples");

    let mut wrong = vec![];
    for ex in examples {
        let mut facts = facts(&file, ex);
        // The approval screen shows every reason that the gate has for asking.
        let question = rules.decide(&Facts { approval: None, ..facts.clone() }, &settings);
        if let Some(yes) = &mut facts.approval {
            yes.reasons = Some(question.asks());
        }
        let got = rules.decide(&facts, &settings);
        let (verdict, check) = (serde_yaml_ng::to_value(got.verdict).unwrap(), &ex["decided_by"]);
        let promise: Promise = serde_yaml_ng::from_value(ex["promise"].clone()).unwrap();
        // When an action is allowed, several checks passed. The file names the one its promise depends on.
        let named = got.approved_by.is_some() && check.as_str() == Some("permission")
            || got.findings.iter().any(|f| {
                f.verdict == got.verdict
                    && serde_yaml_ng::to_value(f.check).unwrap() == *check
                    && (got.verdict != Verdict::Allow || f.promise.is_none_or(|p| p == promise))
            });
        let first = got.verdict == Verdict::Allow || serde_yaml_ng::to_value(got.decided_by).unwrap() == *check;
        if verdict != ex["verdict"] || !named || !first {
            wrong.push(format!("{}: wanted {:?} by {:?}, got {got:#?}", text(&ex["id"]), ex["verdict"], check));
        }
    }
    assert!(wrong.is_empty(), "{} of 30 are wrong:\n{}", wrong.len(), wrong.join("\n"));
}
