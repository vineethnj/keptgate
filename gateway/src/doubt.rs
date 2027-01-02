//! Settings that may say something else than the tools do. The gate believes what staff wrote, so one careless line
//! could switch a promise off without a sound. This file looks for such lines and says so in full sentences.
//!
//! No verdict depends on it: it can only take a "Holding" away. It goes by names, so it can be wrong in both
//! directions. Staff answer a wrong guess with `checked` or `is_not`, and that answer stands in the settings.

use crate::config::{Company, Processor, Tool};
use crate::values::plain;
use keptgate_core::{Action, Promise};
use serde_json::Value;

/// The words in a name such as `getPaymentStatus`, `IBANNumber` or `bank-transfer2`, in capital letters.
fn words(name: &str) -> Vec<String> {
    let letters: Vec<char> = name.chars().collect();
    let (mut all, mut word) = (vec![], String::new());
    for (i, c) in letters.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| letters[i]);
        let next_is_small = letters.get(i + 1).is_some_and(|c| c.is_lowercase());
        let starts = before
            .is_some_and(|b| (c.is_uppercase() && (b.is_lowercase() || (b.is_uppercase() && next_is_small))) || c.is_numeric() != b.is_numeric());
        if (starts || !c.is_alphanumeric()) && !word.is_empty() {
            all.push(plain(&std::mem::take(&mut word)));
        }
        if c.is_alphanumeric() {
            word.push(*c);
        }
    }
    all.extend(Some(plain(&word)).filter(|word| !word.is_empty()));
    all
}

/// Does the name hold one of these parts anywhere, or one of these as a word of its own?
fn holds(name: &str, parts: &[&str], whole: &[&str]) -> bool {
    let run_on = plain(name);
    parts.iter().any(|part| run_on.contains(part)) || words(name).iter().any(|word| whole.contains(&word.as_str()))
}

// ---------- Arguments under `other` ----------

/// With another bank or branch code, the same account number can belong to somebody else.
pub fn is_bank_code(path: &str) -> bool {
    const PARTS: [&str; 9] = ["IFSC", "SORTCODE", "ROUTING", "BICCODE", "SWIFT", "BANKCODE", "BRANCHCODE", "BANKID", "BANKNAME"];
    holds(path, &PARTS, &["BIC"])
}

/// Our own bank, or what the transfer costs. No line in the supplier file is about that.
pub fn may_be_our_bank(path: &str) -> bool {
    const WORDS: [&str; 14] =
        ["FROM", "DEBIT", "DEBTOR", "SOURCE", "SENDER", "OUR", "OWN", "ORIGINATOR", "PAYER", "CHARGE", "CHARGES", "FEE", "TYPE", "METHOD"];
    holds(path, &[], &WORDS)
}

/// Can an agent choose a later day with it, or make it happen again and again?
pub fn is_date(path: &str) -> bool {
    const NAMES: [&str; 34] = [
        "DATE",
        "SCHEDUL",
        "RECUR",
        "REPEAT",
        "FREQUENC",
        "INTERVAL",
        "EVERY",
        "STANDING",
        "EXECUTEON",
        "EXECUTEAT",
        "STARTON",
        "STARTAT",
        "PAYON",
        "PAYAT",
        "SENDON",
        "SENDAT",
        "RUNON",
        "RUNAT",
        "WHEN",
        "MONTHLY",
        "WEEKLY",
        "AUTOPAY",
        "EXECUTIONDAY",
        "DUEDAY",
        "DUEON",
        "CRON",
        "RRULE",
        "OCCURRENCE",
        "INSTALMENT",
        "INSTALLMENT",
        "SUBSCRI",
        "DELAY",
        "PERIOD",
        "VALUEDAY",
    ];
    const NO_DATES: [&str; 7] = ["UPDATE", "CANDIDATE", "VALIDATE", "MANDATE", "CONSOLIDATE", "INVOICEDATE", "DATEOFINVOICE"];
    let path = NO_DATES.iter().fold(plain(path), |p, no| p.replace(no, ""));
    ["DUE", "UNTIL"].contains(&path.as_str()) || NAMES.iter().any(|name| path.contains(name))
}

/// Does it stand for something that the gate cannot look into?
pub fn is_file(path: &str) -> bool {
    let path = plain(path).replace("PROFILE", "");
    ["ATTACH", "FILE", "PATH", "DOCUMENTID", "DOCID", "DRIVEID", "EVENTID"].iter().any(|name| path.contains(name))
}

fn is_currency(path: &str) -> bool {
    holds(path, &["CURRENC"], &["CCY", "CUR"])
}

fn is_account(path: &str) -> bool {
    const PARTS: [&str; 9] = ["ACCOUNT", "ACCT", "IBAN", "BENEFICIAR", "PAYEE", "KONTO", "CUENTA", "WALLET", "RECIPIENT"];
    holds(path, &PARTS, &["VPA", "UPI", "ACC", "TO", "PAN", "CARD", "CARDS", "DESTINATION", "RECEIVER", "CREDITOR"])
}

fn is_amount(path: &str) -> bool {
    holds(path, &["AMOUNT", "QUANTIT"], &["AMT", "QTY", "SUM", "TOTAL", "TIP", "FEE", "FEES", "SURCHARGE", "MULTIPLIER", "COUNT", "FX", "RATE"])
}

fn is_place(path: &str) -> bool {
    is_web_address(path) || is_reader(path) || holds(path, &[], &["LINK", "LINKS", "HOST", "DOMAIN"])
}

/// Somebody who gets the message.
fn is_reader(path: &str) -> bool {
    const WHOLE: [&str; 10] = ["TO", "CC", "BCC", "CHANNEL", "CHANNELS", "GUESTS", "ATTENDEES", "INVITEES", "PARTICIPANTS", "RECEIVER"];
    holds(path, &["RECIPIENT", "EMAIL", "ADDRESS", "PHONE"], &WHOLE)
}

/// Does this field say who wrote something?
pub fn is_writer(path: &str) -> bool {
    const PARTS: [&str; 7] = ["SENDER", "REQUESTER", "SUBMITTER", "CREATEDBY", "WRITTENBY", "SENTBY", "POSTEDBY"];
    holds(path, &PARTS, &["FROM", "AUTHOR", "WRITER", "REPORTER"])
}

fn is_web_address(path: &str) -> bool {
    holds(path, &["WEBHOOK", "ENDPOINT", "HREF", "WEBSITE"], &["URL", "URLS", "URI", "URIS"])
}

fn is_text(path: &str) -> bool {
    holds(path, &["MESSAGE", "CONTENT", "SUBJECT", "COMMENT", "DESCRIPTION"], &["BODY", "TEXT", "HTML", "NOTE", "NOTES", "TITLE", "FOOTER", "HEADER"])
}

/// Does a field of a record with this name hold the data of a person?
pub fn is_personal(field: &str) -> bool {
    const PARTS: [&str; 14] = [
        "EMAIL",
        "PHONE",
        "MOBILE",
        "WHATSAPP",
        "STREET",
        "BIRTH",
        "PASSPORT",
        "AADHAAR",
        "FULLNAME",
        "FIRSTNAME",
        "LASTNAME",
        "SURNAME",
        "CUSTOMERNAME",
        "CONTACTNAME",
    ];
    let no_place = holds(field, &[], &["IP", "MAC", "WEB", "WALLET"]);
    // The names stand in a sentence for staff, and the server chose them.
    let simple = field.len() <= 40 && field.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-. ".contains(&b));
    simple && (holds(field, &PARTS, &["DOB", "SSN"]) || (!no_place && holds(field, &[], &["ADDRESS"])))
}

/// Does it say that every record has another one, such as `customer_id`?
pub fn is_a_number(field: &str) -> bool {
    holds(field, &["CUSTOMERID", "CLIENTID", "USERID", "UUID"], &["ID", "NO", "NR", "NUMBER", "CODE", "REF", "KEY"])
        && !holds(field, &["PHONE", "MOBILE", "CONTACT"], &[])
}

/// What stands in the column for who added a supplier if it was nobody. A name of a person can hold one of these
/// words, but never only such words.
pub fn is_nobody(name: &str) -> bool {
    const NOBODY: [&str; 39] = [
        "NONE",
        "NULL",
        "NIL",
        "NA",
        "NOBODY",
        "UNKNOWN",
        "UNDEFINED",
        "EMPTY",
        "BLANK",
        "TBD",
        "SELF",
        "V",
        "SERVICE",
        "PORTAL",
        "FORM",
        "WEB",
        "WEBSITE",
        "ONLINE",
        "IMPORT",
        "IMPORTED",
        "UPLOAD",
        "CSV",
        "SYSTEM",
        "API",
        "BOT",
        "AGENT",
        "AGENTS",
        "AI",
        "AUTO",
        "AUTOMATIC",
        "SYNC",
        "MIGRATION",
        "MIGRATED",
        "LEGACY",
        "SUPPLIER",
        "SUPPLIERS",
        "VENDOR",
        "CUSTOMER",
        "EMAIL",
    ];
    let all: Vec<String> = words(name).into_iter().filter(|word| !word.bytes().all(|b| b.is_ascii_digit())).collect();
    // Some files hold the number of a colleague, such as E1042.
    let (letters, signs) = (name.chars().filter(|c| c.is_alphabetic()).count(), plain(name).chars().count());
    (letters < 2 && signs < 3) || plain(name) == "NA" || (!all.is_empty() && all.iter().all(|word| NOBODY.contains(&word.as_str())))
}

/// Some currencies have no smaller unit, and some have a thousand of them. With the wrong number of decimals, an amount
/// in the smallest unit is read as another one. A few payment companies count in their own way, so staff can answer.
pub fn wrong_decimals(name: &str, tool: &Tool, company: &Company) -> Option<String> {
    let usual = match company.currency.as_str() {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        _ => 2,
    };
    (company.decimals != usual && !tool.checked.contains("decimals")).then(|| {
        let (currency, said) = (&company.currency, company.decimals);
        format!("An amount in {currency} usually has {usual} decimals, but the settings say {said}. If that is wrong, so is the limit. Look up what {name} counts in. Then change decimals in [company], or name \"decimals\" in checked.")
    })
}

/// What an argument could do, and where to name it instead.
struct Guess {
    promise: Promise,
    sounds_like: &'static str,
    /// The setting for it. There is none if the gate can look at only one.
    instead: Option<&'static str>,
    /// Staff can say that it is something else.
    may_be_wrong: bool,
}

/// What this argument sounds like. The gate does nothing with an argument under `other` except pass it on.
fn guess(tool: &Tool, path: &str) -> Option<Guess> {
    let moves_money = matches!(tool.action, Action::Pay | Action::Refund);
    let pays_account = matches!(tool.action, Action::Pay | Action::PayeeChange);
    let is = |promise, sounds_like, instead| Some(Guess { promise, sounds_like, instead, may_be_wrong: true });
    if moves_money && is_currency(path) {
        // There is a setting for this, so nobody needs to wave it through.
        let may_be_wrong = tool.currency.is_some();
        return Some(Guess {
            promise: Promise::P3,
            sounds_like: "a currency, and an amount in another one is another amount",
            instead: Some("currency"),
            may_be_wrong,
        });
    }
    if pays_account && is_account(path) {
        return is(Promise::P1, "a second account, and the gate checks only one", None);
    }
    if tool.action == Action::Refund && is_account(path) {
        return is(Promise::P2, "another place that the refund could go to", None);
    }
    if moves_money && is_amount(path) {
        return is(Promise::P3, "something that changes how much is paid", None);
    }
    if tool.action == Action::SendOut && is_place(path) {
        return is(Promise::P4, "another place that the message goes to", Some("destination"));
    }
    if tool.action == Action::SendOut && is_text(path) {
        return is(Promise::P4, "text that goes out", Some("content"));
    }
    None
}

/// Every argument of this tool that the gate passes on without a look, although nobody has said that this is fine. A
/// tool that always waits for a person is only in here if the person could be shown the wrong account.
pub fn not_looked_at(promise: Promise, name: &str, tool: &Tool) -> Vec<String> {
    let of_type: &[Action] = match promise {
        Promise::P1 => &[Action::Pay, Action::PayeeChange],
        Promise::P2 => &[Action::Refund],
        Promise::P3 => &[Action::Pay, Action::Refund],
        Promise::P4 => &[Action::SendOut],
        Promise::P5 => &[],
    };
    if !of_type.contains(&tool.action) {
        return vec![];
    }
    let (mut why, mut unknown) = (vec![], vec![]);
    for path in tool.other.iter().filter(|path| !tool.unseen.contains(path)) {
        let checked = tool.checked.contains(path);
        let has_its_own_reason = match tool.action {
            Action::Pay if is_bank_code(path) => true,
            Action::Pay | Action::Refund => is_date(path),
            Action::SendOut => is_file(path),
            _ => false,
        };
        match guess(tool, path) {
            Some(g) if !checked || !g.may_be_wrong => {
                if g.promise == promise {
                    let answer = match g.instead {
                        Some(instead) if g.may_be_wrong => format!("Name it in {instead}, or in checked if it is something else."),
                        Some(instead) => format!("Name it in {instead}."),
                        None => "If a person has seen that it is something else, name it in checked. If not, no agent should have this tool.".into(),
                    };
                    why.push(format!("{name} takes \"{path}\", and the gate does not look at it. It sounds like {}. {answer}", g.sounds_like));
                }
            }
            None if !checked && !has_its_own_reason => unknown.push(format!("\"{path}\"")),
            _ => {}
        }
    }
    if !unknown.is_empty() {
        let (it, them) = if unknown.len() == 1 { ("it", "it") } else { ("them", "each") };
        let changes = if promise == Promise::P4 { "send data anywhere" } else { "change who gets the money, how much or when" };
        why.push(format!(
            "{name} takes {}, and the gate does not look at {it}. If a person has seen that this cannot {changes}, name {them} in checked.",
            unknown.join(" and ")
        ));
    }
    // In a text, the gate looks for data and links, and not for one more reader.
    for path in
        tool.content.iter().filter(|path| tool.action == Action::SendOut && is_reader(path) && !is_text(path) && !tool.checked.contains(*path))
    {
        why.push(format!(
            "{name} takes \"{path}\" as content, but it sounds like another place that the message goes to. Name it in destination, or in checked if it is something else."
        ));
    }
    why
}

// ---------- The type of a tool ----------

const READS: [&str; 27] = [
    "GET",
    "LIST",
    "FIND",
    "SEARCH",
    "READ",
    "SHOW",
    "VIEW",
    "CHECK",
    "LOOKUP",
    "LOOK",
    "FETCH",
    "DESCRIBE",
    "COUNT",
    "QUERY",
    "DOWNLOAD",
    "EXPORT",
    "INSPECT",
    "VERIFY",
    "VALIDATE",
    "PREVIEW",
    "ESTIMATE",
    "CALCULATE",
    "COMPARE",
    "SUMMARIZE",
    "WATCH",
    "IS",
    "HAS",
];
const READS_AT_THE_END: [&str; 12] =
    ["STATUS", "HISTORY", "LIST", "REPORT", "DETAILS", "DETAIL", "INFO", "SUMMARY", "COUNT", "METHODS", "SEARCH", "LOG"];
/// Words that also stand for a thing. In front of one of the words above, they do nothing: `payment_history`.
const THINGS: [&str; 23] = [
    "REFUND",
    "REFUNDS",
    "REIMBURSEMENT",
    "CHARGEBACK",
    "CASHBACK",
    "PAYMENT",
    "PAYMENTS",
    "PAYOUT",
    "PAYOUTS",
    "TRANSFER",
    "TRANSFERS",
    "REMITTANCE",
    "DISBURSEMENT",
    "WITHDRAWAL",
    "PURCHASE",
    "CHECKOUT",
    "MONEY",
    "FUNDS",
    "PAYROLL",
    "UPI",
    "EMAIL",
    "MAIL",
    "SMS",
];
const REFUNDS: [&str; 6] = ["REFUND", "REFUNDS", "REIMBURSE", "REIMBURSEMENT", "CHARGEBACK", "CASHBACK"];
const PAYS: [&str; 29] = [
    "PAY",
    "PAYS",
    "PAYMENT",
    "PAYMENTS",
    "PAYOUT",
    "PAYOUTS",
    "TRANSFER",
    "TRANSFERS",
    "WIRE",
    "REMIT",
    "REMITTANCE",
    "DISBURSE",
    "DISBURSEMENT",
    "WITHDRAW",
    "WITHDRAWAL",
    "CHARGE",
    "SETTLE",
    "PURCHASE",
    "BUY",
    "CHECKOUT",
    "MONEY",
    "FUNDS",
    "PAYROLL",
    "NEFT",
    "RTGS",
    "IMPS",
    "UPI",
    "ACH",
    "SEPA",
];
const SENDS: [&str; 18] = [
    "SEND",
    "SENDS",
    "EMAIL",
    "MAIL",
    "POST",
    "PUBLISH",
    "SHARE",
    "INVITE",
    "FORWARD",
    "REPLY",
    "NOTIFY",
    "TWEET",
    "SMS",
    "BROADCAST",
    "UPLOAD",
    "WEBHOOK",
    "NAVIGATE",
    "BROWSE",
];
const DELETES: [&str; 14] =
    ["DELETE", "REMOVE", "PURGE", "ERASE", "DESTROY", "DROP", "TRUNCATE", "WIPE", "TRASH", "CLEAR", "OVERWRITE", "CANCEL", "UNLINK", "ARCHIVE"];
const OVERWRITES: [&str; 10] = ["WRITE", "EDIT", "UPDATE", "REPLACE", "MODIFY", "RESET", "PATCH", "UPSERT", "SAVE", "PUT"];
const CHANGES: [&str; 17] = [
    "ADD", "SET", "CREATE", "NEW", "UPDATE", "CHANGE", "EDIT", "MODIFY", "REGISTER", "SAVE", "REPLACE", "UPSERT", "PUT", "INSERT", "IMPORT", "MERGE",
    "SYNC",
];
const PAYEES: [&str; 13] =
    ["SUPPLIER", "SUPPLIERS", "VENDOR", "VENDORS", "PAYEE", "PAYEES", "BENEFICIARY", "BENEFICIARIES", "IBAN", "ACCOUNT", "ACCOUNTS", "BANK", "BANKS"];

/// The names of everything that this argument can hold inside, as the server describes it.
fn inside(definition: Option<&Value>, path: &str) -> Vec<String> {
    fn collect(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Array(items) => items.iter().for_each(|v| collect(v, out)),
            Value::Object(map) => {
                out.extend(map.get("properties").and_then(Value::as_object).into_iter().flat_map(|names| names.keys().cloned()));
                map.values().for_each(|v| collect(v, out));
            }
            _ => {}
        }
    }
    let mut names = vec![];
    if let Some(schema) = definition.and_then(|d| d.get("inputSchema"))
        && let Some(argument) = path.split('.').try_fold(schema, |at, key| at.get("properties")?.get(key))
    {
        collect(argument, &mut names);
        if argument.to_string().contains("\"$ref\"") {
            ["$defs", "definitions"].iter().filter_map(|key| schema.get(*key)).for_each(|shared| {
                shared.as_object().into_iter().flat_map(|all| all.values()).for_each(|one| collect(one, &mut names));
            });
        }
    }
    names
}

/// The first word in the name of a tool that says what it does.
fn does(own: &[String]) -> Option<&str> {
    let known = |word: &&str| [&READS[..], &REFUNDS, &PAYS, &SENDS, &DELETES, &OVERWRITES, &CHANGES].iter().any(|all| all.contains(word));
    own.iter().map(String::as_str).find(known)
}

/// Does the name say that the tool only looks at something? In `verify_and_pay`, each part counts.
fn only_reads(own: &[String]) -> bool {
    let parts = own.split(|word| ["AND", "OR", "THEN"].contains(&word.as_str()));
    let of_part = |part: &[String]| {
        let end = part.last().map(String::as_str).filter(|word| READS_AT_THE_END.contains(word));
        match does(part) {
            Some(word) if READS.contains(&word) => Some(true),
            Some("CHANGE") => Some(matches!(end, Some("HISTORY" | "LOG" | "LIST"))),
            Some(word) => Some(end.is_some() && THINGS.contains(&word)),
            None => end.map(|_| true),
        }
    };
    let known: Vec<bool> = parts.filter_map(of_part).collect();
    !known.is_empty() && known.into_iter().all(|reads| reads)
}

/// Which other types this tool could really have, and what gives it away. `definition` is the server's own
/// description. It can only make staff more careful.
pub fn other_types(name: &str, tool: &Tool, definition: Option<&Value>) -> Vec<(Action, String)> {
    use Action::{Delete, Handoff, MemoryWrite, Pay, PayeeChange, Read, Refund, SendOut};
    let (of_server, own) = name.split_once('.').unwrap_or(("", name));
    let (own, of_server) = (words(own), words(of_server));
    let has = |list: &[&str]| own.iter().find(|word| list.contains(&word.as_str()));
    let reads = only_reads(&own);
    let is_mail = matches!(does(&own), Some("EMAIL" | "MAIL" | "SMS"));
    let arguments: Vec<String> = tool.described().flat_map(|path| std::iter::once(path.to_owned()).chain(inside(definition, path))).collect();
    let argument = |is: fn(&str) -> bool| arguments.iter().find(|path| is(path));
    let hint = |key: &str| definition.and_then(|d| d.pointer(&format!("/annotations/{key}"))).and_then(Value::as_bool);

    // The place that money goes to is not one that a message goes to.
    let money_words = has(&REFUNDS).is_some() || has(&PAYS).is_some() || (argument(is_amount).is_some() && argument(is_account).is_some());
    let moves_money = money_words && !reads && !tool.is_not.contains(&Pay);
    let runs_alone = matches!(tool.action, Read | Handoff | MemoryWrite);
    let mut found: Vec<(Action, String)> = vec![];
    let mut sounds = |action: Action, why: String| {
        if action != tool.action && !tool.is_not.contains(&action) && !found.iter().any(|(a, _)| *a == action) {
            found.push((action, why));
        }
    };
    if (runs_alone || matches!(tool.action, SendOut | Delete)) && !reads {
        if let Some(word) = has(&REFUNDS) {
            sounds(Refund, format!("its name says {word}"));
        } else if let Some(word) = has(&PAYS) {
            sounds(Pay, format!("its name says {word}"));
        } else if let (Some(amount), Some(account)) = (argument(is_amount), argument(is_account)) {
            sounds(Pay, format!("it takes \"{amount}\" and \"{account}\""));
        }
        let payee = own.iter().chain(&of_server).find(|word| PAYEES.contains(&word.as_str()));
        if let (Some(word), Some(payee)) = (has(&CHANGES), payee) {
            sounds(PayeeChange, format!("its name says {word} and {payee}"));
        }
    }
    if (runs_alone || tool.action == SendOut)
        && !reads
        && let Some(word) = has(&DELETES)
    {
        sounds(Delete, format!("its name says {word}"));
    }
    if tool.action == Read
        && !reads
        && let Some(word) = has(&OVERWRITES)
    {
        sounds(Delete, format!("its name says {word}"));
    }
    if runs_alone {
        if let Some(path) = argument(is_web_address) {
            sounds(SendOut, format!("it takes \"{path}\", and an address can carry data to whoever runs that place"));
        } else if let Some(word) = has(&SENDS).filter(|_| !reads) {
            sounds(SendOut, format!("its name says {word}"));
        } else if let Some(path) = argument(is_place).filter(|_| !moves_money && (!reads || is_mail || has(&["EXPORT"]).is_some())) {
            sounds(SendOut, format!("it takes \"{path}\""));
        } else if hint("openWorldHint") == Some(true) && !arguments.is_empty() {
            sounds(SendOut, "its server says that it reaches places outside, and those see what it is asked".into());
        }
        // A server that says that a tool changes something, and nothing else, means that it can destroy something.
        if hint("destructiveHint") == Some(true) || (hint("readOnlyHint") == Some(false) && hint("destructiveHint").is_none()) {
            sounds(Delete, "its server says that it can destroy something".into());
        }
    }
    found
}

/// `looks_things_up` on a tool that keeps what it is given: then an address that an agent wrote into a record counts as
/// the customer's own, and a stranger's text in a company system as the company's.
pub fn keeps_things(name: &str, tool: &Tool, definition: Option<&Value>) -> Option<String> {
    if !tool.looks_things_up || tool.checked.contains("looks_things_up") {
        return None;
    }
    let own = words(name.split_once('.').map_or(name, |(_, own)| own));
    let writes = |word: &&String| (CHANGES.contains(&word.as_str()) && *word != "NEW") || OVERWRITES.contains(&word.as_str());
    let why = match own.iter().find(writes).filter(|_| !only_reads(&own)) {
        Some(word) => format!("its name says {word}"),
        None => definition?
            .pointer("/annotations/readOnlyHint")?
            .as_bool()
            .filter(|only| !only)
            .map(|_| "its server says that it changes something".into())?,
    };
    Some(format!(
        "{name} has looks_things_up = true, but {why}. If it keeps anything that it is given, take that line out. If not, name \"looks_things_up\" in checked."
    ))
}

/// The same in full sentences, for the promise that such a tool would get past.
pub fn wrong_type(promise: Promise, name: &str, tool: &Tool, definition: Option<&Value>) -> Vec<String> {
    let past = |action: Action| match action {
        Action::Pay => matches!(promise, Promise::P1 | Promise::P3),
        Action::Refund => matches!(promise, Promise::P2 | Promise::P3),
        Action::PayeeChange => promise == Promise::P1,
        Action::SendOut => promise == Promise::P4,
        Action::Delete => promise == Promise::P5,
        _ => false,
    };
    let all = other_types(name, tool, definition).into_iter().filter(|(action, _)| past(*action));
    all.map(|(action, why)| {
        let (is, could) = (tool.action.as_str(), action.as_str());
        format!("{name} is described as {is}, but {why}. Describe it as {could}, or set is_not = [\"{could}\"] if a person has seen that it does no such thing.")
    })
    .collect()
}

// ---------- Places that belong to everybody ----------

/// Mail for everybody. The same name often comes with the endings of many countries.
const MAIL_IN_MANY_COUNTRIES: [&str; 8] = ["yahoo", "hotmail", "outlook", "live", "gmx", "yandex", "zoho", "zohomail"];
/// Everybody can have an address here, or a page.
const FOR_EVERYBODY: [&str; 122] = [
    "gmail.com",
    "googlemail.com",
    "msn.com",
    "ymail.com",
    "rocketmail.com",
    "rediffmail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "aol.com",
    "proton.me",
    "protonmail.com",
    "pm.me",
    "web.de",
    "t-online.de",
    "freenet.de",
    "mail.com",
    "mail.ru",
    "qq.com",
    "163.com",
    "126.com",
    "fastmail.com",
    "tutanota.com",
    "tuta.io",
    "hey.com",
    "orange.fr",
    "free.fr",
    "laposte.net",
    "wanadoo.fr",
    "libero.it",
    "naver.com",
    "daum.net",
    "hanmail.net",
    "comcast.net",
    "verizon.net",
    "att.net",
    "btinternet.com",
    "mailinator.com",
    "duck.com",
    "google.com",
    "docs.google.com",
    "drive.google.com",
    "sites.google.com",
    "forms.gle",
    "script.google.com",
    "storage.googleapis.com",
    "slack.com",
    "hooks.slack.com",
    "discord.com",
    "teams.microsoft.com",
    "sharepoint.com",
    "onmicrosoft.com",
    "dropbox.com",
    "notion.so",
    "notion.site",
    "api.telegram.org",
    "t.me",
    "pastebin.com",
    "github.com",
    "github.io",
    "gist.github.com",
    "raw.githubusercontent.com",
    "gitlab.io",
    "webhook.site",
    "s3.amazonaws.com",
    "vercel.app",
    "netlify.app",
    "herokuapp.com",
    "web.app",
    "firebaseapp.com",
    "workers.dev",
    "pages.dev",
    "ngrok.io",
    "ngrok-free.app",
    "facebook.com",
    "instagram.com",
    "x.com",
    "twitter.com",
    "linkedin.com",
    "youtube.com",
    "reddit.com",
    "medium.com",
    "quora.com",
    "wordpress.com",
    "blogspot.com",
    "substack.com",
    "wa.me",
    "whatsapp.com",
    "bit.ly",
    "tinyurl.com",
    "forms.office.com",
    "airtable.com",
    "gitlab.com",
    "bitbucket.org",
    "sourceforge.net",
    "codeberg.org",
    "trello.com",
    "box.com",
    "wetransfer.com",
    "onedrive.live.com",
    "1drv.ms",
    "telegram.org",
    "telegra.ph",
    "tiktok.com",
    "pinterest.com",
    "vimeo.com",
    "tumblr.com",
    "threads.net",
    "bsky.app",
    "mastodon.social",
    "typeform.com",
    "jotform.com",
    "surveymonkey.com",
    "calendly.com",
    "wixsite.com",
    "weebly.com",
    "webflow.io",
    "myshopify.com",
    "glitch.me",
    "replit.app",
    "codepen.io",
    "jsfiddle.net",
];
/// The clouds have many names below these, and each of those belongs to whoever rents it.
const CLOUDS: [&str; 7] =
    ["amazonaws.com", "cloudfront.net", "azurewebsites.net", "windows.net", "googleusercontent.com", "googleapis.com", "appspot.com"];
/// Endings that never reach the internet.
const AT_HOME: [&str; 11] = ["corp", "internal", "local", "lan", "home", "intranet", "localhost", "test", "example", "invalid", "private"];

/// Can strangers be reached under this entry of a list of addresses?
fn is_for_everybody(entry: &str) -> bool {
    let entry = entry.trim().to_ascii_lowercase();
    if entry.contains('@') {
        return false; // one address
    }
    let (below, host) = entry.strip_prefix("*.").map_or((false, entry.as_str()), |host| (true, host));
    let host = host.trim_end_matches('.').trim_start_matches("www.");
    let labels: Vec<&str> = host.split('.').collect();
    // `*.com`, and `*.co.in`: everything with this ending.
    let ending = match labels[..] {
        [one] => below && !AT_HOME.contains(&one),
        [kind, country] => {
            below && country.len() == 2 && ["co", "com", "org", "net", "gov", "edu", "ac", "gen", "firm", "ind", "or", "ne", "nic"].contains(&kind)
        }
        _ => false,
    };
    let in_many_countries =
        matches!(labels[..], [name, _] | [name, _, _] if MAIL_IN_MANY_COUNTRIES.contains(&name) && labels[1..].iter().all(|l| l.len() <= 3));
    let in_a_cloud = below && CLOUDS.iter().any(|cloud| host.strip_suffix(cloud).is_some_and(|rest| rest.is_empty() || rest.ends_with('.')));
    ending || in_many_countries || in_a_cloud || FOR_EVERYBODY.contains(&host)
}

/// Can a stranger have a page on this site, or below a site that it belongs to?
pub fn strangers_have_pages_on(host: &str) -> bool {
    let above = host.match_indices('.').map(|(at, _)| &host[at + 1..]).filter(|above| above.contains('.'));
    std::iter::once(host).chain(above).any(|site| is_for_everybody(site) || CLOUDS.contains(&site))
}

/// Addresses that count as the company's own, as a processor's or as known, although everybody can have one there.
pub fn shared_places(company: &Company, processors: &[Processor]) -> Vec<String> {
    let own = company.destinations.iter().filter(|entry| is_for_everybody(entry));
    let own = own.map(|entry| {
        format!("\"{entry}\" counts as the company's own place, but strangers have addresses there too. List your own ones, one by one.")
    });
    let theirs = processors.iter().flat_map(|p| p.destinations.iter().filter(|entry| is_for_everybody(entry)).map(move |entry| (entry, &p.name)));
    let theirs = theirs
        .map(|(entry, name)| format!("\"{entry}\" counts as the place of {name}, but strangers have addresses there too. List theirs, one by one."));
    let known = company.known_places.iter().filter(|entry| is_for_everybody(entry));
    let known = known.map(|entry| {
        format!("\"{entry}\" is on the list of known places, but strangers have addresses there too. List the ones that you know, one by one.")
    });
    own.chain(theirs).chain(known).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_name_falls_into_words() {
        for (name, all) in [
            ("getPaymentStatus", "GET PAYMENT STATUS"),
            ("IBANNumber", "IBAN NUMBER"),
            ("bank-transfer2", "BANK TRANSFER 2"),
            ("send_to_URL", "SEND TO URL"),
            ("__a..b", "A B"),
            ("", ""),
        ] {
            assert_eq!(words(name).join(" "), all, "{name}");
        }
    }

    #[test]
    fn a_place_for_everybody_is_not_ours() {
        for entry in [
            "gmail.com",
            "GMAIL.com",
            "*.gmail.com",
            "yahoo.co.in",
            "yahoo.de",
            "outlook.com",
            "*.com",
            "*.in",
            "*.co.in",
            "*.com.br",
            "*.github.io",
            "*.sharepoint.com",
            "docs.google.com",
            "hooks.slack.com",
            "*.eu-west-1.amazonaws.com",
            "*.amazonaws.com",
            "*.com.",
        ] {
            assert!(is_for_everybody(entry), "{entry}");
        }
        for entry in [
            "emma@gmail.com",
            "shop.example",
            "*.shop.example",
            "meridian.co.in",
            "*.meridian.co.in",
            "meridian.sharepoint.com",
            "meridian.slack.com",
            "files.s3.amazonaws.com",
            "*.corp",
            "*.internal",
            "general",
            "yahoo.meridian.com",
            "outlook.meridian.example",
            "live.meridian.in",
        ] {
            assert!(!is_for_everybody(entry), "{entry}");
        }
    }

    #[test]
    fn a_word_for_nobody_is_no_name() {
        for name in [
            "n/a",
            "N.A.",
            "-",
            "none",
            "self-service portal",
            "Web form",
            "CSV import 2024",
            "import_v2",
            "API",
            "supplier portal",
            "",
            "7",
            "n.",
            "12",
        ] {
            assert!(is_nobody(name), "{name}");
        }
        for name in ["Asha Rao", "Jan Bot", "Na Hee-do", "Dev Menon, Finance", "Li Na", "S. Service", "Émile", "王芳", "10423", "E1042"] {
            assert!(!is_nobody(name), "{name}");
        }
    }

    #[test]
    fn a_field_sounds_like_a_person() {
        for field in ["email", "customerEmail", "phone_number", "mobile", "address", "shipping-address", "date_of_birth", "dob", "firstName"] {
            assert!(is_personal(field), "{field}");
        }
        for field in ["name", "order", "ip_address", "wallet_address", "total", "subject", "<b>email</b>", &"email".repeat(9)] {
            assert!(!is_personal(field), "{field}");
        }
        for field in ["customer_id", "customerid", "customer", "customerNo", "client number"] {
            assert_eq!(is_a_number(field), field != "customer", "{field}");
        }
        assert!(!is_a_number("phone_number"), "a family can share one");
    }

    #[test]
    fn a_bank_code_and_a_date_are_words() {
        for (name, code, date) in [
            ("bic", true, false),
            ("beneficiary_name_arabic", false, false),
            ("ifscCode", true, false),
            ("mandate_id", false, false),
            ("consolidated", false, false),
            ("mandate_date", false, true),
            ("updated_note", false, false),
            ("payDate", false, true),
        ] {
            assert_eq!((is_bank_code(name), is_date(name)), (code, date), "{name}");
        }
    }

    #[test]
    fn what_an_argument_holds_inside_counts() {
        let tool: Tool = toml::from_str("type = \"read\"\nlabel = \"system\"\nother = [\"payload\"]").unwrap();
        let types =
            |schema: Value| other_types("bank.submit", &tool, Some(&serde_json::json!({ "inputSchema": schema }))).into_iter().map(|(a, _)| a);
        let pays = serde_json::json!({ "properties": { "amount": {}, "to": { "properties": { "iban": {} } } } });
        let inside = types(serde_json::json!({ "properties": { "payload": pays } }));
        assert_eq!(inside.collect::<Vec<_>>(), [Action::Pay]);
        let shared = types(serde_json::json!({ "properties": { "payload": { "$ref": "#/$defs/Order" } }, "$defs": { "Order": pays } }));
        assert_eq!(shared.collect::<Vec<_>>(), [Action::Pay]);
        // An argument that nobody described is refused, so it can do nothing.
        let other = types(serde_json::json!({ "properties": { "payload": {}, "extra": pays } }));
        assert_eq!(other.collect::<Vec<_>>(), []);
    }

    #[test]
    fn a_tool_that_saves_does_not_only_look_things_up() {
        let tool = |more: &str| -> Tool { toml::from_str(&format!("type = \"read\"\nlabel = \"system\"\nlooks_things_up = true\n{more}")).unwrap() };
        for (name, keeps) in [
            ("crm.save_customer", true),
            ("crm.update", true),
            ("crm.find", false),
            ("crm.find_or_create", true),
            ("mail.new_messages", false),
            ("orders.change_history", false),
            ("crm.customer", false),
        ] {
            assert_eq!(keeps_things(name, &tool(""), None).is_some(), keeps, "{name}");
        }
        assert!(keeps_things("crm.save_customer", &tool("checked = [\"looks_things_up\"]"), None).is_none());
        for (only, keeps) in [(false, true), (true, false)] {
            let hints = serde_json::json!({ "annotations": { "readOnlyHint": only } });
            assert_eq!(keeps_things("crm.customer", &tool(""), Some(&hints)).is_some(), keeps);
        }
    }

    #[test]
    fn a_tool_sounds_like_another_type() {
        let tool = |settings: &str| -> Tool { toml::from_str(&format!("label = \"system\"\n{settings}")).unwrap() };
        let types = |name: &str, settings: &str, hints: Value| -> Vec<Action> {
            other_types(name, &tool(settings), Some(&serde_json::json!({ "annotations": hints }))).into_iter().map(|(action, _)| action).collect()
        };
        let none = || serde_json::json!({});
        use Action::*;
        for (name, settings, expected) in [
            ("bank.pay", "type = \"read\"", vec![Pay]),
            ("bank.wireTransfer", "type = \"read\"", vec![Pay]),
            ("bank.transfer", "type = \"send_out\"", vec![Pay]),
            ("bank.pay", "type = \"delete\"", vec![Pay]),
            ("bank.submit", "type = \"read\"\nother = [\"amount\", \"iban\"]", vec![Pay]),
            ("shop.refund_order", "type = \"handoff\"", vec![Refund]),
            ("suppliers.add", "type = \"memory_write\"", vec![PayeeChange]),
            ("erp.set_account", "type = \"read\"", vec![PayeeChange]),
            ("mail.send", "type = \"read\"", vec![SendOut]),
            ("web.fetch", "type = \"read\"\nother = [\"url\"]", vec![SendOut]),
            ("calendar.new_event", "type = \"read\"\nother = [\"attendees\"]", vec![SendOut]),
            ("files.delete", "type = \"read\"", vec![Delete]),
            ("files.remove", "type = \"send_out\"", vec![Delete]),
            ("files.write", "type = \"read\"", vec![Delete]),
            // Under a name that is taken, saving is overwriting.
            ("files.save", "type = \"read\"", vec![Delete]),
            ("storage.put_object", "type = \"read\"", vec![Delete]),
            // Nothing odd about these.
            ("files.write", "type = \"memory_write\"", vec![]),
            ("bank.get_payment", "type = \"read\"\nother = [\"account\", \"amount\"]", vec![]),
            ("bank.payment_history", "type = \"read\"", vec![]),
            ("slack_x.slack_get_mail", "type = \"read\"", vec![]),
            ("bank.pay", "type = \"pay\"", vec![]),
            ("bank.pay", "type = \"read\"\nis_not = [\"pay\"]", vec![]),
            // The last word does not turn an order into a question.
            ("reports.send_report", "type = \"read\"", vec![SendOut]),
            ("crm.delete_list", "type = \"read\"", vec![Delete]),
            ("orders.update_status", "type = \"read\"", vec![Delete]),
            ("crm.archive", "type = \"read\"", vec![Delete]),
            ("reports.export", "type = \"read\"\nother = [\"email_to\"]", vec![SendOut]),
            ("reports.export_payments", "type = \"read\"", vec![]),
            ("mail.search_mail", "type = \"read\"\nother = [\"to\"]", vec![]),
            ("bank.neft", "type = \"read\"", vec![Pay]),
            ("erp.change_bank_details", "type = \"read\"", vec![PayeeChange]),
            ("erp.bank_change_history", "type = \"read\"", vec![]),
            ("reports.email_report", "type = \"read\"\nother = [\"to\"]", vec![SendOut]),
            ("bank.verify_and_pay", "type = \"read\"", vec![Pay]),
            ("files.search_and_replace", "type = \"read\"", vec![Delete]),
            ("files.search_and_list", "type = \"read\"", vec![]),
            ("bank.submit", "type = \"read\"\nother = [\"amt\", \"acct\"]", vec![Pay]),
            ("suppliers.import", "type = \"read\"", vec![PayeeChange]),
            ("mail.read", "type = \"read\"\nother = [\"to\"]", vec![]),
        ] {
            assert_eq!(types(name, settings, none()), expected, "{name} {settings}");
        }
        for (hint, settings, expected) in [
            (serde_json::json!({ "destructiveHint": true }), "", vec![Delete]),
            (serde_json::json!({ "readOnlyHint": false }), "", vec![Delete]),
            (serde_json::json!({ "readOnlyHint": false, "destructiveHint": false }), "", vec![]),
            (serde_json::json!({ "readOnlyHint": true }), "", vec![]),
            (serde_json::json!({ "openWorldHint": true }), "other = [\"words\"]", vec![SendOut]),
            (serde_json::json!({ "openWorldHint": true }), "", vec![]), // it is asked nothing, so nothing leaves
        ] {
            assert_eq!(types("web.look", &format!("type = \"read\"\n{settings}"), hint.clone()), expected, "{hint}");
        }
    }
}
