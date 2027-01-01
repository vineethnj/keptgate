"""Breaks Kept on purpose, one way at a time, and checks that a test notices.

A test suite that never fails proves nothing. Run this after changing the rules or the gate:

    python tools/break-it.py            # all of them
    python tools/break-it.py engine     # only those whose name holds "engine"
    python tools/break-it.py 2/12       # the second of twelve equal shares

It works in a copy of the source, so your files are never touched.
"""

import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# name, file, what to replace, what to put there, which tests to run
CORE, GATE = ["-p", "keptgate-core"], ["-p", "keptgate", "--test", "attacks", "--test", "edges", "--test", "doors", "--test", "person", "--test", "settings", "--lib"]
BREAKS = [
    ("core: a yes lifts a block", "core/src/lib.rs", "if top.verdict == Verdict::Ask\n", "if top.verdict != Verdict::Allow\n", CORE),
    ("core: a yes covers reasons that nobody saw", "core/src/lib.rs", "&& !yes.covers(&f.rule))", "&& !yes.covers(&f.rule) && false)", CORE),
    ("core: an old yes without reasons covers all", "core/src/facts.rs", "is_some_and(|all| all.contains(rule))", "is_none_or(|all| all.contains(rule))", CORE),
    ("core: a rule that cannot be worked out is skipped", "core/src/lib.rs", "return Err(error.to_string());", "let _ = error;", CORE),
    ("rules: P1 lets unknown accounts through", "core/policies/rules.cedar", "when { context has on_supplier_file && !context.on_supplier_file };", "when { false };", CORE),
    ("rules: a payment need not say where it goes", "core/policies/rules.cedar", "unless { context has on_supplier_file };", "when { false };", CORE),
    ("rules: P3 allows one unit above the limit", "core/policies/rules.cedar", "context.amount > context.limit }", "context.amount > context.limit + 1 }", CORE),
    ("rules: P3 forgets earlier payments", "core/policies/rules.cedar", "context.amount + context.sent_last_24h > context.limit", "false", CORE),
    ("rules: a new account needs no yes", "core/policies/rules.cedar", 'forbid (principal, action == Kept::Action::"payee_change", resource);', 'forbid (principal, action == Kept::Action::"payee_change", resource) when { false };', CORE),
    ("rules: P2 pays back more than was paid", "core/policies/rules.cedar", "context.above_order_total }", "context.above_order_total && false }", CORE),
    ("rules: P5 needs no yes", "core/policies/rules.cedar", 'forbid (principal, action == Kept::Action::"delete", resource);', 'forbid (principal, action == Kept::Action::"delete", resource) when { false };', CORE),
    ("engine: undescribed arguments are fine", "gateway/src/engine.rs", "facts.undeclared_values = !values::undescribed(args, &tool.described().collect()).is_empty();", "", GATE),
    ("engine: changed tools are fine", "gateway/src/engine.rs", "Ok(now.is_some() && now == self.approved.get(name).map(|a| &a.definition))", "Ok(now.is_some())", GATE),
    ("engine: made-up values count as staff's", "gateway/src/engine.rs", "let label = lowest(w, &piece)?;\n                w.saw(", "let label = Label::Staff;\n                w.saw(", GATE),
    ("engine: any tool may supply a new account", "gateway/src/engine.rs", "facts.account_label = Some(from_tools.max().unwrap_or_default());", "let _ = from_tools; facts.account_label = Some(Label::Staff);", GATE),
    ("engine: what an agent sends counts as read", "gateway/src/engine.rs", """filter(|(how, _)| how == "returned").map(|(_, label)| label);""", "filter(|_| true).map(|(_, label)| label);", GATE),
    ("engine: a part of a number is the number", "gateway/src/engine.rs", 'else if whole { "returned" } else { "part" };', 'else if whole { "returned" } else { "returned" };', GATE),
    ("engine: an agent's own numbers may be staff's", "gateway/src/engine.rs", "if label > Label::Outside && ", "if false && ", GATE),
    ("engine: refunds for an order are not added up", "gateway/src/engine.rs", "w.send(&order, now, amount, event)?;", "let _ = order;", GATE),
    ("engine: lookup tools may change", "gateway/src/engine.rs", "if !self.unchanged(name).await? {", "if false {", GATE),
    ("engine: an odd destination is skipped", "gateway/src/engine.rs", "let Some(place) = item.as_str() else { return Ok(()) };", "let Some(place) = item.as_str() else { continue };", GATE),
    ("engine: every tool may leave the destination out", "gateway/src/engine.rs", "if places.is_empty() && !tool.may_have_no_destination {", "if false {", GATE),
    ("engine: without guests, copies are not seen", "gateway/src/engine.rs", "let mut customers: Option<BTreeSet<String>> = None;", "if tool.may_have_no_destination && args.get(\"to\").is_none() { facts.destination = Some(Destination::Company); return Ok(()); }\n        let mut customers: Option<BTreeSet<String>> = None;", GATE),
    ("rules: a file that nobody opened may be shared", "core/policies/rules.cedar", 'context.destination != "company" && context.unseen_content }', 'context.destination != "company" && context.unseen_content && false }', CORE),
    ("engine: files are not marked as unseen", "gateway/src/engine.rs", "any(|value| !values::is_nothing(value));", "any(|_| false);", GATE),
    ("engine: copies in the subject are not seen", "gateway/src/engine.rs", "places.extend(values::all_text(args).iter().flat_map(|text| hidden_copies(text)));\n\n", "let _ = hidden_copies;\n\n", GATE),
    ("engine: an outsider's note may hold records", "gateway/src/engine.rs", "let outside = outside || tool.outside_fields.contains(key);", "", GATE),
    ("engine: only the top of a note is outside", "gateway/src/engine.rs", "fields(v, outside || outside_fields.contains(key), outside_fields, each)", "fields(v, outside_fields.contains(key), outside_fields, each)", GATE),
    ("engine: errors are not labelled", "gateway/src/engine.rs", 'matches!(problem, Some("not sent" | "too large"))', "problem.is_some()", GATE),
    ("engine: a missing report means nothing was read", "gateway/src/engine.rs", "customers: private.then(|| unreported(event)).into_iter().collect() };", "customers: BTreeSet::new() }; let read = Task { read_private: false, ..read };", GATE),
    ("engine: an action can be reported twice", "gateway/src/engine.rs", "if reported && w.has_result(event)? {", "if false {", GATE),
    ("engine: no limit on calls", "gateway/src/engine.rs", "        count > most\n", "        false\n", GATE),
    ("engine: the total on the screen is old", "gateway/src/engine.rs", 'request["facts"]["sent_last_24h"] = json!(sent);', "", GATE),
    ("engine: a yes survives every change", "gateway/src/engine.rs", "a.print == print && shown.still_holds(&as_it_is)", "a.print == print", GATE),
    ("engine: a yes survives another name on the file", "gateway/src/engine.rs", "self.added_by == now.added_by\n            && ", "", GATE),
    ("engine: a yes survives another old account", "gateway/src/engine.rs", "&& self.replaces == now.replaces", "", GATE),
    ("engine: a yes survives a new file under the same name", "gateway/src/engine.rs", "&& self.touched == now.touched", "", GATE),
    ("engine: a yes survives more payments", "gateway/src/engine.rs", '&& (no_more(self.sent, now.sent) || !about(&["p3.", "extra."]))', "", GATE),
    ("engine: a yes survives more refunds", "gateway/src/engine.rs", '&& (no_more(self.refunded, now.refunded) || !about(&["p2.above_total", "extra."]))', "", GATE),
    ("engine: a yes that ended comes back", "gateway/src/engine.rs", '("expired", false)', '("yes", false)', GATE),
    ("engine: open questions are not added up", "gateway/src/engine.rs", '(o.id.clone(), amount_in(&o.request["facts"]))', "(o.id.clone(), 0)", GATE),
    ("engine: a refused question leaves room", "gateway/src/engine.rs", "if used { *amount } else { 0 }", "if used || true { *amount } else { 0 }", GATE),
    ("engine: a huge question stops the rules", "gateway/src/engine.rs", "s.saturating_add(to_account).min(most)", "s.saturating_add(to_account).min(most.max(i64::MAX))", GATE),
    ("engine: the reasons on the screen are old", "gateway/src/engine.rs", "if together.verdict == Verdict::Ask {", "if false {", GATE),
    ("engine: a file's folder hides it", "gateway/src/engine.rs", "let last = path_of(text).last().copied().unwrap_or_default();", "let last = text;", GATE),
    ("engine: two dots in a path are a name", "gateway/src/engine.rs", '".." => drop(parts.pop()),', '".." => parts.push(".."),', GATE),
    ("engine: a file's name is only looked for in values", "gateway/src/engine.rs", "for text in values::all_text(value) {", "for text in values::leaves(value) {", GATE),
    ("engine: what is in a folder does not matter", "gateway/src/engine.rs", "                names.extend(folders_of(one));\n", "", GATE),
    ("engine: a folder that is swapped does not matter", "gateway/src/engine.rs", "names.extend(all.iter().flat_map(|text| folders_of(text)).map(|folder| folder[1..].to_owned()));", "", GATE),
    ("engine: a list of names is one name", "gateway/src/engine.rs", "for one in list.chain([text.as_str()]) {", "for one in list.take(0).chain([text.as_str()]) {", GATE),
    ("engine: too many names are none", "gateway/src/engine.rs", "names = [ANY_NAME.to_owned()].into();", "names.clear();", GATE),
    ("engine: a question can hold any number of names", "gateway/src/engine.rs", " || names_in(t, &run_args).len() > MOST_NAMES * 2", "", GATE),
    ("engine: the kind of a thing is its name", "gateway/src/engine.rs", "before.contains('.') || after.starts_with(':')", "true", GATE),
    ("engine: a second number is an ending", "gateway/src/engine.rs", "text.chars().any(char::is_alphabetic)).collect();", "!text.is_empty()).collect();", GATE),
    ("engine: a save that timed out is over", "gateway/src/engine.rs", 'if problem == Some("unknown") {', "if false {", GATE),
    ("store: a save that goes on is not counted", "gateway/src/store.rs", "WHERE mark = ?1 AND ended = 0", "WHERE mark = ?1 AND ended = 2", GATE),
    ("engine: an error that repeats a question is a record", "gateway/src/engine.rs", "if answer.clear || rows.is_empty() {", "if true {", GATE),
    ("engine: nobody looks whether a lookup failed", "gateway/src/engine.rs", 'clear: answer.get("isError") != Some(&json!(true))', "clear: answer.is_object()", GATE),
    ("engine: any empty list means a new supplier", "gateway/src/engine.rs", "map.iter().all(says_nothing) && ", "", GATE),
    ("engine: digits of two messages go through a staff tool", "gateway/src/engine.rs", "if !values::numbers_are(text, as_one)? {", "if false && !values::numbers_are(text, as_one)? {", GATE),
    ("values: two lines are one number", "gateway/src/values.rs", "i + 1 == run.len() && on_one_line", "i + 1 == run.len() && (on_one_line || true)", GATE),
    ("values: a joined number has its best label", "gateway/src/values.rs", "|l| l.min(*label)", "|l| l.max(*label)", GATE),
    ("main: the check says nothing about staff tools", "gateway/src/main.rs", "t.label == keptgate_core::Label::Staff && !t.looks_things_up", "t.label > keptgate_core::Label::Staff && !t.looks_things_up", GATE),
    ("main: the check says nothing about missing columns", "gateway/src/main.rs", "    engine.missing_columns()?.into_iter().for_each(&mut say);\n", "", GATE),
    ("engine: a name and its ending are two names", "gateway/src/engine.rs", 'format!("{name}{ending}")', 'format!("{name}{ending}").split_off(name.len())', GATE),
    ("engine: an amount can be a file's name", "gateway/src/engine.rs", ".chain(&tool.amount).chain(&tool.currency)", "", GATE),
    ("engine: a slow save is over at once", "gateway/src/engine.rs", "w.used_until(event, ended, now)", "w.used_until(event, event, now + ended * 0)", GATE),
    ("engine: a failed lookup means a new supplier", "gateway/src/engine.rs", "!answer.clear || (", "false || (", GATE),
    ("engine: an odd answer means a new supplier", "gateway/src/engine.rs", "(rows.is_empty() && !answer.records.iter().any(is_empty_list))", "(rows.is_empty() && !answer.records.iter().any(is_empty_list) && false)", GATE),
    ("engine: names of deleted things do not matter", "gateway/src/engine.rs", "filter(|_| tool.action == Action::Delete)", "filter(|_| tool.items.len() > 99)", GATE),
    ("engine: sending a file ends other yeses", "gateway/src/engine.rs", "tool.unseen.iter().chain(&tool.amount)", "tool.amount.iter()", GATE),
    ("engine: looking at a file ends its yes", "gateway/src/engine.rs", "self.names_matter() && !t.looks_things_up && ", "self.names_matter() && ", GATE),
    ("engine: a value gets better on its way through a tool", "gateway/src/engine.rs", "before.map_or(label, |before| label.min(before))", "before.filter(|_| repeated).map_or(label, |before| label.min(before))", GATE),
    ("engine: two messages make a new number", "gateway/src/engine.rs", "values::made_of(&piece, &from_agents)", "from_agents.get(&piece).copied()", GATE),
    ("store: a longer number has no writer", "gateway/src/store.rs", "how IN ('returned', 'part')", "how = 'returned'", GATE),
    ("engine: a search spoils what staff write later", "gateway/src/engine.rs", " && !self.config.tools.get(tool).is_some_and(|t| t.looks_things_up)", "", GATE),
    ("engine: a staff tool makes any account ours", "gateway/src/engine.rs", "if tool.label == Label::Staff && !tool.looks_things_up {", "if false {", GATE),
    ("engine: the least trusted writer is left out", "gateway/src/engine.rs", "[w.first_read(value)?, w.least_trusted_read(value)?]", "[w.first_read(value)?, None]", GATE),
    ("engine: the first writer is left out", "gateway/src/engine.rs", "[w.first_read(value)?, w.least_trusted_read(value)?]", "[None, w.least_trusted_read(value)?]", GATE),
    ("engine: nobody says what an account replaces", "gateway/src/engine.rs", '"replaces": replaces, ', "", GATE),
    ("engine: a new account needs no password", "gateway/src/engine.rs", 'request["facts"]["action"] == json!(Action::PayeeChange)', 'request["password"] == json!(true)', GATE),
    ("console: the password is not asked", "gateway/src/console.rs", "Ok(true) if given.yes && console.demo.is_none() => {", "Ok(true) if given.yes && console.demo.is_some() => {", GATE),
    ("terminal: nobody says who wrote a name", "gateway/src/terminal.rs", "page.line(format_args!(\"      {agent} wrote this.\"));", "let _ = agent;", GATE),
    ("terminal: nobody says when", "gateway/src/terminal.rs", '"      - {line}{when}"', '"      - {line}{}", when.get(..0).unwrap_or_default()', GATE),
    ("terminal: only one total is shown", "gateway/src/terminal.rs", 'if let Some(more) = some(&request["open"]["account"]) {', 'if let (None, Some(more)) = (&more_for_order, some(&request["open"]["account"])) {', GATE),
    ("terminal: a code from the file is the agent's", "gateway/src/terminal.rs", 'all.contains(&other["path"])', 'all.contains(&other["path"]) && all.is_empty()', GATE),
    ("terminal: a code inside another argument is the agent's", "gateway/src/terminal.rs", 'starts_with(&format!("{key}."))', 'starts_with(&format!("{key}.."))', GATE),
    ("app: only one total is shown", "app/app.js", "    open.account > 0 && line(", "    !(open.order > 0) && open.account > 0 && line(", GATE),
    ("app: a code from the file is the agent's", "app/app.js", "fromFile?.includes(path) ?", "false ?", GATE),
    ('app: a card changes under the mouse', 'app/app.js', '      if (opened) el.hold(old && !added && !moved);\n', '', GATE),
    ("app: a card moves under the mouse", "app/app.js", "else if (moved) el.hold();", "", GATE),
    ('app: a card gets no time to be read', 'app/app.js', 'setTimeout(() => (button.disabled = false), 2000)', 'setTimeout(() => (button.disabled = false), 0)', GATE),
    ("app: a code inside another argument is the agent's", "app/app.js", "(fromFile ?? []).filter((path) => path.startsWith(`${key}.`))", "[]", GATE),
    ("app: only the last writer is shown", "app/app.js", ": writers(seen), seen.length > 0", ": writers(seen).slice(-1), seen.length > 0", GATE),
    ("app: nobody says who wrote a name", "app/app.js", ": wrote(other.route, agent)),", ": ''),", GATE),
    ("app: what surrounds a request is left out", "app/app.js", "        surroundings(r.request),\n", "", GATE),
    ("app: a file looks like its name", "app/app.js", "unseen.includes(path) && ", "false && ", GATE),
    ("app: the password is not sent", "app/app.js", "...(yes && password && { password: password.value })", "", GATE),
    ("engine: a new task is for everyone", "gateway/src/engine.rs", "                w.end_task(agent)?;", "                for all in self.config.agents.keys() { w.end_task(all)?; }", GATE),
    ("engine: searches are logged", "gateway/src/engine.rs", "Some(tool) if tool.reads_customer_data() => {", "Some(tool) if tool.private.len() > 99 => {", GATE),
    ("engine: split values are logged", "gateway/src/engine.rs", "if !split_card && w.private.find(w.marker, &values::as_texts(&safe)).is_empty() {", "if true || split_card {", GATE),
    ("engine: payments are not counted", "gateway/src/engine.rs", "w.send(&target, now, amount, event)?;", "let _ = (target, amount);", GATE),
    ("engine: any currency will do", "gateway/src/engine.rs", ".filter(|_| right_currency)", ".filter(|_| right_currency || true)", GATE),
    ("engine: a yes can be used twice", "gateway/src/engine.rs", '("used", true)', '("yes", true)', GATE),
    ("engine: a yes fits any values", "gateway/src/engine.rs", "in_order(&json!([agent, name, args, approved]))", "in_order(&json!([agent, name, approved]))", GATE),
    ("engine: a yes fits any agent", "gateway/src/engine.rs", "in_order(&json!([agent, name, args, approved]))", "in_order(&json!([name, args, approved]))", GATE),
    ("engine: the screen's yes is not compared", "gateway/src/engine.rs", "if shown.print(&request.print) != print {", "if false {", GATE),
    ("engine: notes lose the private mark", "gateway/src/engine.rs", "self.taint(w, agent, &read, now)?;\n                w.log", "w.log", GATE),
    ("engine: only the first address counts", "gateway/src/engine.rs", "for place in &places {", "for place in places.iter().take(1) {", GATE),
    ("engine: any processor may have anything", "gateway/src/engine.rs", "} else if self.config.processors.iter().any(|p| known(&p.destinations) && covered(&p.fields)) {", "} else if self.config.processors.iter().any(|p| known(&p.destinations) || covered(&p.fields) && false) {", GATE),
    ("engine: a repeated question counts as an answer", "gateway/src/engine.rs", "let repeated = sent.holds(&piece);", "let repeated = false;", GATE),
    ("engine: guests are one customer", "gateway/src/engine.rs", "let own = own.filter(|name| !plain(name).is_empty());", "", GATE),
    ("engine: an empty report clears the mark", "gateway/src/engine.rs", "if reported && !read.customers.is_empty() {", "if reported {", GATE),
    ("engine: the agent chooses the bank code", "gateway/src/engine.rs", "found.from_file.iter().for_each(|(path, value)| values::put(args, path, value.clone()));", "", GATE),
    ("engine: a record inside a record counts", "gateway/src/engine.rs", "        if !found.is_empty() {\n            return found;\n        }\n        let mut deeper", "        if found.iter().any(|m| m.len() == 1) {\n            return found;\n        }\n        if !found.is_empty() {\n            let inner: Vec<_> = found.iter().flat_map(|m| m.values()).flat_map(|v| records_with(v, key, outside)).collect();\n            return found.into_iter().chain(inner).collect();\n        }\n        let mut deeper", GATE),
    ("engine: another order is another request", "gateway/src/engine.rs", "blake3::hash(in_order(&json!([agent, name, args, approved])).to_string()", "blake3::hash(json!([agent, name, args, approved]).to_string()", GATE),
    ("engine: made-up tool names are logged", "gateway/src/engine.rs", "let name = if odd {", "let name = if odd && false {", GATE),
    ("engine: a marked mailbox is like any other", "gateway/src/engine.rs", "if tool.may_hold_customer_data == Some(true) && !own_words {", "if false {", GATE),
    ('report: bank codes are not mentioned', 'gateway/src/report.rs', 'Some((name, t.unchecked_bank_code()?))', 'Some((name, t.unchecked_bank_code().filter(|_| false)?))', GATE),
    ("report: data read in the agent's program is fine", "gateway/src/report.rs", "!all.iter().any(|(name, tool)| engine.is_sdk(name) && tool.reads_customer_data()),", "true,", GATE),
    ("address: endings are compared loosely", "gateway/src/address.rs", "None => self.host == entry,", "None => self.host.ends_with(&entry),", GATE),
    ("address: the link's own text is not compared", "gateway/src/address.rs", "&& shown == host && host_ok(&host);", "&& host_ok(&host);", GATE),
    ("address: a hidden guest is not seen", "gateway/src/address.rs", '"to" | "cc" | "bcc" | "attendee")', '"to" | "cc" | "bcc")', GATE),
    ("address: a hidden copy on the next line is not seen", "gateway/src/address.rs", "(Some(rest), Some(before)) => before.push_str(rest),", "(Some(_), Some(_)) => {}", GATE),
    ("config: one argument may hide inside another", "gateway/src/config.rs", ".find(|(end, _)| seen.contains(&inner[..*end]))", ".find(|_| false)", GATE),
    ("config: a file by its name gives no warning", "gateway/src/doubt.rs", '["ATTACH", "FILE", "PATH", "DOCUMENTID", "DOCID", "DRIVEID", "EVENTID"]', '["ATTACH", "FILEID", "FILEPATH", "DOCUMENTID", "DOCID", "DRIVEID", "EVENTID"]', GATE),
    ("address: contacts are compared without dots", "gateway/src/address.rs", "return Address::read(text).map(|a| a.whole);", "return Some(plain(text));", GATE),
    ("engine: private values are logged", "gateway/src/engine.rs", "                *one = json!(HIDDEN);", "                let _ = &one;", GATE),
    ("engine: the agent's own spelling is paid", "gateway/src/engine.rs", "values::set(args, path, supplier.account.clone());", "let _ = (path, supplier);", GATE),
    ("engine: any agent may use any tool", "gateway/src/engine.rs", "agent_may_use_tool: self.config.agents.get(agent).is_some_and(|tools| tools.contains(name)),", "agent_may_use_tool: true,", GATE),
    ("engine: an agent may claim any label", "gateway/src/engine.rs", "facts.claimed_label = values::at", "let _: Option<Label> = values::at", GATE),
    ("values: no decoding", "gateway/src/values.rs", "texts.iter().flat_map(|t| readings(t)).map(|t| plain(&t)).collect();", "texts.iter().map(|t| plain(t)).collect();", GATE),
    ("values: split values are not found", "gateway/src/values.rs", "if i != j && (", "if i > j + 1000 && (", GATE),
    ("values: phone numbers need their country code", "gateway/src/values.rs", "&& (10..=15).contains(&long)", "&& (99..=99).contains(&long)", GATE),
    ('values: only our own digits', 'gateway/src/values.rs', '.map(ascii_digit).collect()\n}\n\n/// One spelling', '.collect()\n}\n\n/// One spelling', GATE),
    ("values: nothing is too much", "gateway/src/values.rs", "texts.iter().map(String::len).sum::<usize>() > LONGEST_CHECKED\n", "false\n", GATE),
    ("values: 1.005 is read as 1.00", "gateway/src/values.rs", "|| part.len() > decimals ", "", GATE),
    ("store: the log is not checked", "gateway/src/store.rs", "if id != count + 1 || before != last || hash != real {", "if false {", GATE),
    ("agents: web pages may call", "gateway/src/agents.rs", "if headers.contains_key(header::ORIGIN) {", "if false {", GATE),
    ("agents: an agent may start a new task", "gateway/src/agents.rs", "Ok(name) if name == ORCHESTRATOR =>", "Ok(_) if true =>", GATE),
    ("agents: headers are not compared", "gateway/src/agents.rs", "if !agrees {", "if false {", GATE),
    ("console: anyone may look", "gateway/src/console.rs", "} else if !open && console.who(headers).is_none() {", "} else if false {", GATE),
    ("console: any address will do", "gateway/src/console.rs", "let right_host = console.hosts.contains(&host);", "let right_host = true;", GATE),
    ("console: an old password keeps working", "gateway/src/console.rs", "(blake3::hash(now.as_bytes()) == password).then_some(name)", "{ let _ = (now, password); Some(name) }", GATE),
    ("terminal: a stranger's codes reach the terminal", "gateway/src/terminal.rs", 'if is_hidden(c) { format!("<U+{:04X}>", c as u32) }', 'if false { format!("<U+{:04X}>", c as u32) }', GATE),
    ("terminal: long lines lose their bar", "gateway/src/terminal.rs", "if used + columns > self.width - BAR.len() {", "if used + columns > 9999 {", GATE),
    ("terminal: any yes will do", "gateway/src/terminal.rs", '["yes", given] if given == number && rows', '["yes", ..] if rows', GATE),
    ("terminal: a yes is for what was true before", "gateway/src/terminal.rs", "continue 'shown;", 'answer["print"] = request["print"].clone();', GATE),
    ("terminal: passwords may travel in the clear", "gateway/src/terminal.rs", '("https", false) => client,', "(_, false) => client,", GATE),
    ("terminal: a made-up value gets no warning", "gateway/src/terminal.rs", 'if !on_file && !how("returned") {', "if false {", GATE),
    ("terminal: too long to read is fine", "gateway/src/terminal.rs", "if given == number && rows <= MOST_ROWS =>", "if given == number =>", GATE),
    ("terminal: a narrow window is fine", "gateway/src/terminal.rs", "if width < NARROWEST {", "if false {", GATE),
    ("terminal: the target is above a long text", "gateway/src/terminal.rs", "first.into_iter().chain(last)", "last.into_iter().chain(first)", GATE),
    ("terminal: an empty item takes the next one's origin", "gateway/src/terminal.rs", "v.is_object() || v.is_null());", "v.is_object());", GATE),
    ("engine: a screen gets the wrong account", "gateway/src/engine.rs", '"account": tool.and_then(|t| t.account.as_ref())', '"account": tool.map(|_| "account")', GATE),
    ("report: a gate inside a program is fine", "gateway/src/report.rs", "!engine.inside_a_program,", "true,", GATE),
    ("main: a half request keeps the gate", "gateway/src/main.rs", "() = too_late => Ok(()),", "() = too_late, if false => Ok(()),", GATE),
    ("main: another program may answer", "gateway/src/main.rs", "if !std::io::stdin().is_terminal() {", "if false {", GATE),
    ("main: the gate stays behind", "gateway/src/main.rs", "    if with_parent {", "    if with_parent && false {", GATE),
    ("console: endless guesses", "gateway/src/console.rs", "*count >= FAILURES_ALLOWED", "*count >= u32::MAX", GATE),
    ("upstream: every error means that nothing happened", "gateway/src/upstream.rs", "return Err(if refused {", "return Err(if refused || true {", GATE),
    ("upstream: a time-out means that nothing happened", "gateway/src/upstream.rs", "matches!(status, 400 |", "matches!(status, 502 | 504 | 408 | 400 |", GATE),
    ("upstream: a stuck program stays", "gateway/src/upstream.rs", ">= LATE_ALLOWED", ">= i64::MAX", GATE),
    ("config: keys may travel in the clear", "gateway/src/config.rs", "!server.allow_http && !is_private_route(url)", "false", GATE),
    ("report: the log is not read again", "gateway/src/report.rs", "let checked = engine.read_log(store::verify_log);", "let checked: Result<(i64, String), String> = Ok((0, String::new()));", GATE),
    ("report: a replay forgets the person's yes", "gateway/src/report.rs", "yes.reasons = Some(engine.rules.decide(&facts, &settings).asks());", "yes.reasons = None;", GATE),
    ("report: what slipped through is not shown", "gateway/src/report.rs", "if slipped > 0 {", "if slipped > 9999 {", GATE),
    ("upstream: programs see every secret", "gateway/src/upstream.rs", ".env_clear()", "", GATE),
    ("rules: a web form may add a supplier", "core/policies/rules.cedar", "!(context has added_by) && context has added_by_other };", "false };", CORE),
    ("rules: a payment may repeat without a yes", "core/policies/rules.cedar", "when { context.repeats };", "when { false };", CORE),
    ("rules: a date that nobody can read is fine", "core/policies/rules.cedar", "when { context.date_unreadable };", "when { false };", CORE),
    ("rules: a link may stand next to customer data", "core/policies/rules.cedar", "context.private_found && context.link_outside", "context.private_found && context.link_outside && false", CORE),
    ("rules: a link after reading customer data is fine", "core/policies/rules.cedar", "context.task_read_private && context.link_outside", "context.task_read_private && context.link_outside && false", CORE),
    ("rules: two people with one name are one customer", "core/policies/rules.cedar", 'context.destination == "customer" && context.contact_in_doubt &&', 'context.destination == "customer" && context.contact_in_doubt && false &&', CORE),
    ("engine: any name counts as staff", "gateway/src/engine.rs", "let is_staff = |name: &String| s.staff.iter().any(|one| one.trim().to_lowercase() == name.to_lowercase());", "let is_staff = |_: &String| true;", GATE),
    ("engine: one of two rows from staff is enough", "gateway/src/engine.rs", "let added_by = if others.is_empty() { staff", "let added_by = if true { staff", GATE),
    ("engine: a standing order counts once", "gateway/src/engine.rs", ".any(values::repeats);", ".any(|_| false);", GATE),
    ("engine: an odd date means today", "gateway/src/engine.rs", "facts.date_unreadable = due.is_err();", "facts.date_unreadable = false;", GATE),
    ("engine: a later payment is forgotten", "gateway/src/engine.rs", "w.goes_out_on(event, day)?;", "let _ = day;", GATE),
    ("engine: a later payment counts only today", "gateway/src/engine.rs", "sent_around(w, to, due.unwrap_or_default(), now)?", "sent_around(w, to, None, now)?", GATE),
    ("engine: the bank's day is ours", "gateway/src/engine.rs", "today - 1..=today + 1", "today..=today", GATE),
    ("engine: the screen adds up another day", "gateway/src/engine.rs", 'sent_around(w, t, request["due"].as_i64(), now)', "sent_around(w, t, None, now)", GATE),
    ("engine: a standing order needs no password", "gateway/src/engine.rs", ' || request["facts"]["repeats"] == json!(true)', "", GATE),
    ("engine: a card that is almost the same will do", "gateway/src/engine.rs", "exact.or_else(|| alike.next().filter(|_| alike.next().is_none()))", "exact.or_else(|| alike.next())", GATE),
    ("engine: an order that is almost the same will do", "gateway/src/engine.rs", "rows.retain(|r| number(r).as_deref() == Some(order.trim()));", "", GATE),
    ("engine: a card goes out as the agent wrote it", "gateway/src/engine.rs", "exact(&tool.card, json!(written));", "let _ = written;", GATE),
    ("engine: an order goes out as the agent wrote it", "gateway/src/engine.rs", "exact(&tool.order, order.number.clone());", "let _ = order;", GATE),
    ("engine: one card has two names for the limit", "gateway/src/engine.rs", "if credit { card.clone() } else { plain(card) }", "card.clone()", GATE),
    ("engine: a processor's link may hold everything", "gateway/src/engine.rs", "|| self.config.processors.iter().any(|p| known(&p.destinations) && covered(&p.fields))", "|| self.config.processors.iter().any(|p| known(&p.destinations))", GATE),
    ("engine: an address that an agent wrote is the customer's", "gateway/src/engine.rs", "if wrote_contact(w, &address)? && ", "if wrote_contact(w, &address)? && false && ", GATE),
    ("engine: a known address is no longer the customer's", "gateway/src/engine.rs", "&& !w.customers_with_contact(&address)?.contains(customer) {", "{", GATE),
    ("engine: an address in two halves is not noticed", "gateway/src/engine.rs", "marks.extend(contact_mark(&address));", "let _ = address;", GATE),
    ("engine: a country code makes another number", "gateway/src/engine.rs", "&name[long.saturating_sub(8)..]", "&name", GATE),
    ("engine: a customer is never in doubt", "gateway/src/engine.rs", "facts.contact_in_doubt |= w.is_doubted(customer)?;", "let _ = w.is_doubted(customer)?;", GATE),
    ("store: one customer has many addresses", "gateway/src/store.rs", "&& known.is_disjoint(&now) {", "&& known.is_disjoint(&now) && false {", GATE),
    ("store: any second address is in doubt", "gateway/src/store.rs", "&& known.is_disjoint(&now) {", "{", GATE),
    ("link: what cannot be read is ours", "gateway/src/link.rs", '!Address::read(&format!("https://{place}")).is_some_and(|address| ours(&address));', 'Address::read(&format!("https://{place}")).is_some_and(|address| !ours(&address));', GATE),
    ("link: a sign written as a code is not seen", "gateway/src/link.rs", "without_codes(text).chars()", "text.chars()", GATE),
    ("link: a code inside a code is not seen", "gateway/src/link.rs", "for _ in 0..3 {", "for _ in 0..1 {", GATE),
    ("link: hidden letters break a name", "gateway/src/link.rs", "|| !is_hidden(*c))", "|| true)", GATE),
    ("link: the end of a line ends a link", "gateway/src/link.rs", ".chain(after_slashes(joined))", "", GATE),
    ("link: a bare name is no link", "gateway/src/link.rs", ".chain(without_slashes(&text))", "", GATE),
    ("link: a message that is ready to send is no link", "gateway/src/link.rs", ".chain(ready_to_send(&text))", "", GATE),
    ("link: a comma ends the name of a place", "gateway/src/link.rs", r'"/\\?#<>[]^|".contains(c)', r'"/\\?#<>[]^|,".contains(c)', GATE),
    ("link: encoded text is not read", "gateway/src/link.rs", "decoded(text).iter().any(|text| {", "decoded(text).iter().take(1).any(|text| {", GATE),
    ("values: a month has 31 days", "gateway/src/values.rs", "2 => 28 + i64::from(leap),", "2 => 31 + i64::from(leap),", GATE),
    ("values: a sign can mean no", "gateway/src/values.rs", '"" | "0" | "false"', '"" | "-" | "0" | "false"', GATE),
    ("upstream: a payment is sent twice", "gateway/src/upstream.rs", "if !again {", "if false {", GATE),
    ("upstream: a question is not asked again", "gateway/src/upstream.rs", "if !again {", "if true {", GATE),
    ('config: a dash can be a member of staff', 'gateway/src/doubt.rs', '(letters < 2 && signs < 3) || ', '', GATE),
    ("report: no list of staff is fine", "gateway/src/report.rs", "config.suppliers.as_ref().is_none_or(|s| !s.staff.is_empty()),", "true,", GATE),
    ('report: a date that nobody checks is fine', 'gateway/src/report.rs', 'Some((name, t.unmarked_date()?))', 'Some((name, t.unmarked_date().filter(|_| false)?))', GATE),
    ("report: customers may be told apart by name", "gateway/src/report.rs", "!config.tools.values().any(by_name),", "!config.tools.values().any(by_name) || true,", GATE),
    ("terminal: a strange name is not marked", "gateway/src/terminal.rs", "(_, Some(other)) =>", "(_, Some(other)) if false =>", GATE),
    ("terminal: another day is not explained", "gateway/src/terminal.rs", 'if request["later"] != json!(true)', 'if true || request["later"] != json!(true)', GATE),
    ("browser: a strange name is not marked", "app/app.js", ": facts.added_by_other ? [", ": false ? [", GATE),
    ("browser: another day is not explained", "app/app.js", "${later ? '", "${false ? '", GATE),
    ("main: a search for an address gets no hint", "gateway/src/main.rs", "!t.contact.is_empty() && !t.looks_things_up", "false && !t.contact.is_empty() && !t.looks_things_up", GATE),
    ("engine: data that an agent moved belongs to both", "gateway/src/engine.rs", "w.agent_moved(&values::as_texts(&run_args))?;", "", GATE),
    ("engine: two halves far apart are not noticed", "gateway/src/engine.rs", "MOST_PAIRS: usize = 10_000", "MOST_PAIRS: usize = 40", GATE),
    ("engine: a phone number written differently is another", "gateway/src/engine.rs", "if is_phone { contact_mark(&address) }", "if is_phone { Some(address) }", GATE),
    ("link: a very long name is cut off", "gateway/src/link.rs", "None if text.chars().nth(LONGEST).is_some() => return UNREADABLE,", "None if text.chars().nth(LONGEST).is_some() => LONGEST,", GATE),
    ("link: a computer's number is no place", "gateway/src/link.rs", "any(|c| c == ':') { UNREADABLE }", "any(|c| c == ':') { \"\" }", GATE),
    ("link: one large number is no place", "gateway/src/link.rs", "if two { long != 1 } else { dotted || numbered }", "if two { long != 1 } else { dotted }", GATE),
    ("link: a tab ends a link", "gateway/src/link.rs", """.replace(['\\t', '\\r'], "")""", "", GATE),
    ("link: a text message that is ready to send is no link", "gateway/src/link.rs", "link.contains(['?', '&']).then_some", "false.then_some", GATE),
    ("link: a sign in front hides a name", "gateway/src/link.rs", "name[start.map_or(0, |(at, sign)| at + sign.len_utf8())..]", "name[0..]", GATE),
    ("link: a new ending is no ending", "gateway/src/link.rs", "    known || room\n", "    let _ = room;\n    known\n", GATE),
    ("link: initials are a place", "gateway/src/link.rs", "&& (!says_more || (initials && !known && digits <= 5 && path.chars().count() < 20))", "&& false", GATE),
    ("values: 98200.0 is another number than 98200", "gateway/src/values.rs", "Some(f) if number.is_f64()", "Some(f) if false && number.is_f64()", GATE),
    ("config: a comment needs a destination", "gateway/src/config.rs", '|| tool.may_have_no_destination, "destination"', ', "destination"', GATE),
    ("report: a name is a customer number", "gateway/src/report.rs", "is_name(c) || ", "", GATE),
    ("link: another sign hides the @", "gateway/src/link.rs", "if place.is_empty() { None } else { behind_a_sign", "if true { None } else { behind_a_sign", GATE),
    ("link: a gap inside quotes ends a link", "gateway/src/link.rs", "rest.find(|c| slash(c) || c == quote)", "rest.find(|c: char| slash(c) || c == quote || c.is_whitespace())", GATE),
    ("link: a text that is only a link ends at a gap", "gateway/src/link.rs", "None if !text.contains('\\n') => End::Text,", "None if false => End::Text,", GATE),
    ("link: initials hide a new ending", "gateway/src/link.rs", "digits <= 5 && path.chars().count() < 20", "path.len() < 1000", GATE),
    ("link: a question hides what follows it", "gateway/src/link.rs", "rest = next;", "let _ = next; break;", GATE),
    ("link: very many parts are no place", "gateway/src/link.rs", "return true; // no word has so many parts", "return false; // no word has so many parts", GATE),
    ("link: H.No:12 is a place", "gateway/src/link.rs", "if path.is_empty() || (short", "if (short", GATE),
    ('engine: a comment moves nothing', 'gateway/src/engine.rs', 'if stays || places.iter().all(|place| place.trim().is_empty()) {', 'if stays || tool.action != Action::SendOut {', GATE),
    ("engine: a phone number in three parts is not noticed", "gateway/src/engine.rs", "for run in numbers.windows(3).chain(numbers.windows(4)) {", "for run in numbers.windows(2) {", GATE),
    ('report: a shell is fine', 'gateway/src/report.rs', 'need(c.no_shell_or_browser, shell', 'need(true || c.no_shell_or_browser, shell', GATE),
    ('report: another way to pay is fine', 'gateway/src/report.rs', 'need(c.no_other_way_to_pay, ', 'need(true || c.no_other_way_to_pay, ', GATE),
    ('report: an open supplier file is fine', 'gateway/src/report.rs', 'need(c.supplier_file_is_protected, ', 'need(true || c.supplier_file_is_protected, ', GATE),
    ('report: a missing limit is fine', 'gateway/src/report.rs', 'need(config.limit().is_some(), ', 'need(true || config.limit().is_some(), ', GATE),
    ('report: fields that nobody listed is fine', 'gateway/src/report.rs', 'need(c.private_fields_are_listed, ', 'need(true || c.private_fields_are_listed, ', GATE),
    ('report: a file is fine', 'gateway/src/report.rs', 'Some((name, t.unmarked_file()?))', 'Some((name, t.unmarked_file().filter(|_| false)?))', GATE),
    ('report: a database is fine', 'gateway/src/report.rs', 'need(c.no_direct_database_access, ', 'need(true || c.no_direct_database_access, ', GATE),
    ('report: overwriting is fine', 'gateway/src/report.rs', 'need(c.overwrites_count_as_deletes, ', 'need(true || c.overwrites_count_as_deletes, ', GATE),
    ('report: a gate that forgets is fine', 'gateway/src/report.rs', 'config.gate.task_hours.is_none() || c.agents_forget_after_task_hours,', 'true || c.agents_forget_after_task_hours,', GATE),
    ('doubt: saving is not overwriting', 'gateway/src/doubt.rs', '"UPSERT", "SAVE", "PUT"];', '"UPSERT", "UPSERT", "UPSERT"];', GATE),
    ('main: what nobody reads holds up the gate', 'gateway/src/main.rs', 'std::thread::spawn(move || std::io::stdout().write_all(state.as_bytes()));', 'let _ = std::io::stdout().write_all(state.as_bytes());', GATE),
    ('report: a mailbox that nobody spoke about is fine', 'gateway/src/report.rs', 't.private.is_empty() && t.may_hold_customer_data.is_none();', 't.private.is_empty() && false;', GATE),
    ('report: a chat with customers holds none of their data', 'gateway/src/report.rs', 't.label <= Label::Customer && t.private.is_empty()', 't.label <= Label::Outside && t.private.is_empty()', GATE),
    ('link: a Chinese dot is no dot', 'gateway/src/link.rs', "out.push(if dot { '.' } else { c });", "out.push(if dot && false { '.' } else { c });", GATE),
    ('rules: a question does not say that it leaves the company', 'core/policies/rules.cedar', '@reason("This goes outside the company, and this task has read', '@reason("This task has read', GATE),
    ('report: a cleanup job is fine', 'gateway/src/report.rs', 'need(c.no_cleanup_job_outside_the_gate, ', 'need(true || c.no_cleanup_job_outside_the_gate, ', GATE),
    ('report: no private fields is fine', 'gateway/src/report.rs', 'need(all.iter().any(|(_, t)| !t.private.is_empty()), ', 'need(true || all.iter().any(|(_, t)| !t.private.is_empty()), ', GATE),
    ("report: a tool in the agent's program is fine", 'gateway/src/report.rs', '\n        !connected.iter().any(|(name, _)| engine.is_sdk(name)),', '\n            true || !connected.iter().any(|(name, _)| engine.is_sdk(name)),', GATE),
    ('report: another way to refund is fine', 'gateway/src/report.rs', '\n                c.no_other_way_to_refund,', '\n            true || c.no_other_way_to_refund,', GATE),
    ('report: payments elsewhere is fine', 'gateway/src/report.rs', '\n                c.all_payments_pass_the_gate,', '\n            true || c.all_payments_pass_the_gate,', GATE),
    ('report: a side effect is fine', 'gateway/src/report.rs', '\n                c.no_tool_sends_data_as_a_side_effect,', '\n            true || c.no_tool_sends_data_as_a_side_effect,', GATE),
    ("report: the model's provider is fine", 'gateway/src/report.rs', '\n                c.model_provider_is_approved,', '\n            true || c.model_provider_is_approved,', GATE),
    ('report: watching is as good as stopping', 'gateway/src/report.rs', 'Mode::Watch => why.push("It is only being watched, so it stops nothing.".into()),', 'Mode::Watch => {}', GATE),
    ('report: nothing to protect is fine', 'gateway/src/report.rs', 'return [format!("No agent has {what} here, so Kept protects nothing yet.")].into_iter().chain(wrong_types).collect();', 'let _ = what;\n        return wrong_types.collect();', GATE),
    ('report: any chat can be from staff', 'gateway/src/report.rs', '&& !t.only_staff_can_write', '&& t.only_staff_can_write', GATE),
    ('report: a chat matters without new accounts', 'gateway/src/report.rs', 'filter(|(_, t)| adds_accounts && ', 'filter(|(_, t)| (adds_accounts || true) && ', GATE),
    ('report: gmail.com can be ours', 'gateway/src/report.rs', 'doubt::shared_places(&config.company, &config.processors).iter()', 'doubt::shared_places(&config.company, &config.processors).iter().take(0)', GATE),
    ('report: a wrong type is fine', 'gateway/src/report.rs', '    why.extend(wrong_types);\n', '    drop(wrong_types);\n', GATE),
    ('report: a wrong type hides behind no payment tool', 'gateway/src/report.rs', '.into_iter().chain(wrong_types).collect();', '.into_iter().chain(wrong_types.take(0)).collect();', GATE),
    ('report: other arguments are fine', 'gateway/src/report.rs', 'connected.iter().flat_map(|(name, tool)| doubt::not_looked_at', 'connected.iter().take(0).flat_map(|(name, tool)| doubt::not_looked_at', GATE),
    ('report: a field that is never there is fine', 'gateway/src/report.rs', 'Promise::P4 => (&tool.private,', 'Promise::P4 if false => (&tool.private,', GATE),
    ('report: a staff field that is never there is fine', 'gateway/src/report.rs', 'Promise::P1 if tool.label == Label::Staff =>', 'Promise::P1 if false && tool.label == Label::Staff =>', GATE),
    ('report: a field is missing before anything came back', 'gateway/src/report.rs', 'Ok(None) => return None, // nothing came back yet', 'Ok(None) => BTreeSet::new(),', GATE),
    ('report: nobody needs to sign the list', 'gateway/src/report.rs', 'if c.confirmed_by.trim().is_empty() || ', 'if ', GATE),
    ('report: any text is a date', 'gateway/src/report.rs', 'return Some("The date on the coverage list is not a date. Write confirmed_on like 2027-02-01.".into());', 'return None;', GATE),
    ('report: a date in the future is fine', 'gateway/src/report.rs', 'if day > today + 1 {', 'if day > today + 1_000_000 {', GATE),
    ('report: the list never grows old', 'gateway/src/report.rs', 'if day < today - 366 {', 'if day < today - 1_000_000 {', GATE),
    ('report: a tool that came later is fine', 'gateway/src/report.rs', 'tool.approved_at >= looked_until', 'tool.approved_at >= i64::MAX', GATE),
    ('report: time zones make the list old', 'gateway/src/report.rs', 'let looked_until = (day + 1) * DAY + DAY / 2;', 'let looked_until = day * DAY;', GATE),
    ('report: a damaged log is fine', 'gateway/src/report.rs', '    why.extend(engine.trouble());\n', '', GATE),
    ('doubt: a currency can be waved through', 'gateway/src/doubt.rs', 'let may_be_wrong = tool.currency.is_some();', 'let may_be_wrong = true;', GATE),
    ("doubt: a person's answer does not count", 'gateway/src/doubt.rs', 'let checked = tool.checked.contains(path);', 'let checked = false;', GATE),
    ('doubt: a harmless name needs nobody', 'gateway/src/doubt.rs', 'None if !checked && !has_its_own_reason =>', 'None if false && !checked && !has_its_own_reason =>', GATE),
    ('doubt: a second account sounds harmless', 'gateway/src/doubt.rs', 'if pays_account && is_account(path) {', 'if false && pays_account && is_account(path) {', GATE),
    ('doubt: a refund to elsewhere sounds harmless', 'gateway/src/doubt.rs', 'if tool.action == Action::Refund && is_account(path) {', 'if false {', GATE),
    ('doubt: a fee sounds harmless', 'gateway/src/doubt.rs', 'if moves_money && is_amount(path) {', 'if false {', GATE),
    ('doubt: a blind copy sounds harmless', 'gateway/src/doubt.rs', 'if tool.action == Action::SendOut && is_place(path) {', 'if false {', GATE),
    ('doubt: a footer sounds harmless', 'gateway/src/doubt.rs', 'if tool.action == Action::SendOut && is_text(path) {', 'if false {', GATE),
    ('doubt: the name of a tool says nothing', 'gateway/src/doubt.rs', 'sounds(Pay, format!("its name says {word}"));', 'let _ = word;', GATE),
    ('doubt: a reading word does not count', 'gateway/src/doubt.rs', '            Some(word) if READS.contains(&word) => Some(true),\n', '', GATE),
    ('doubt: an address carries nothing', 'gateway/src/doubt.rs', 'if let Some(path) = argument(is_web_address) {', 'if let Some(path) = argument(is_web_address).filter(|_| false) {', GATE),
    ("doubt: the server's hints are not read", 'gateway/src/doubt.rs', 'if hint("destructiveHint") == Some(true) ||', 'if false && hint("destructiveHint") == Some(true) ||', GATE),
    ('doubt: is_not does not count', 'gateway/src/doubt.rs', '&& !tool.is_not.contains(&action)', '', GATE),
    ("doubt: a country's ending can be ours", 'gateway/src/doubt.rs', '    ending || in_many_countries', '    in_many_countries', GATE),
    ('doubt: one address at gmail.com is for everybody', 'gateway/src/doubt.rs', 'return false; // one address', 'return true; // one address', GATE),
    ('config: only_staff_can_write for any tool', 'gateway/src/config.rs', 'if tool.only_staff_can_write && tool.label != Label::Staff {', 'if false {', GATE),
    ('engine: a changed amount is another question', 'gateway/src/engine.rs', 'let about = tool.map(|t| self.asks_about(t, &run_args)).unwrap_or_default();', "let about: BTreeSet<(&'static str, String)> = BTreeSet::new();", GATE),
    ('engine: a no lasts for ever', 'gateway/src/engine.rs', 'w.refused_about(agent, one, noes_since)', 'w.refused_about(agent, one, 0)', GATE),
    ('engine: a no is forgotten at once', 'gateway/src/engine.rs', 'w.refused_about(agent, one, noes_since)', 'w.refused_about(agent, one, now)', GATE),
    ('engine: an account written with gaps is another one', 'gateway/src/engine.rs', 'let name = Some(plain(&value)).filter(', 'let name = Some(value.clone()).filter(', GATE),
    ('engine: a no is not about addresses', 'gateway/src/engine.rs', 'about.extend(self.reaches(tool, args).into_iter().map(', 'about.extend(self.reaches(tool, args).into_iter().take(0).map(', GATE),
    ('engine: a no is not about items', 'gateway/src/engine.rs', 'let given = tool.items.iter().filter_map(', 'let given = tool.items.iter().take(0).filter_map(', GATE),
    ('engine: a no is not about orders', 'gateway/src/engine.rs', '("order", &tool.order)] {', '("order", &None)] {', GATE),
    ('engine: noes do not add up', 'gateway/src/engine.rs', 'now - HOUR)? >= NOES', 'now - HOUR)? >= NOES * 1000', GATE),
    ('engine: noes add up for ever', 'gateway/src/engine.rs', 'if w.refusals(&request.agent, now - HOUR)?', 'if w.refusals(&request.agent, 0)?', GATE),
    ('engine: a closed agent can ask', 'gateway/src/engine.rs', 'if w.closed_since(agent)?.is_some() {', 'if false {', GATE),
    ('engine: closing is not in the log', 'gateway/src/engine.rs', 'w.log(now, "closed", &request.agent, "", "", &json!({ "noes": NOES }))?;', '', GATE),
    ('engine: opening is not in the log', 'gateway/src/engine.rs', 'w.log(now, "opened", agent, "", "", &json!({ "by": staff })).map(drop)', 'let _ = (now, staff);\n            Ok(())', GATE),
    ('engine: a draft stands above a payment', 'gateway/src/engine.rs', '            all.sort_by_key(|a| match', '            all.clone().sort_by_key(|a| match', GATE),
    ('engine: an empty answer counts as a record', 'gateway/src/engine.rs', 'map.values().filter(|v| scalar(v).is_some()).count() >= 2 ||', 'true ||', GATE),
    ('engine: nobody writes down which fields came', 'gateway/src/engine.rs', 'if !name.starts_with("kept.") && result.get("isError")', 'if false && !name.starts_with("kept.") && result.get("isError")', GATE),
    ("store: one agent's no is everybody's", 'gateway/src/store.rs', 'WHERE agent = ?1 AND mark = ?2 AND at > ?3 ORDER BY', 'WHERE ?1 = ?1 AND mark = ?2 AND at > ?3 ORDER BY', GATE),
    ('store: opening keeps the old noes', 'gateway/src/store.rs', 'let refused = self.run("DELETE FROM refused WHERE agent = ?1", [agent])?;', 'let refused = 0;', GATE),
    ('store: opening keeps the refused request', 'gateway/src/store.rs', "SET status = 'expired', request = '{}' WHERE agent = ?1 AND status = 'no'", "SET status = 'expired', request = '{}' WHERE agent = ?1 AND status = 'nothing'", GATE),
    ('store: tidying opens an agent', 'gateway/src/store.rs', 'self.run("DELETE FROM refused WHERE at < ?1", [waiting_since])?;', 'self.run("DELETE FROM closed WHERE at > ?1", [waiting_since])?;', GATE),
    ('terminal: any word opens an agent', 'gateway/src/terminal.rs', '"open" => {', '_ if !answer.is_empty() => {', GATE),
    ('terminal: a closed agent is not mentioned', 'gateway/src/terminal.rs', 'held.closed_at.is_some() && !left.contains(&key(held))', 'held.closed_at.is_some() && false && !left.contains(&key(held))', GATE),
    ('app: a closed agent is not mentioned', 'app/app.js', 'if (moved) held.replaceChildren(...agents.map(heldBack));', 'if (moved) held.replaceChildren();', GATE),
    ('app: a new payment goes to the end', 'app/app.js', 'else if (below) below.before(el);', '', GATE),
    ('app: a card that moved down takes a yes', 'app/app.js', 'if (added || changed) old.hold(!added);', 'if (changed) old.hold(!added);', GATE),
    ('app: every yes looks alike', 'app/app.js', 'goAhead(facts))', "'Yes, do it')", GATE),
    ('app: the page forgets which agent', 'app/app.js', "await ask('ask-again', { agent });", "await ask('ask-again', {});", GATE),
    ('console: the check does not show the unit', 'gateway/src/main.rs', 'filter(|(_, t)| moves_money(t))', 'filter(|(_, t)| moves_money(t) && false)', GATE),
    ('values: a date is one day off', 'gateway/src/values.rs', 'while start(year) > day {', 'while start(year) >= day {', GATE),
    ('engine: every address looks the same as its letters', 'gateway/src/engine.rs', 'return others.into_iter().map(|place| one_place(place)).collect();', 'return others.into_iter().map(|place| plain(place)).collect();', GATE),
    ('engine: a no is about our own archive', 'gateway/src/engine.rs', '        if !others.is_empty() {\n            return others.into_iter()', '        if !others.is_empty() {\n            return own.into_iter().chain(others)', GATE),
    ('engine: a kind of thing is a thing', 'gateway/src/engine.rs', '.product::<usize>() <= 1000', '.product::<usize>() <= 0', GATE),
    ('engine: a list is another item', 'gateway/src/engine.rs', 'names.iter().map(|name| one_path(name)).filter(|name| !name.is_empty()).collect::<BTreeSet<String>>()', 'names.iter().map(|name| format!("{} {}", value.is_array(), one_path(name))).filter(|name| !name.is_empty()).collect::<BTreeSet<String>>()', GATE),
    ('engine: a path is only text', 'gateway/src/engine.rs', 'values::same(&path_of(&text).join("/"))', 'values::same(&text)', GATE),
    ('engine: an escaped path is another one', 'gateway/src/engine.rs', '    let text = percent_encoding::percent_decode_str(text).decode_utf8_lossy();\n    values::same', '    values::same', GATE),
    ('engine: a no beats a later yes', 'gateway/src/engine.rs', 'noes_since = noes_since.max(a.answered_at.unwrap_or(0));', 'let _ = &mut noes_since;', GATE),
    ('engine: any yes beats a no', 'gateway/src/engine.rs', 'noes_since = noes_since.max(a.answered_at.unwrap_or(0));', 'noes_since = now;', GATE),
    ('engine: a no is as long as a yes', 'gateway/src/engine.rs', 'Some(a) if a.status == "no" && a.answered_at.unwrap_or(a.at) > noes_since', 'Some(a) if a.status == "no" && minutes(&a) < self.settings.approval_valid_minutes', GATE),
    ('store: tidying shortens a no', 'gateway/src/store.rs', 'WHERE status = \'no\' AND answered_at < ?1", [waiting_since])', 'WHERE status = \'no\' AND answered_at < ?1", [answered_since])', GATE),
    ('engine: a new approval keeps the old fields', 'gateway/src/engine.rs', 'store.work(|w| approved.iter().try_for_each(', 'store.work(|w| approved.iter().take(0).try_for_each(', GATE),
    ('engine: private data is not written down', 'gateway/src/engine.rs', 'seen.extend(others.into_iter().filter(|field| doubt::is_personal(field)).take(20));', 'let _ = others;', GATE),
    ('engine: what is private already counts again', 'gateway/src/engine.rs', 'filter(|(key, _)| !tool.private.contains(*key) && !tool', 'filter(|(key, _)| !tool', GATE),
    ('report: customer data that nobody listed is fine', 'gateway/src/report.rs', '    why.extend(all.iter().filter_map(|(name, tool)| not_listed(engine, promise, name, tool)));\n', '', GATE),
    ('report: a mailbox needs a list of fields', 'gateway/src/report.rs', 'promise != Promise::P4 || tool.may_hold_customer_data == Some(true)', 'promise != Promise::P4', GATE),
    ('report: a tool that keeps things is fine', 'gateway/src/report.rs', 'if matches!(promise, Promise::P1 | Promise::P4) {', 'if false {', GATE),
    ('report: yen can have two decimals', 'gateway/src/report.rs', 'filter(|(_, t)| t.amount_in_smallest_unit)', 'filter(|(_, t)| t.amount_in_smallest_unit && false)', GATE),
    ('report: decimals matter without a smallest unit', 'gateway/src/report.rs', 'filter(|(_, t)| t.amount_in_smallest_unit)', 'filter(|(_, t)| t.amount_in_smallest_unit || true)', GATE),
    ('report: a lookup that came later is fine', 'gateway/src/report.rs', '|| engine.lookups().any(|one| one == *name)', '', GATE),
    ('config: an argument can stand where nobody looks', 'gateway/src/config.rs', 'self.check_roles(tool)?;', '', GATE),
    ('config: an agent can be a member of staff', 'gateway/src/config.rs', 'doubt::is_nobody(name) || is_agent(name)', 'doubt::is_nobody(name)', GATE),
    ('doubt: a web form is a person', 'gateway/src/doubt.rs', 'all.iter().all(|word| NOBODY.contains(&word.as_str()))', 'false', GATE),
    ('doubt: Jan Bot is a bot', 'gateway/src/doubt.rs', 'all.iter().all(|word| NOBODY.contains(&word.as_str()))', 'all.iter().any(|word| NOBODY.contains(&word.as_str()))', GATE),
    ('doubt: a copy can be a text', 'gateway/src/doubt.rs', 'is_reader(path) && !is_text(path)', 'false && is_reader(path) && !is_text(path)', GATE),
    ("doubt: a mail's body is a reader", 'gateway/src/doubt.rs', 'is_reader(path) && !is_text(path)', 'is_reader(path)', GATE),
    ('doubt: the last word beats the first', 'gateway/src/doubt.rs', 'Some(end.is_some() && THINGS.contains(&word))', 'Some(end.is_some())', GATE),
    ('doubt: the inside of an argument is not read', 'gateway/src/doubt.rs', 'std::iter::once(path.to_owned()).chain(inside(definition, path))', 'std::iter::once(path.to_owned())', GATE),
    ('doubt: a shared description is not read', 'gateway/src/doubt.rs', 'if argument.to_string().contains("\\"$ref\\"") {', 'if false {', GATE),
    ('doubt: an export goes nowhere', 'gateway/src/doubt.rs', '(!reads || is_mail || has(&["EXPORT"]).is_some())', '(!reads || is_mail)', GATE),
    ('doubt: a payment is also a message', 'gateway/src/doubt.rs', 'filter(|_| !moves_money && (', 'filter(|_| (', GATE),
    ('doubt: any server text is a field name', 'gateway/src/doubt.rs', 'simple && (holds(', '(holds(', GATE),
    ('doubt: a phone number belongs to one person', 'gateway/src/doubt.rs', '\n        && !holds(field, &["PHONE", "MOBILE", "CONTACT"], &[])', '', GATE),
    ('terminal: a second person ends the watch', 'gateway/src/terminal.rs', 'Err(why) => person.say(&why),\n                }', 'Err(why) => return Err(why),\n                }', GATE),
    ('app: the last one to come is held first', 'app/app.js', 'for (const id of order) {', 'for (const id of shown.keys()) {', GATE),
    ('app: a line about an agent takes a double click', 'app/app.js', '    if (opened) rest(button);\n', '', GATE),
    ('app: a card that changes all the time takes no no', 'app/app.js', 'buttons.slice(0, onlyYes ? 1 : 2)', 'buttons.slice(0, 2)', GATE),
    ('app: a new card takes a no at once', 'app/app.js', 'el.hold(old && !added && !moved);', 'el.hold(!added && !moved);', GATE),
    ('engine: a processor is asked about for ever', 'gateway/src/engine.rs', 'let is_own = |a: &Address| self.config.company.destinations.iter()', 'let is_own = |a: &Address| self.config.company.destinations.iter().chain(self.config.processors.iter().flat_map(|p| &p.destinations))', GATE),
    ('engine: a question about a link is about nothing', 'gateway/src/engine.rs', 'links.borrow_mut().insert(place.whole().to_owned());', 'let _ = place.whole();', GATE),
    ('engine: a hidden copy is not in the no', 'gateway/src/engine.rs', '        places.extend(values::all_text(args).iter().flat_map(|text| hidden_copies(text)));\n        let (own, others)', '        let (own, others)', GATE),
    ('engine: a name before an address makes another one', 'gateway/src/engine.rs', 'let people = address::people(text).into_iter().collect::<Vec<_>>().join(" ").to_lowercase();', 'let people = String::new();', GATE),
    ('engine: a dot after a host makes another one', 'gateway/src/engine.rs', "host.trim_end_matches('.').to_lowercase()", 'host.to_lowercase()', GATE),
    ('engine: names in the keys are forgotten', 'gateway/src/engine.rs', 'let names = if leaves.is_empty() { values::all_text(value) } else { leaves };', 'let names = leaves;', GATE),
    ('engine: one of our own pages is no record', 'gateway/src/engine.rs', 'if stays || places.iter()', 'if (stays && false) || places.iter()', GATE),
    ('engine: a mail to a colleague is a record', 'gateway/src/engine.rs', '&& places.iter().any(|place| place.contains("://"));', '&& places.iter().any(|_| true);', GATE),
    ('engine: a list is not in the record', 'gateway/src/engine.rs', 'if !v.is_boolean() && !values::leaves(v).iter().all(|text| text.trim().is_empty()) {', 'if v.is_number() || v.as_str().is_some_and(|text| !text.trim().is_empty()) {', GATE),
    ('engine: a yes or no is a private value', 'gateway/src/engine.rs', 'if !v.is_boolean() && !values', 'if !values', GATE),
    ('engine: a stranger names the fields', 'gateway/src/engine.rs', 'if tool.label >= Label::System {', 'if tool.label >= Label::Unknown {', GATE),
    ('engine: what outsiders wrote is in the record', 'gateway/src/engine.rs', ' && !tool.outside_fields.contains(*key)', '', GATE),
    ('store: an old yes is forgotten', 'gateway/src/store.rs', "status IN ('waiting', 'yes', 'no', 'expired') ORDER BY", "status IN ('waiting', 'yes', 'no') ORDER BY", GATE),
    ('doubt: changing bank details is a look', 'gateway/src/doubt.rs', '            Some("CHANGE") => Some(matches!(end, Some("HISTORY" | "LOG" | "LIST"))),\n', '            Some("CHANGE") => Some(end.is_some()),\n', GATE),
    ('doubt: verify and pay only verifies', 'gateway/src/doubt.rs', '["AND", "OR", "THEN"].contains(&word.as_str())', 'word.is_empty()', GATE),
    ('doubt: a mailed report stays here', 'gateway/src/doubt.rs', '(!reads || is_mail || has(', '(!reads || has(', GATE),
    ('doubt: a number is nobody', 'gateway/src/doubt.rs', '(letters < 2 && signs < 3)', '(letters < 2)', GATE),
    ('config: our own bank must be a supplier', 'gateway/src/config.rs', ' && !ours(path))', ')', GATE),
    ('config: every bank code can be waved through', 'gateway/src/config.rs', 'let ours = |path: &str| doubt::may_be_our_bank(path) && self', 'let ours = |path: &str| self', GATE),
    ('report: an order in the smallest unit is fine', 'gateway/src/report.rs', 'is_some_and(|o| o.total_in_smallest_unit)', 'is_some_and(|o| o.total_in_smallest_unit && false)', GATE),
    ('doubt: nobody can say that the decimals are right', 'gateway/src/doubt.rs', ' && !tool.checked.contains("decimals")', '', GATE),
    ('config: a payment can always refund the card', 'gateway/src/config.rs', '(tool.always_original_card || !tool.store_credit.is_empty())', '(false || !tool.store_credit.is_empty())', GATE),
    ('store: a corrected name is still wrong', 'gateway/src/store.rs', 'let looked = names.contains(&any_field(named));', 'let looked = names.iter().any(|name| name.starts_with(ANY_FIELD));', GATE),
]


def choose(wanted: list[str]) -> list[tuple]:
    """Those whose name holds one of these words, or that belong to one of these shares, such as "2/12"."""
    words, shares = [], set()
    for word in wanted:
        part, slash, of = word.partition("/")
        if not (slash and part.isdigit() and of.isdigit()):
            words.append(word)
            continue
        if not 1 <= int(part) <= int(of):
            raise SystemExit(f"{word} is no share. Write 1/{of} to {of}/{of}.")
        shares.update(range(int(part) - 1, len(BREAKS), int(of)))
    return [b for i, b in enumerate(BREAKS) if i in shares or any(word in b[0] for word in words)]


def main() -> int:
    chosen = choose(sys.argv[1:] or [""])
    if not chosen:
        raise SystemExit("No break has such a name.")
    copy = Path(tempfile.mkdtemp(prefix="kept-break-"))
    target = os.environ.get("BREAK_TARGET", str(copy / "target"))
    env = {**os.environ, "CARGO_TARGET_DIR": target, "CARGO_TERM_COLOR": "never", "CARGO_PROFILE_DEV_DEBUG": "0"}
    for part in ("Cargo.toml", "Cargo.lock", ".cargo", "core", "gateway", "app", "attacks", "docs"):
        source = ROOT / part
        (shutil.copytree if source.is_dir() else shutil.copy)(source, copy / part)
    for file in copy.rglob("*"):
        os.utime(file)  # A build folder that was used before must not think that it knows these.

    def tests(which: list[str]) -> subprocess.CompletedProcess:
        return subprocess.run(["cargo", "test", "--offline", *which], cwd=copy, env=env, capture_output=True, text=True, encoding="utf-8", errors="replace")

    missed = []
    try:
        for name, file, old, _, _ in chosen:
            found = (copy / file).read_text("utf-8").count(old)
            if found != 1:
                missed.append(name)
                print(f"?? {name}: the text to replace was found {found} times", flush=True)
        if missed:
            return 1
        # The door tests start this program.
        subprocess.run(["cargo", "build", "--quiet", "--offline", "-p", "keptgate", "--example", "tools"], cwd=copy, env=env, check=True)
        # If a test fails before anything is broken, it would "notice" every break.
        for which in (CORE, GATE):
            if any(b[4] is which for b in chosen) and (whole := tests(which)).returncode:
                print(f"The tests fail although nothing is broken:\n{whole.stdout[-3000:]}\n{whole.stderr[-3000:]}")
                return 1
        for name, file, old, new, which in chosen:
            path = copy / file
            before = path.read_text("utf-8")
            start = time.time()
            path.write_text(before.replace(old, new), "utf-8", newline="\n")
            done = tests(which)
            path.write_text(before, "utf-8", newline="\n")
            os.utime(path)
            built = "error[E" not in done.stderr and "could not compile" not in done.stderr
            noticed = done.returncode != 0 and built
            failed = [line.split()[1] for line in done.stdout.splitlines() if line.startswith("test ") and line.endswith("FAILED")]
            print(f"{'ok' if noticed else 'NOT NOTICED' if built else 'DOES NOT BUILD'}  {name}  ({time.time() - start:.0f} s) {', '.join(failed[:3])}", flush=True)
            if not noticed:
                missed.append(name)
            if not built:
                print("    " + next((line for line in done.stderr.splitlines() if line.startswith("error")), ""), flush=True)
        print(f"\n{len(chosen) - len(missed)} of {len(chosen)} breaks were noticed.")
    finally:
        shutil.rmtree(copy, ignore_errors=True)
    return 1 if missed else 0


if __name__ == "__main__":
    sys.exit(main())
