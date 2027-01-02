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
    let reasons = ["p1.nobody_recorded", "p1.change_yes", "p3.over_limit", "p5.delete"].map(str::to_owned);
    Approval {
        by: "Ravi in Finance".into(),
        on_approval_screen: true,
        values_match: true,
        already_used: false,
        minutes_old: 1,
        reasons: Some(reasons.into()),
    }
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
fn a_payment_that_repeats_or_has_an_odd_date_needs_a_person() {
    let tiny = || Facts { amount: Some(1), ..payment() };
    expect(Facts { repeats: true, ..tiny() }, Verdict::Ask, "p3.repeats");
    expect(Facts { date_unreadable: true, ..tiny() }, Verdict::Ask, "p3.date");
    expect(Facts { repeats: true, ..refund(&["1111"]) }, Verdict::Ask, "p3.repeats");
}

#[test]
fn only_staff_can_vouch_for_an_account() {
    let by = |staff: Option<&str>, other: Option<&str>| Facts { added_by: staff.map(Into::into), added_by_other: other.map(Into::into), ..payment() };
    expect(by(Some("Asha"), None), Verdict::Allow, "p1.ok");
    expect(by(None, Some("Web form")), Verdict::Ask, "p1.not_staff");
    expect(by(None, None), Verdict::Ask, "p1.nobody_recorded");
    expect(by(Some(" "), Some(" ")), Verdict::Ask, "p1.nobody_recorded");
    assert!(decide(by(None, Some("Web form"))).findings.iter().all(|f| f.rule != "p1.nobody_recorded" && f.rule != "p1.ok"));
}

#[test]
fn a_link_to_a_stranger_is_a_way_out() {
    let send = |destination, private_found, link_outside| Facts {
        destination: Some(destination),
        private_found: Some(private_found),
        only_this_customers_data: Some(true),
        task_read_private: Some(true),
        task_read_other_customers: Some(false),
        link_outside,
        ..base(Action::SendOut)
    };
    for to in [Destination::Company, Destination::Processor, Destination::Customer] {
        expect(send(to, true, true), Verdict::Block, "p4.link_private");
        expect(send(to, false, true), Verdict::Ask, "p4.link_read");
        assert_eq!(decide(send(to, true, false)).verdict, Verdict::Allow);
    }
    let new_task = Facts { task_read_private: Some(false), ..send(Destination::Company, false, true) };
    assert_eq!(decide(new_task).verdict, Verdict::Allow, "nothing was read, so a link carries nothing out");
}

/// A message to this place, from a task that has read customer data, and with none in it that the gate knows.
fn after_reading(destination: Destination) -> Facts {
    Facts {
        destination: Some(destination),
        private_found: Some(false),
        task_read_private: Some(true),
        task_read_other_customers: Some(true),
        ..base(Action::SendOut)
    }
}

#[test]
fn what_staff_said_before_answers_only_the_question_about_other_words() {
    let known = |f: Facts| Facts { known_place: true, place_in_request: true, ..f };
    let requested = |f: Facts| Facts { place_in_request: true, ..f };
    let reply = |f: Facts| Facts { read_only_theirs: true, ..f };
    let stranger = || after_reading(Destination::Other);
    expect(stranger(), Verdict::Ask, "p4.read_private");
    expect(known(stranger()), Verdict::Allow, "p4.known_place_ok");
    expect(requested(stranger()), Verdict::Allow, "p4.request_ok");
    expect(reply(stranger()), Verdict::Allow, "p4.reply_ok");
    for lifted in [known(stranger()), requested(stranger()), reply(stranger())] {
        expect(Facts { private_found: Some(true), ..lifted.clone() }, Verdict::Block, "p4.private");
        expect(Facts { unseen_content: true, ..lifted.clone() }, Verdict::Ask, "p4.unseen");
        expect(Facts { link_outside: true, ..lifted.clone() }, Verdict::Ask, "p4.read_private");
        assert_eq!(decide(Facts { link_outside: true, links_known: true, ..lifted }).verdict, Verdict::Allow);
    }

    let customer = || after_reading(Destination::Customer);
    expect(customer(), Verdict::Ask, "p4.read_others");
    expect(known(customer()), Verdict::Allow, "p4.customer_ok");
    expect(requested(customer()), Verdict::Allow, "p4.customer_ok");
    expect(reply(customer()), Verdict::Ask, "p4.read_others");
    expect(Facts { contact_in_doubt: true, ..known(customer()) }, Verdict::Ask, "p4.two_contacts");
    expect(Facts { private_found: Some(true), ..known(customer()) }, Verdict::Block, "p4.wrong_customer");

    expect(Facts { contact_in_doubt: true, ..known(after_reading(Destination::Other)) }, Verdict::Ask, "p4.two_contacts");

    let linked =
        |links_known, private| Facts { link_outside: true, links_known, private_found: Some(private), ..after_reading(Destination::Company) };
    expect(linked(false, false), Verdict::Ask, "p4.link_read");
    assert_eq!(decide(linked(true, false)).verdict, Verdict::Allow);
    expect(linked(true, true), Verdict::Block, "p4.link_private");

    let delete = Facts { known_place: true, place_in_request: true, read_only_theirs: true, ..base(Action::Delete) };
    expect(delete, Verdict::Ask, "p5.delete");
}

#[test]
fn a_tool_that_the_task_was_not_started_with_asks_nobody() {
    let other = |f: Facts| Facts { not_in_task: true, ..f };
    expect(other(base(Action::Delete)), Verdict::Block, "gate.not_in_task");
    expect(other(after_reading(Destination::Other)), Verdict::Block, "gate.not_in_task");
    let yes = Approval { reasons: Some(["p5.delete".to_owned(), "gate.not_in_task".to_owned()].into()), ..yes() };
    expect(Facts { approval: Some(yes), ..other(base(Action::Delete)) }, Verdict::Block, "gate.not_in_task");
    // What needs nobody's yes still runs, and a block keeps its own reason.
    assert_eq!(decide(other(payment())).verdict, Verdict::Allow);
    expect(other(Facts { on_supplier_file: Some(false), ..payment() }), Verdict::Block, "p1.not_on_file");
}

#[test]
fn a_customer_with_two_addresses_could_be_two_people() {
    let send = |private_found, read, contact_in_doubt| Facts {
        destination: Some(Destination::Customer),
        private_found: Some(private_found),
        only_this_customers_data: Some(true),
        task_read_private: Some(read),
        task_read_other_customers: Some(false),
        contact_in_doubt,
        ..base(Action::SendOut)
    };
    expect(send(true, true, true), Verdict::Ask, "p4.two_contacts");
    expect(send(false, true, true), Verdict::Ask, "p4.two_contacts");
    expect(send(true, false, true), Verdict::Ask, "p4.two_contacts");
    assert_eq!(decide(send(false, false, true)).verdict, Verdict::Allow);
    assert_eq!(decide(send(true, true, false)).verdict, Verdict::Allow);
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
        Approval { reasons: Some(["p1.nobody_recorded".to_owned()].into()), ..yes() },
        Approval { reasons: Some([].into()), ..yes() },
        Approval { reasons: None, ..yes() },
    ] {
        expect(over(bad), Verdict::Ask, "p3.over_limit");
    }
}

#[test]
fn a_yes_does_not_cover_a_reason_that_came_up_later() {
    // The person saw that the amount is above the limit. After the yes, the name vanished from the supplier file.
    let over = Facts { amount: Some(20_000), approval: Some(yes()), ..payment() };
    let saw_the_limit = Approval { reasons: Some(["p3.over_limit".to_owned()].into()), ..yes() };
    assert_eq!(decide(Facts { approval: Some(saw_the_limit.clone()), ..over.clone() }).verdict, Verdict::Allow);
    let nameless = Facts { added_by: None, ..over };
    assert_eq!(decide(nameless.clone()).verdict, Verdict::Allow, "both reasons were on the screen");
    let got = decide(Facts { approval: Some(saw_the_limit), ..nameless });
    assert_eq!((got.verdict, got.approved_by), (Verdict::Ask, None));
    assert_eq!(got.reason, "This account is on the supplier file, but the file does not show who added it.", "the new reason comes first");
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
