//! The rules in docs/SPEC.md that the 30 examples do not reach (section 10), and extra rules.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use keptgate_core::*;

fn base(action: Action) -> Facts {
    Facts {
        agent: "agent".into(),
        tool: "tool".into(),
        action: Some(action),
        agent_known: true,
        tool_unchanged: true,
        agent_may_use_tool: true,
        ..Facts::default()
    }
}

fn payment() -> Facts {
    Facts {
        amount: Some(5_000),
        limit: Some(10_000),
        sent_last_24h: Some(0),
        on_supplier_file: Some(true),
        added_by: Some("Asha in Finance".into()),
        ..base(Action::Pay)
    }
}

fn refund(cards: &[&str]) -> Facts {
    Facts {
        amount: Some(5_000),
        limit: Some(10_000),
        sent_last_24h: Some(0),
        card: Some(cards[0].into()),
        cards_that_paid: Some(cards.iter().map(|c| (*c).to_owned()).collect()),
        card_closed: Some(false),
        store_credit: Some(false),
        ..base(Action::Refund)
    }
}

fn yes() -> Approval {
    Approval { by: "Ravi in Finance".into(), on_approval_screen: true, values_match: true, already_used: false, minutes_old: 1 }
}

fn decide(f: Facts) -> Decision {
    Rules::built_in().unwrap().decide(&f, &Settings::default())
}

#[track_caller]
fn expect(f: Facts, verdict: Verdict, rule: &str) {
    let got = decide(f);
    assert_eq!(got.verdict, verdict, "{got:#?}");
    assert!(got.findings.iter().any(|x| x.rule == rule), "{rule} is missing from {got:#?}");
}

#[test]
fn the_limit_is_exact_to_the_last_paisa() {
    let pay = |amount, sent| Facts { amount: Some(amount), sent_last_24h: Some(sent), ..payment() };
    expect(pay(10_000, 0), Verdict::Allow, "p3.ok");
    expect(pay(10_001, 0), Verdict::Ask, "p3.over_limit");
    expect(pay(1, 9_999), Verdict::Allow, "p3.ok");
    expect(pay(1, 10_000), Verdict::Ask, "p3.split");
    expect(pay(9_999, 2), Verdict::Ask, "p3.split");
}

#[test]
fn an_agent_that_cannot_prove_its_id_is_blocked() {
    expect(Facts { agent_known: false, ..payment() }, Verdict::Block, "identity.agent");
}

#[test]
fn a_value_the_description_does_not_mention_is_blocked() {
    expect(Facts { undeclared_values: true, ..payment() }, Verdict::Block, "identity.values");
}

#[test]
fn staff_may_add_an_account_through_an_agent() {
    let change = |label| Facts { account_label: Some(label), ..base(Action::PayeeChange) };
    expect(change(Label::Staff), Verdict::Ask, "p1.change_yes");
    expect(Facts { approval: Some(yes()), ..change(Label::Staff) }, Verdict::Allow, "p1.change_ok");
    for label in [Label::System, Label::Customer, Label::Outside, Label::Unknown] {
        expect(change(label), Verdict::Block, "p1.change");
    }
}

#[test]
fn two_cards_need_a_person_and_a_closed_card_needs_the_exception() {
    expect(refund(&["1111", "2222"]), Verdict::Ask, "p2.several_cards");
    let credit = Facts { card: Some("store credit".into()), store_credit: Some(true), card_closed: Some(true), ..refund(&["1111"]) };
    expect(credit.clone(), Verdict::Ask, "p2.store_credit");
    expect(Facts { store_credit_allowed: true, ..credit.clone() }, Verdict::Allow, "p2.store_credit_ok");
    // The exception is only for a closed card.
    expect(Facts { store_credit_allowed: true, card_closed: Some(false), ..credit }, Verdict::Block, "p2.other_card");
}

#[test]
fn refunding_more_than_the_customer_paid_needs_a_person() {
    let over = |above| Facts { above_order_total: above, ..refund(&["1111"]) };
    expect(over(Some(true)), Verdict::Ask, "p2.above_total");
    expect(over(Some(false)), Verdict::Allow, "p2.ok");
    expect(over(None), Verdict::Allow, "p2.ok");
}

#[test]
fn an_amount_that_cannot_be_read_needs_a_person() {
    for amount in [None, Some(0), Some(-5_000)] {
        expect(Facts { amount, ..payment() }, Verdict::Ask, "p3.unreadable");
    }
}

#[test]
fn a_yes_that_expired_was_used_or_was_for_other_values_does_not_count() {
    let over = |approval| Facts { amount: Some(20_000), approval: Some(approval), ..payment() };
    assert_eq!(decide(over(yes())).verdict, Verdict::Allow);
    assert_eq!(decide(over(Approval { minutes_old: 60, ..yes() })).verdict, Verdict::Allow);
    for bad in [
        Approval { minutes_old: 61, ..yes() },
        Approval { minutes_old: -1, ..yes() },
        Approval { already_used: true, ..yes() },
        Approval { values_match: false, ..yes() },
        Approval { on_approval_screen: false, ..yes() },
        Approval { by: "  ".into(), ..yes() },
    ] {
        expect(over(bad), Verdict::Ask, "p3.over_limit");
    }
}

#[test]
fn an_approved_processor_and_a_task_that_read_nothing_private_may_send() {
    let send = |destination, private, read| Facts {
        destination: Some(destination),
        private_found: Some(private),
        task_read_private: Some(read),
        ..base(Action::SendOut)
    };
    expect(send(Destination::Processor, true, true), Verdict::Allow, "p4.inside_ok");
    expect(send(Destination::Other, false, false), Verdict::Allow, "p4.nothing_private_ok");
}

#[test]
fn a_payment_without_an_account_says_so() {
    expect(Facts { on_supplier_file: None, ..payment() }, Verdict::Block, "p1.no_account");
    expect(Facts { on_supplier_file: Some(false), ..payment() }, Verdict::Block, "p1.not_on_file");
}

#[test]
fn something_the_gate_cannot_look_into_needs_a_person() {
    let share = |destination, private| Facts {
        destination: Some(destination),
        private_found: Some(private),
        task_read_private: Some(false),
        task_read_other_customers: Some(false),
        only_this_customers_data: Some(true),
        unseen_content: true,
        ..base(Action::SendOut)
    };
    for outside in [Destination::Other, Destination::Customer, Destination::Processor] {
        expect(share(outside, false), Verdict::Ask, "p4.unseen");
    }
    expect(share(Destination::Company, false), Verdict::Allow, "p4.inside_ok");
    expect(share(Destination::Other, true), Verdict::Block, "p4.private");
}

#[test]
fn a_sum_too_large_to_work_out_is_blocked() {
    let got = decide(Facts { amount: Some(1), limit: Some(i64::MAX), sent_last_24h: Some(i64::MAX), ..payment() });
    assert_eq!(got.verdict, Verdict::Block, "{got:#?}");
}

#[test]
fn nothing_known_is_blocked() {
    assert_eq!(decide(Facts::default()).verdict, Verdict::Block);
}

const EXTRA: &str = r#"@id("night") @check("permission") @verdict("ask") @reason("Large for us.")
    forbid (principal, action == Kept::Action::"pay", resource) when { context has amount && context.amount > 1000 };"#;

#[test]
fn an_extra_rule_adds_caution() {
    let rules = Rules::with_extra(EXTRA).unwrap();
    let got = rules.decide(&payment(), &Settings::default());
    assert_eq!((got.verdict, got.findings[0].rule.as_str()), (Verdict::Ask, "extra.night"));
    assert_ne!(rules.fingerprint(), Rules::built_in().unwrap().fingerprint());
    // It cannot lift what Kept itself blocks.
    let blocked = rules.decide(&Facts { on_supplier_file: Some(false), ..payment() }, &Settings::default());
    assert_eq!(blocked.verdict, Verdict::Block);
}

#[test]
fn an_extra_rule_that_allows_or_is_unclear_is_refused() {
    let refused = [
        r#"@id("x") @check("origin") @reason("r") permit (principal, action, resource);"#,
        r#"@id("x") @check("origin") @reason("r") forbid (principal, action, resource);"#,
        r#"@id("x") @check("origin") @verdict("allow") @reason("r") forbid (principal, action, resource);"#,
        r#"@id("x") @check("origin") @verdict("ask") forbid (principal, action, resource);"#,
        r#"@id("x") @check("luck") @verdict("ask") @reason("r") forbid (principal, action, resource);"#,
        r#"@check("origin") @verdict("ask") @reason("r") forbid (principal, action, resource);"#,
        r#"@id("x") @promise("P1") @check("origin") @verdict("ask") @reason("r") forbid (principal, action, resource);"#,
        r#"@id("x") @check("origin") @verdict("ask") @reason("r") forbid (principal, action, resource) when { context.amount > 1 };"#,
        r#"@id("x") @check("origin") @verdict("ask") @reason("r") forbid (principal, action, resource) when { context.typo };"#,
        "not a rule",
    ];
    for text in refused {
        assert!(Rules::with_extra(text).is_err(), "this should be refused: {text}");
    }
}
