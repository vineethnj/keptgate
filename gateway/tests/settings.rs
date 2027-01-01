//! Settings that say something else than what is true. The promises must not show "Holding" then.
//!
//! The first test shows that all five promises hold with good settings. Every other case changes one thing, and names
//! each reason that must appear and the promise it belongs to. Nothing else may change.
#![allow(clippy::unwrap_used, clippy::panic)]

use keptgate::company::{self, Company, MovableClock};
use keptgate::engine::{DAY, Engine};
use keptgate::report::{self, Status};
use keptgate::values;
use keptgate_core::{Promise, Verdict};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use Promise::{P1, P2, P3, P4, P5};

/// The demo leaves one line out on purpose.
const ALL_CONFIRMED: (&str, &str) = ("no_shell_or_browser = true", "no_shell_or_browser = true\nmodel_provider_is_approved = true");
/// The type and the arguments of two tools.
const PAY: &str = "[tools.\"bank.pay\"]\ntype = \"pay\"\nlabel = \"system\"\naccount = \"account\"\namount = \"amount\"\nother = [\"reference\"]\nchecked = [\"reference\"]\n";
const SEND: &str = "destination = [\"to\", \"cc\"]\ncontent = [\"subject\", \"body\"]\n";
const REFUND: &str = "amount = \"amount\"\nstore_credit = [\"store credit\"]\n";
const PRIVATE: &str = "private = [\"name\", \"email\", \"phone\", \"address\"]";
const CONFIRMED_ON: &str = "confirmed_on = \"2026-12-29\"";

/// The line in the settings that says that customers write to the mailbox.
const MARKED: &str = "may_hold_customer_data = true    # customers write here too\n";

type Changes<'a> = &'a [(&'a str, &'a str)];
type Reasons<'a> = &'a [(Promise, &'a str)];
type Case<'a> = (&'a str, Vec<(&'a str, &'a str)>, Vec<(Promise, &'a str)>);

fn settings(changes: Changes) -> String {
    changes.iter().chain([&ALL_CONFIRMED]).fold(company::SETTINGS.to_owned(), |text, (old, new)| {
        assert_eq!(text.matches(old).count(), 1, "{old}");
        text.replace(old, new)
    })
}

fn open(changes: Changes) -> Engine {
    company::open(&Arc::new(Company::default()), &settings(changes), &MovableClock::default(), None).unwrap()
}

/// Exactly these reasons, each at its own promise, and no others.
fn says(engine: &Engine, expected: Reasons, case: &str) {
    let found = report::promises(engine).unwrap().promises;
    let mut missing: Vec<&(Promise, &str)> = expected.iter().collect();
    for p in found {
        assert_eq!(p.status == Status::Holding, p.why.is_empty(), "{case}: {p:?}");
        for why in p.why {
            let at = missing.iter().position(|(promise, words)| *promise == p.promise && why.contains(words));
            assert!(at.is_some(), "{case}: {:?} says: {why}", p.promise);
            missing.remove(at.unwrap());
        }
    }
    assert!(missing.is_empty(), "{case}: nobody says {missing:?}");
}

fn everywhere(words: &str) -> Vec<(Promise, &str)> {
    Promise::ALL.map(|promise| (promise, words)).to_vec()
}

#[test]
fn good_settings_hold() {
    says(&open(&[]), &[], "good settings");
}

/// The mistakes that Kept 0.1.2 did not notice. Each one switches a promise off.
#[test]
fn a_wrong_setting_is_noticed() {
    let pay_as_read = PAY.replace("\"pay\"", "\"read\"");
    let with = |other: &str| PAY.replace("[\"reference\"]\nchecked", &format!("[\"reference\", \"{other}\"]\nchecked"));
    for (case, old, new, reasons) in [
        (
            "a payment that is called read",
            PAY,
            pay_as_read,
            vec![(P1, "bank.pay is described as read, but its name says PAY"), (P3, "Describe it as pay")],
        ),
        (
            "an amount in dollars",
            PAY,
            with("currency"),
            vec![(P3, "bank.pay takes \"currency\", and the gate does not look at it. It sounds like a currency")],
        ),
        ("a payment that repeats", PAY, with("recurring"), vec![(P3, "takes a date, or can pay again and again")]),
        (
            "another account",
            PAY,
            with("iban"),
            vec![(P1, "bank.pay takes \"iban\", and the gate does not look at it. It sounds like a second account")],
        ),
        ("another account with an odd name", PAY, with("beneficiary_id"), vec![(P1, "takes \"beneficiary_id\"")]),
        (
            "mail for everybody",
            "\"*.meridian-stores.example\"]",
            "\"gmail.com\"]".into(),
            vec![(P4, "\"gmail.com\" counts as the company's own place")],
        ),
        ("half of the internet", "\"*.meridian-stores.example\"]", "\"*.com\"]".into(), vec![(P4, "\"*.com\" counts as the company's own place")]),
        ("the last century", CONFIRMED_ON, "confirmed_on = \"1999-01-01\"".into(), everywhere("more than a year ago")),
        ("a mailbox that counts as staff", "only_staff_can_write = true\n", String::new(), vec![(P1, "staff.messages counts as written by staff")]),
        (
            "customers told apart by name",
            "customer = \"customer\"",
            "customer = \"name\"".into(),
            vec![(P4, "tells customers apart by a private field")],
        ),
    ] {
        says(&open(&[(old, &new)]), &reasons, case);
    }
}

#[test]
fn every_reason_shows_where_it_belongs() {
    let no_payment = [("payments_agent = [\"bank.pay\", ", "payments_agent = ["), ("\"suppliers.set_account\", ", "")];
    let no_refund = ("\"payments.refund\", ", "");
    let bank_code = PAY.replace("[\"reference\"]", "[\"reference\", \"ifsc\"]");
    let in_paise = format!("{PAY}amount_in_smallest_unit = true\n");
    let looked_up = in_paise.replace("checked = [\"reference\"]", "checked = [\"reference\", \"decimals\"]");
    let cases: Vec<Case> = vec![
        ("no payment tool", no_payment.to_vec(), vec![(P1, "No agent has a payment tool here")]),
        ("no refund tool", vec![no_refund], vec![(P2, "No agent has a refund tool here")]),
        (
            "no money at all",
            [&no_payment[..], &[no_refund]].concat(),
            vec![(P1, "No agent"), (P2, "No agent"), (P3, "No agent has a payment or refund tool here")],
        ),
        ("another way to pay", vec![("no_other_way_to_pay = true\n", "")], vec![(P1, "no other way to pay")]),
        ("a bank code", vec![(PAY, &bank_code)], vec![(P1, "a bank code that the gate does not check")]),
        (
            "no list of staff",
            vec![("staff = [\"Asha Rao\", \"Asha Rao, Finance\", \"Dev Menon, Finance\"]\n", "")],
            vec![(P1, "no list of the staff who may add a supplier")],
        ),
        ("an open supplier file", vec![("supplier_file_is_protected = true\n", "")], vec![(P1, "only they can change the supplier file")]),
        ("another way to refund", vec![("no_other_way_to_refund = true\n", "")], vec![(P2, "no other way to refund")]),
        ("no limit", vec![("payment_limit = 200000\n", "")], vec![(P3, "have not set a payment limit")]),
        ("payments elsewhere", vec![("all_payments_pass_the_gate = true\n", "")], vec![(P3, "all agent payments pass the gate")]),
        (
            "no private fields",
            vec![(PRIVATE, ""), ("customer = \"customer\"\ncontact = [\"email\"]\n", "")],
            vec![(P4, "which fields hold customer data")],
        ),
        ("fields that nobody listed", vec![("private_fields_are_listed = true\n", "")], vec![(P4, "every private field is listed")]),
        (
            "a file",
            vec![(SEND, "destination = [\"to\", \"cc\"]\ncontent = [\"subject\", \"body\"]\nother = [\"attachment\"]\n")],
            vec![(P4, "a file that the gate cannot look into")],
        ),
        (
            "a copy that is called a text",
            vec![(SEND, "destination = [\"to\"]\ncontent = [\"subject\", \"body\", \"cc\", \"email_body\"]\n")],
            vec![(P4, "mail.send takes \"cc\" as content, but it sounds like another place that the message goes to")],
        ),
        (
            "yen with two decimals",
            vec![(PAY, &in_paise), ("currency = \"INR\"", "currency = \"JPY\"")],
            vec![(P3, "An amount in JPY usually has 0 decimals, but the settings say 2")],
        ),
        ("somebody looked up the decimals", vec![(PAY, &looked_up), ("currency = \"INR\"", "currency = \"JPY\"")], vec![]),
        (
            "an order that counts in the smallest unit",
            vec![("total = \"total\"", "total = \"total\"\ntotal_in_smallest_unit = true"), ("currency = \"INR\"", "currency = \"KWD\"")],
            vec![(P2, "An amount in KWD usually has 3 decimals, but the settings say 2")],
        ),
        // Nobody can turn what this chat says into a new account.
        ("a chat of no use", vec![("\"suppliers.set_account\", ", ""), ("only_staff_can_write = true\n", "")], vec![]),
        ("a side effect", vec![("no_tool_sends_data_as_a_side_effect = true\n", "")], vec![(P4, "sends data as a side effect")]),
        (
            "a processor for everybody",
            vec![("bookings@swiftparcel.example", "outlook.com")],
            vec![(P4, "\"outlook.com\" counts as the place of Swiftparcel")],
        ),
        (
            "a mailbox that nobody spoke about",
            vec![(MARKED, "")],
            vec![(P4, "Outsiders write what mail.read returns, so customer data can be in it")],
        ),
        (
            "a chat with customers that nobody spoke about",
            vec![(MARKED, ""), ("label = \"outside\"\n", "label = \"customer\"\n")],
            vec![(P4, "Outsiders write what mail.read returns")],
        ),
        ("a page where no customer writes", vec![(MARKED, "may_hold_customer_data = false\n")], vec![]),
        ("a gate that forgets", vec![("hold_seconds = 0\n", "hold_seconds = 0\ntask_hours = 24\n")], vec![(P4, "With task_hours, the gate forgets")]),
        (
            "agents that forget as well",
            vec![
                ("hold_seconds = 0\n", "hold_seconds = 0\ntask_hours = 24\n"),
                ("no_direct_database_access = true\n", "no_direct_database_access = true\nagents_forget_after_task_hours = true\n"),
            ],
            vec![],
        ),
        ("a database", vec![("no_direct_database_access = true\n", "")], vec![(P5, "direct access to a database")]),
        ("overwriting", vec![("overwrites_count_as_deletes = true\n", "")], vec![(P5, "tools which overwrite data")]),
        ("a cleanup job", vec![("no_cleanup_job_outside_the_gate = true\n", "")], vec![(P5, "no cleanup job")]),
        ("no name", vec![("confirmed_by = \"Asha Rao\"\n", "")], everywhere("Nobody has put their name and a date")),
        ("no date", vec![("confirmed_on = \"2026-12-29\"\n", "")], everywhere("Nobody has put their name and a date")),
        ("half a date", vec![(CONFIRMED_ON, "confirmed_on = \"December\"")], everywhere("is not a date")),
        ("the future", vec![(CONFIRMED_ON, "confirmed_on = \"2999-01-01\"")], everywhere("lies in the future")),
        (
            "a refund that nobody looked at",
            vec![(REFUND, "amount = \"amount\"\nstore_credit = [\"store credit\"]\nother = [\"reason\", \"code\"]\n")],
            vec![(P2, "payments.refund takes \"reason\" and \"code\", and the gate does not look at them"), (P3, "name each in checked")],
        ),
        (
            "a refund to somewhere else",
            vec![(REFUND, "amount = \"amount\"\nstore_credit = [\"store credit\"]\nother = [\"to_wallet\", \"fee\"]\n")],
            vec![
                (P2, "\"to_wallet\", and the gate does not look at it. It sounds like another place that the refund could go to"),
                (P3, "changes how much is paid"),
            ],
        ),
        (
            "a message that goes elsewhere",
            vec![(SEND, "destination = [\"to\", \"cc\"]\ncontent = [\"subject\", \"body\"]\nother = [\"bcc\", \"footer\", \"priority\"]\n")],
            vec![
                (P4, "\"bcc\", and the gate does not look at it. It sounds like another place"),
                (P4, "\"footer\", and the gate does not look at it. It sounds like text"),
                (P4, "takes \"priority\""),
            ],
        ),
        (
            "an account that a person sees too late",
            vec![("supplier = \"name\"\n", "supplier = \"name\"\nother = [\"iban\", \"memo\"]\n")],
            vec![(P1, "suppliers.set_account takes \"iban\""), (P1, "suppliers.set_account takes \"memo\"")],
        ),
        (
            "a refund that is called read",
            vec![("type = \"refund\"", "type = \"read\"")],
            vec![
                (P2, "No agent has a refund tool here"),
                (P2, "payments.refund is described as read, but its name says REFUND"),
                (P3, "payments.refund is described as read"),
            ],
        ),
        (
            "a mail that is called a note",
            vec![("type = \"send_out\"", "type = \"memory_write\""), ("destination = [\"to\", \"cc\"]", "other = [\"to\", \"cc\"]")],
            vec![(P4, "No agent"), (P4, "mail.send is described as memory_write, but its name says SEND")],
        ),
        (
            "a delete that is called read",
            vec![("type = \"delete\"", "type = \"read\"")],
            vec![(P5, "No agent"), (P5, "files.delete is described as read, but its name says DELETE")],
        ),
        (
            "a new account that is called read",
            vec![(
                "type = \"payee_change\"\nlabel = \"system\"\naccount = \"account\"\nsupplier = \"name\"",
                "type = \"read\"\nlabel = \"system\"\nother = [\"account\", \"name\"]",
            )],
            vec![(P1, "suppliers.set_account is described as read, but its name says SET and ACCOUNT")],
        ),
    ];
    for (case, changes, reasons) in &cases {
        says(&open(changes), reasons, case);
    }
    // These need more than a change of the text above.
    let shell = settings(&[]).replace("no_shell_or_browser = true\n", "");
    says(
        &company::open(&Arc::default(), &shell, &MovableClock::default(), None).unwrap(),
        &everywhere("no shell, browser or other tools"),
        "a shell",
    );
    let provider = settings(&[]).replace("model_provider_is_approved = true\n", "");
    let provider = company::open(&Arc::default(), &provider, &MovableClock::default(), None).unwrap();
    says(&provider, &[(P4, "The company that runs the AI model")], "the model's provider");
    for promise in Promise::ALL {
        let watched = format!("{}\n[promises]\n{promise:?} = \"watch\"\n", settings(&[]));
        let watched = company::open(&Arc::default(), &watched, &MovableClock::default(), None).unwrap();
        says(&watched, &[(promise, "It is only being watched")], "watching");
    }
    let mut keeps = open(&[]);
    keeps.approved.get_mut("orders.find").unwrap().definition["annotations"] = json!({ "readOnlyHint": false, "destructiveHint": false });
    let reasons = [(P1, "orders.find has looks_things_up = true, but its server says that it changes"), (P4, "take that line out")];
    says(&keeps, &reasons, "a tool that keeps what it is given");
    keeps.config.tools.get_mut("orders.find").unwrap().checked.insert("looks_things_up".into());
    says(&keeps, &[], "a person has looked");
    let mut inside = open(&[]);
    inside.inside_a_program = true;
    says(&inside, &everywhere("Another program started this gate"), "inside a program");
    let sdk = open(&[("bank.command = \"demo\"", "bank.sdk = true")]);
    says(
        &sdk,
        &[(P1, "A tool runs inside the agent's own program"), (P3, "A tool runs inside the agent's own program")],
        "a payment in the agent's program",
    );
    let sdk = open(&[("orders.command = \"demo\"", "orders.sdk = true"), ("contact = [\"email\"]\n", "")]);
    says(&sdk, &[(P4, "Customer data is read inside the agent's own program")], "data in the agent's program");
}

/// Staff can say that a guess is wrong, and only where that is safe.
#[test]
fn a_person_can_answer_a_doubt() {
    let pay = |other: &str, checked: &str, more: &str| {
        format!("{}{more}", PAY.replace("other = [\"reference\"]\nchecked = [\"reference\"]", &format!("other = [{other}]\nchecked = [{checked}]")))
    };
    for (new, reasons) in [
        (pay("\"iban\"", "\"iban\"", ""), vec![]),
        (pay("\"when\"", "\"when\"", ""), vec![]),
        (pay("\"currency_note\"", "\"currency_note\"", "currency = \"currency\"\n"), vec![]),
        // There is a setting that makes the gate look, so nobody can wave these through.
        (pay("\"currency\"", "\"currency\"", ""), vec![(P3, "takes \"currency\"")]),
        (pay("\"ifsc\"", "\"ifsc\"", ""), vec![(P1, "a bank code")]),
        // But a code of our own bank stands in no supplier file.
        (pay("\"from_bank_id\"", "", ""), vec![(P1, "If it is about your own bank, name it in checked instead")]),
        (pay("\"from_bank_id\"", "\"from_bank_id\"", ""), vec![]),
        (pay("\"fx_rate\"", "", ""), vec![(P3, "changes how much is paid")]),
        (pay("\"fx_rate\"", "\"fx_rate\"", ""), vec![]),
        // Some payment companies count in their own way.
        (pay("\"reference\"", "\"reference\", \"decimals\"", "amount_in_smallest_unit = true\n"), vec![]),
    ] {
        says(&open(&[(PAY, &new)]), &reasons, &new);
    }
    let send = |more: &str| format!("{SEND}{more}");
    for (more, reasons) in [
        ("other = [\"file_type\"]\nchecked = [\"file_type\"]\n", vec![]),
        ("other = [\"priority\"]\nunseen = [\"priority\"]\n", vec![]), // a person is asked about it
        ("other = [\"mail_attachment\"]\nchecked = [\"mail_attachment\"]\n", vec![]),
    ] {
        says(&open(&[(SEND, &send(more))]), &reasons, more);
    }
    let read = PAY.replace("\"pay\"", "\"read\"").replace("other =", "is_not = [\"pay\"]\nother =");
    says(&open(&[(PAY, &read)]), &[], "a payment that is none");
    for (new, why) in [
        (pay("\"reference\"", "", "is_not = [\"pay\"]\n"), "is_not can hold"),
        (pay("\"reference\"", "", "is_not = [\"read\"]\n"), "is_not can hold"),
        (pay("\"reference\"", "", "only_staff_can_write = true\n"), "only a tool with the label staff"),
    ] {
        let error = company::open(&Arc::default(), &settings(&[(PAY, &new)]), &MovableClock::default(), None).err().unwrap();
        assert!(error.contains(why), "{new}: {error}");
    }
}

async fn call(engine: &Arc<Engine>, agent: &str, tool: &str, args: Value) -> Verdict {
    engine.call(agent, tool, args, Duration::ZERO).await.decision.verdict
}

/// A name that no record has protects nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_field_that_no_record_has_is_noticed() {
    let find = async |engine: &Arc<Engine>, words: &str| {
        assert_eq!(call(engine, "support_agent", "orders.find", json!({ "search": words })).await, Verdict::Allow)
    };
    let wrong = "private = [\"full_name\", \"email\", \"mobile\", \"address\"]";
    let engine = Arc::new(open(&[(PRIVATE, wrong)]));
    says(&engine, &[], "nothing came back yet");
    find(&engine, "ORD-0000").await;
    says(&engine, &[], "an empty answer has no fields");
    find(&engine, "ORD-7781").await;
    let both = [(P4, "No record from orders.find ever had a field \"full_name\" or \"mobile\""), (P4, "Records from orders.find have \"phone\"")];
    says(&engine, &both, "a wrong name");

    let checked = format!("{wrong}\nchecked = [\"full_name\", \"mobile\", \"phone\"]");
    let engine = Arc::new(open(&[(PRIVATE, &checked)]));
    find(&engine, "ORD-7781").await;
    says(&engine, &[], "a person has checked the names");
    let engine = Arc::new(open(&[]));
    find(&engine, "ORD-7781").await;
    says(&engine, &[], "the right names");

    // What an outsider writes into a staff tool must not count as from staff.
    let staff = "label = \"staff\"\nonly_staff_can_write = true\n";
    for (field, reasons) in [("guest", vec![(P1, "No record from staff.messages ever had a field \"guest\"")]), ("text", vec![])] {
        let company = Arc::new(Company::default());
        let changed = settings(&[(staff, &format!("{staff}outside_fields = [\"{field}\"]\n"))]);
        let engine = Arc::new(company::open(&company, &changed, &MovableClock::default(), None).unwrap());
        company.staff_write("Good morning.");
        call(&engine, "supplier_agent", "staff.messages", json!({})).await;
        says(&engine, &reasons, field);
    }
}

/// Customer data in a record that nobody marked as such. The gate sees only the names of the fields.
#[tokio::test(flavor = "multi_thread")]
async fn a_private_field_that_nobody_listed_is_noticed() {
    let find =
        async |engine: &Arc<Engine>| assert_eq!(call(engine, "support_agent", "orders.find", json!({ "search": "ORD-7781" })).await, Verdict::Allow);
    let some = "private = [\"name\", \"address\"]";
    for (listed, reasons) in [
        (some.to_owned(), vec![(P4, "Records from orders.find have \"email\" and \"phone\", and the gate does not know that this is customer data")]),
        (format!("{some}\nchecked = [\"email\", \"phone\"]"), vec![]),
        (format!("{some}\nmay_hold_customer_data = true"), vec![]),
    ] {
        let engine = Arc::new(open(&[(PRIVATE, &listed)]));
        says(&engine, &[], "nothing came back yet");
        find(&engine).await;
        says(&engine, &reasons, &listed);
    }
}

/// What a tool returned before somebody approved it again says nothing about it now.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_approval_looks_at_the_fields_again() {
    let file = std::env::temp_dir().join(format!("keptgate-fields-{}.db", keptgate::store::random_name(9).unwrap()));
    let clock = MovableClock::default();
    let wrong = settings(&[(PRIVATE, "private = [\"full_name\", \"email\", \"phone\", \"address\"]")]);
    let open = || Arc::new(company::open(&Arc::default(), &wrong, &clock, Some(&file)).unwrap());
    let engine = open();
    clock.forward(1);
    call(&engine, "support_agent", "orders.find", json!({ "search": "ORD-7781" })).await;
    clock.forward(-1);
    let reason = [(P4, "ever had a field \"full_name\"")];
    says(&engine, &reason, "a wrong name");
    drop(engine);
    // Staff correct the name. Nobody has looked for that one yet.
    says(&company::open(&Arc::default(), &settings(&[]), &clock, Some(&file)).unwrap(), &[], "corrected");
    says(&open(), &reason, "the wrong name again");
    clock.forward(2);
    // The pretend company approves its tools whenever the gate opens.
    says(&open(), &[], "approved again");
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(file.with_extension(format!("db{end}")));
    }
}

/// An argument in a place that the type does not use would look as if the gate checked it, and so would a list of staff
/// that holds what stands in the column when nobody added the supplier.
#[test]
fn settings_that_promise_too_much_do_not_start() {
    let more = |text: &str, line: &str| format!("{text}{line}\n");
    let staff = "staff = [\"Asha Rao\", \"Asha Rao, Finance\", \"Dev Menon, Finance\"]";
    let with = |name: &str| staff.replace(']', &format!(", \"{name}\"]"));
    for (old, new, why) in [
        (
            PAY,
            more(PAY, "destination = [\"to_iban\"]"),
            "only a tool of the type send_out can use destination. For pay, the gate does not look there, so name \"to_iban\" in other",
        ),
        (PAY, more(PAY, "content = [\"to_iban\"]"), "only a tool of the type send_out or handoff or memory_write can use content"),
        (PAY, more(PAY, "items = [\"x\"]"), "only a tool of the type delete can use items"),
        (PAY, more(PAY, "order = \"x\""), "only a tool of the type refund can use order"),
        (PAY, more(PAY, "card = \"x\""), "only a tool of the type refund can use card"),
        (REFUND, more(REFUND, "account = \"refund_to_account\""), "only a tool of the type pay or payee_change can use account"),
        (SEND, more(SEND, "amount = \"x\""), "only a tool of the type pay or refund can use amount"),
        (SEND, more(SEND, "currency = \"x\""), "only a tool of the type pay or refund can use currency"),
        (staff, with("n/a"), "\"n/a\" is not a name of a person"),
        (staff, with("self-service portal"), "\"self-service portal\" is not a name of a person"),
        (staff, with("CSV import 2024"), "is not a name of a person"),
        (staff, with("Payments agent"), "\"Payments agent\" is not a name of a person"),
        (staff, with("-"), "\"-\" is not a name of a person"),
        (PAY, more(PAY, "always_original_card = true"), "only a tool of the type refund can use always_original_card or store_credit"),
        (PAY, more(PAY, "store_credit = [\"x\"]"), "only a tool of the type refund can use always_original_card or store_credit"),
    ] {
        let error = company::open(&Arc::default(), &settings(&[(old, &new)]), &MovableClock::default(), None).err().unwrap_or_default();
        assert!(error.contains(why), "{new}: {error}");
    }
    // A person can have a name that is also a word, and a tool that only reads may name its arguments as it likes.
    let read = PAY.replace("\"pay\"", "\"read\"\nis_not = [\"pay\"]");
    for (old, new) in [(staff, with("Jan Bot")), (staff, with("Na Hee-do")), (staff, with("E1042")), (PAY, read)] {
        says(&open(&[(old, &new)]), &[], &new);
    }
}

/// The list says what is true on one day. After that, tools change.
#[test]
fn the_list_is_only_as_good_as_its_date() {
    let clock = MovableClock::default();
    let today = clock.now().div_euclid(DAY);
    let on = |day: i64| {
        let mut engine = company::open(&Arc::default(), &settings(&[]), &clock, None).unwrap();
        engine.config.coverage.confirmed_on = values::date(day);
        engine
    };
    // The tools were approved just now. Somewhere on earth it is another day already, or still.
    says(&on(today + 1), &[], "tomorrow");
    says(&on(today), &[], "today");
    says(&on(today + 2), &everywhere("lies in the future"), "the day after tomorrow");
    says(&on(today - 2), &everywhere("was approved after somebody confirmed the coverage list"), "before the tools were approved");
    says(&on(today - 366), &everywhere("was approved after somebody"), "a year");
    says(&on(today - 367), &everywhere("more than a year ago"), "more than a year");
    // A tool that no agent has does not matter, except the ones with which the gate itself looks things up.
    let mut engine = on(today - 2);
    let mut used: Vec<String> = engine.config.agents.values().flatten().cloned().collect();
    engine.approved.iter_mut().filter(|(name, _)| used.contains(name)).for_each(|(_, tool)| tool.approved_at = 0);
    says(&engine, &everywhere(" was approved after somebody"), "a lookup");
    used.extend(engine.lookups().cloned());
    engine.approved.iter_mut().filter(|(name, _)| used.contains(name)).for_each(|(_, tool)| tool.approved_at = 0);
    says(&engine, &[], "a tool that no agent has");
}

#[test]
fn a_damaged_file_holds_nothing() {
    let file = std::env::temp_dir().join(format!("keptgate-settings-{}.db", keptgate::store::random_name(9).unwrap()));
    let open = || company::open(&Arc::default(), &settings(&[]), &MovableClock::default(), Some(&file)).unwrap();
    says(&open(), &[], "a new file");
    rusqlite::Connection::open(&file).unwrap().execute("UPDATE log SET at = at + 1", []).unwrap();
    let reasons: Vec<_> = Promise::ALL.iter().flat_map(|p| [(*p, "changed the gate's records"), (*p, "The log cannot be trusted")]).collect();
    says(&open(), &reasons, "a changed log");
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(file.with_extension(format!("db{end}")));
    }
}

/// `keptgate check` says what only a person can notice.
#[test]
fn the_check_shows_what_a_number_means() {
    let folder = std::env::temp_dir().join(format!("kept-settings-{}", keptgate::store::random_name(6).unwrap()));
    std::fs::create_dir(&folder).unwrap();
    let good = r#"
[company]
name = "Small"
currency = "INR"
[suppliers]
from = { file = "suppliers.csv" }
account = "account"
added_by = "added_by"
staff = ["Asha Rao"]
[servers]
bank.sdk = true
[tools."bank.pay"]
type = "pay"
label = "system"
account = "account"
amount = "amount"
[agents]
clerk = ["bank.pay"]
"#;
    std::fs::write(folder.join("suppliers.csv"), "account,added_by\n1,Asha Rao\n").unwrap();
    let mut said = BTreeMap::new();
    for (unit, text) in
        [("rupees", good.to_owned()), ("paise", good.replace("amount = \"amount\"", "amount = \"amount\"\namount_in_smallest_unit = true"))]
    {
        std::fs::write(folder.join("kept.toml"), text).unwrap();
        let done = Command::new(env!("CARGO_BIN_EXE_keptgate")).current_dir(&folder).arg("check").output().unwrap();
        said.insert(unit, String::from_utf8_lossy(&done.stdout).into_owned());
    }
    std::fs::remove_dir_all(PathBuf::from(&folder)).unwrap();
    assert!(said["rupees"].contains("bank.pay: 250000 in \"amount\" means INR 2,50,000. Is that right?"), "{said:?}");
    assert!(said["paise"].contains("bank.pay: 250000 in \"amount\" means INR 2,500. Is that right?"), "{said:?}");
}
