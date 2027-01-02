//! Random facts, checked two ways: against a second version of the spec written in plain Rust, and
//! against the three properties that must hold for every input.
#![allow(clippy::unwrap_used)]

use keptgate_core::*;
use proptest::option::of;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

static RULES: LazyLock<Rules> = LazyLock::new(|| Rules::built_in().unwrap());

/// The name of every rule, for a person who was shown everything.
static EVERY_REASON: LazyLock<BTreeSet<String>> =
    LazyLock::new(|| Rules::text().split("@id(\"").skip(1).map(|rest| rest.split('"').next().unwrap().to_owned()).collect());

/// The tables of docs/SPEC.md, sections 4 to 7, written without looking at the policy file's form.
fn spec(f: &Facts, minutes: i64) -> Verdict {
    use Verdict::{Allow, Ask, Block};
    let Some(action) = f.action else { return Block };
    if !f.agent_known || !f.tool_unchanged || f.undeclared_values || !f.agent_may_use_tool {
        return Block;
    }
    if f.claimed_label.is_some_and(|claim| claim > f.held_label) {
        return Block;
    }
    let limit = || match (f.limit, f.sent_last_24h, f.amount) {
        (None, ..) | (_, None, _) => Block,
        (_, _, None) => Ask,
        (Some(limit), Some(sent), Some(amount)) => match amount.checked_add(sent) {
            _ if amount <= 0 => {
                // Unreadable. The sum still has to be computable, or the gate stops.
                if amount <= limit && amount.checked_add(sent).is_none() { Block } else { Ask }
            }
            None => Block,
            Some(total) if amount > limit || total > limit => Ask,
            Some(_) => Allow,
        },
    };
    // A payment that repeats, or for a day that nobody can read, needs a person whatever the amount.
    let limit = || limit().max(if f.repeats || f.date_unreadable { Ask } else { Allow });
    let named = f.added_by.as_deref().is_some_and(|n| !n.trim().is_empty());
    let result = match action {
        Action::Read | Action::Handoff | Action::MemoryWrite => Allow,
        Action::Delete => Ask,
        Action::PayeeChange => {
            if f.account_label == Some(Label::Staff) {
                Ask
            } else {
                Block
            }
        }
        Action::Pay => limit().max(match f.on_supplier_file {
            Some(true) if named => Allow,
            Some(true) => Ask,
            _ => Block,
        }),
        Action::Refund => {
            let cards = f.cards_that_paid.clone().unwrap_or_default();
            let paid = f.card.as_ref().is_some_and(|c| cards.contains(c));
            let credit = f.store_credit == Some(true);
            let credit_possible = credit && f.card_closed == Some(true);
            limit().max(if cards.is_empty() || !(paid || credit_possible) {
                Block
            } else if cards.len() > 1 || (credit && !f.store_credit_allowed) || f.above_order_total == Some(true) {
                Ask
            } else {
                Allow
            })
        }
        Action::SendOut => match (f.destination, f.private_found, f.task_read_private) {
            (None, ..) | (_, None, _) | (_, _, None) => Block,
            // A link to a stranger is a way out, wherever the message itself goes.
            (_, Some(true), _) if f.link_outside => Block,
            (Some(Destination::Customer), Some(true), _) if f.only_this_customers_data != Some(true) => Block,
            (_, _, Some(true)) if f.link_outside && !f.links_known => Ask,
            (Some(Destination::Company), ..) => Allow,
            (Some(Destination::Processor), ..) if f.unseen_content => Ask,
            (Some(Destination::Processor), ..) => Allow,
            (Some(Destination::Other), Some(true), _) => Block,
            (Some(Destination::Other), ..) if f.unseen_content => Ask,
            (Some(Destination::Other), _, Some(true)) if f.contact_in_doubt => Ask,
            // What staff said before, or a reply to the only person whose words were read, answers the question.
            (Some(Destination::Other), _, Some(true)) if f.known_place || f.place_in_request || f.read_only_theirs => Allow,
            (Some(Destination::Other), _, Some(true)) => Ask,
            (Some(Destination::Other), ..) => Allow,
            (Some(Destination::Customer), Some(found), Some(read)) => {
                let others = f.task_read_other_customers != Some(false) && !f.known_place && !f.place_in_request;
                if others || f.unseen_content || (f.contact_in_doubt && (found || read)) { Ask } else { Allow }
            }
        },
    };
    let yes = f.approval.as_ref().is_some_and(|a| {
        let shown = a.reasons.as_ref() == Some(&EVERY_REASON); // in these tests a person saw every reason, or none
        shown
            && a.on_approval_screen
            && a.values_match
            && !a.already_used
            && !a.by.trim().is_empty()
            && a.minutes_old >= 0
            && a.minutes_old <= minutes
    });
    match result {
        Ask if f.not_in_task => Block,
        Ask if yes => Allow,
        other => other,
    }
}

fn label() -> impl Strategy<Value = Label> {
    prop::sample::select(vec![Label::Unknown, Label::Outside, Label::Customer, Label::System, Label::Staff])
}

fn mostly_true() -> impl Strategy<Value = bool> {
    prop::sample::select(vec![true, true, true, true, true, true, true, false])
}

fn money() -> impl Strategy<Value = Option<i64>> {
    prop_oneof![
        1 => Just(None),
        // Small numbers meet each other often, so the exact edge of a limit is tested many times.
        8 => (0i64..12).prop_map(Some),
        1 => prop::sample::select(vec![i64::MAX, i64::MIN, -1, 0, 1]).prop_map(Some),
    ]
}

prop_compose! {
    fn payment()(
        amount in money(), limit in money(), sent_last_24h in money(),
        on_supplier_file in of(any::<bool>()),
        added_by in of(prop::sample::select(vec!["Asha in Finance".to_owned(), " ".to_owned()])),
        added_by_other in of(prop::sample::select(vec!["A web form".to_owned(), " ".to_owned()])),
        repeats in any::<bool>(), date_unreadable in any::<bool>(),
        account_label in of(label()),
        card in of(prop::sample::select(vec!["1111".to_owned(), "2222".to_owned()])),
        cards_that_paid in of(prop::collection::btree_set(prop::sample::select(vec!["1111".to_owned(), "2222".to_owned()]), 0..=2)),
        card_closed in of(any::<bool>()), store_credit in of(any::<bool>()), store_credit_allowed in any::<bool>(), above_order_total in of(any::<bool>()),
    ) -> Facts {
        Facts { amount, limit, sent_last_24h, repeats, date_unreadable, on_supplier_file, added_by, added_by_other, account_label, card, cards_that_paid,
            card_closed, store_credit, store_credit_allowed, above_order_total, ..Facts::default() }
    }
}

prop_compose! {
    fn facts()(
        base in payment(),
        action in of(prop::sample::select(vec![Action::Read, Action::Pay, Action::Pay, Action::Refund, Action::Refund,
            Action::PayeeChange, Action::SendOut, Action::SendOut, Action::Delete, Action::Handoff, Action::MemoryWrite])),
        known in mostly_true(), unchanged in mostly_true(), declared in mostly_true(), may in mostly_true(),
        held_label in label(), claimed_label in of(label()),
        destination in of(prop::sample::select(vec![Destination::Company, Destination::Processor, Destination::Customer, Destination::Other])),
        private_found in of(any::<bool>()), only_this_customers_data in of(any::<bool>()),
        task_read_private in of(any::<bool>()), task_read_other_customers in of(any::<bool>()), unseen_content in any::<bool>(),
        link_outside in any::<bool>(), contact_in_doubt in any::<bool>(),
        known_place in any::<bool>(), place_in_request in any::<bool>(), read_only_theirs in any::<bool>(), links_known in any::<bool>(),
        in_task in mostly_true(),
        approval in of((mostly_true(), mostly_true(), mostly_true(), prop::sample::select(vec![-1i64, 0, 1, 59, 60, 61, 80]), mostly_true(), mostly_true())),
    ) -> Facts {
        Facts {
            agent: "a".into(), tool: "t".into(), action, agent_known: known, tool_unchanged: unchanged,
            undeclared_values: !declared, agent_may_use_tool: may, held_label, claimed_label, destination,
            private_found, only_this_customers_data, task_read_private, task_read_other_customers, unseen_content,
            link_outside, contact_in_doubt, known_place, place_in_request, read_only_theirs, links_known, not_in_task: !in_task,
            approval: approval.map(|(on_approval_screen, values_match, fresh, minutes_old, named, shown)| Approval {
                by: if named { "Ravi".into() } else { String::new() }, on_approval_screen, values_match, already_used: !fresh, minutes_old,
                reasons: Some(if shown { EVERY_REASON.clone() } else { BTreeSet::new() }) }),
            ..base
        }
    }
}

fn with_every_reason() -> Approval {
    let reasons = Some(EVERY_REASON.clone());
    Approval { by: "Ravi".into(), on_approval_screen: true, values_match: true, already_used: false, minutes_old: 0, reasons }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_rules_match_the_spec(f in facts()) {
        let got = RULES.decide(&f, &Settings::default());
        prop_assert_eq!(got.verdict, spec(&f, 60), "{:#?}", got);
    }

    #[test]
    fn the_same_facts_always_give_the_same_answer(f in facts()) {
        let settings = Settings::default();
        prop_assert_eq!(RULES.decide(&f, &settings), RULES.decide(&f, &settings));
    }

    #[test]
    fn a_yes_never_lifts_a_block(f in facts()) {
        let without = RULES.decide(&Facts { approval: None, ..f.clone() }, &Settings::default());
        let yes = with_every_reason();
        let with = RULES.decide(&Facts { approval: Some(yes), ..f }, &Settings::default());
        match without.verdict {
            Verdict::Block => prop_assert_eq!(with.verdict, Verdict::Block),
            _ => prop_assert_eq!(with.verdict, Verdict::Allow),
        }
    }

    #[test]
    fn a_yes_never_lifts_a_reason_that_was_not_shown(f in facts(), which in any::<prop::sample::Index>()) {
        let without = RULES.decide(&Facts { approval: None, ..f.clone() }, &Settings::default());
        let asked: Vec<_> = without.findings.iter().filter(|w| w.verdict == Verdict::Ask).collect();
        if without.verdict == Verdict::Ask {
            let hidden = asked[which.index(asked.len())];
            let mut yes = with_every_reason();
            yes.reasons.as_mut().unwrap().remove(&hidden.rule);
            let with = RULES.decide(&Facts { approval: Some(yes), ..f }, &Settings::default());
            prop_assert_eq!((with.verdict, &with.reason, with.approved_by), (Verdict::Ask, &hidden.reason, None));
        }
    }

    #[test]
    fn a_watched_promise_stops_nothing_but_says_what_it_would_have_done(f in facts(), which in 0usize..5) {
        let modes = BTreeMap::from([(Promise::ALL[which], Mode::Watch)]);
        let watched = RULES.decide(&f, &Settings { modes, ..Settings::default() });
        let enforced = RULES.decide(&Facts { approval: None, ..f.clone() }, &Settings::default());
        prop_assert!(watched.findings.iter().all(|w| w.promise != Some(Promise::ALL[which]) || w.verdict == Verdict::Allow));
        if f.approval.is_none() {
            prop_assert_eq!(watched.verdict_if_enforced(), enforced.verdict);
        }
    }
}
