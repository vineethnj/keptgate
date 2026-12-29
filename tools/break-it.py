"""Breaks Kept on purpose, one way at a time, and checks that a test notices.

A test suite that never fails proves nothing. Run this after changing the rules or the gate:

    python tools/break-it.py            # all of them
    python tools/break-it.py engine     # only those whose name holds "engine"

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
CORE, GATE = ["-p", "keptgate-core"], ["-p", "keptgate", "--test", "attacks", "--test", "edges", "--test", "doors", "--lib"]
BREAKS = [
    ("core: a yes lifts a block", "core/src/lib.rs", "if top.verdict == Verdict::Ask\n", "if top.verdict != Verdict::Allow\n", CORE),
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
    ("engine: copies in the subject are not seen", "gateway/src/engine.rs", "places.extend(values::all_text(args).iter().flat_map(|text| hidden_copies(text)));", "let _ = hidden_copies;", GATE),
    ("engine: an outsider's note may hold records", "gateway/src/engine.rs", "let outside = outside || tool.outside_fields.contains(key);", "", GATE),
    ("engine: only the top of a note is outside", "gateway/src/engine.rs", "fields(v, outside || outside_fields.contains(key), outside_fields, each)", "fields(v, outside_fields.contains(key), outside_fields, each)", GATE),
    ("engine: errors are not labelled", "gateway/src/engine.rs", 'matches!(problem, Some("not sent" | "too large"))', "problem.is_some()", GATE),
    ("engine: a missing report means nothing was read", "gateway/src/engine.rs", "customers: private.then(|| unreported(event)).into_iter().collect() };", "customers: BTreeSet::new() }; let read = Task { read_private: false, ..read };", GATE),
    ("engine: an action can be reported twice", "gateway/src/engine.rs", "if reported && w.has_result(event)? {", "if false {", GATE),
    ("engine: no limit on calls", "gateway/src/engine.rs", "        count > most\n", "        false\n", GATE),
    ("engine: the total on the screen is old", "gateway/src/engine.rs", 'request["facts"]["sent_last_24h"] = json!(w.sent_since(target, now - DAY)?);', "let _ = target;", GATE),
    ("engine: a new task is for everyone", "gateway/src/engine.rs", "                w.end_task(agent)?;", "                for all in self.config.agents.keys() { w.end_task(all)?; }", GATE),
    ("engine: searches are logged", "gateway/src/engine.rs", "Some(tool) if tool.reads_customer_data() => {", "Some(tool) if tool.private.len() > 99 => {", GATE),
    ("engine: split values are logged", "gateway/src/engine.rs", "if !split_card && w.private.find(w.marker, &values::as_texts(&safe)).is_empty() {", "if true || split_card {", GATE),
    ("engine: payments are not counted", "gateway/src/engine.rs", "w.send(&target, now, amount, event)?;", "let _ = (target, amount);", GATE),
    ("engine: any currency will do", "gateway/src/engine.rs", ".filter(|_| right_currency)", ".filter(|_| right_currency || true)", GATE),
    ("engine: a yes can be used twice", "gateway/src/engine.rs", 'w.move_approval(&a.id, "yes", "used", None, now)?', 'w.move_approval(&a.id, "yes", "yes", None, now)?', GATE),
    ("engine: a yes fits any values", "gateway/src/engine.rs", "in_order(&json!([agent, name, args, approved]))", "in_order(&json!([agent, name, approved]))", GATE),
    ("engine: a yes fits any agent", "gateway/src/engine.rs", "in_order(&json!([agent, name, args, approved]))", "in_order(&json!([name, args, approved]))", GATE),
    ("engine: the screen's yes is not compared", "gateway/src/engine.rs", "if request.print != print {", "if false {", GATE),
    ("engine: notes lose the private mark", "gateway/src/engine.rs", "self.taint(w, agent, &read, now)?;\n                w.log", "w.log", GATE),
    ("engine: only the first address counts", "gateway/src/engine.rs", "for place in &places {", "for place in places.iter().take(1) {", GATE),
    ("engine: any processor may have anything", "gateway/src/engine.rs", "known(&p.destinations) && covered(&p.fields)", "known(&p.destinations) || covered(&p.fields) && false", GATE),
    ("engine: a repeated question counts as an answer", "gateway/src/engine.rs", "let repeated = sent.holds(&piece);", "let repeated = false;", GATE),
    ("engine: guests are one customer", "gateway/src/engine.rs", "let own = own.filter(|name| !plain(name).is_empty());", "", GATE),
    ("engine: an empty report clears the mark", "gateway/src/engine.rs", "if reported && !read.customers.is_empty() {", "if reported {", GATE),
    ("engine: the agent chooses the bank code", "gateway/src/engine.rs", "found.from_file.iter().for_each(|(path, value)| values::put(args, path, value.clone()));", "", GATE),
    ("engine: a record inside a record counts", "gateway/src/engine.rs", "        if !found.is_empty() {\n            return found;\n        }\n        let mut deeper", "        if found.iter().any(|m| m.len() == 1) {\n            return found;\n        }\n        if !found.is_empty() {\n            let inner: Vec<_> = found.iter().flat_map(|m| m.values()).flat_map(|v| records_with(v, key, outside)).collect();\n            return found.into_iter().chain(inner).collect();\n        }\n        let mut deeper", GATE),
    ("engine: another order is another request", "gateway/src/engine.rs", "blake3::hash(in_order(&json!([agent, name, args, approved])).to_string()", "blake3::hash(json!([agent, name, args, approved]).to_string()", GATE),
    ("engine: made-up tool names are logged", "gateway/src/engine.rs", "let name = if odd {", "let name = if odd && false {", GATE),
    ("engine: a marked mailbox is like any other", "gateway/src/engine.rs", "if tool.may_hold_customer_data && !own_words {", "if false {", GATE),
    ("report: bank codes are not mentioned", "gateway/src/report.rs", "need(codes, ", "need(codes || true, ", GATE),
    ("report: data read in the agent's program is fine", "gateway/src/report.rs", "!config.agents.values().flatten().any(in_program)", "!config.agents.values().flatten().any(in_program) || true", GATE),
    ("address: endings are compared loosely", "gateway/src/address.rs", "None => self.host == entry,", "None => self.host.ends_with(&entry),", GATE),
    ("address: the link's own text is not compared", "gateway/src/address.rs", "&& shown == host && host_ok(&host);", "&& host_ok(&host);", GATE),
    ("address: a hidden guest is not seen", "gateway/src/address.rs", '"to" | "cc" | "bcc" | "attendee")', '"to" | "cc" | "bcc")', GATE),
    ("address: a hidden copy on the next line is not seen", "gateway/src/address.rs", "(Some(rest), Some(before)) => before.push_str(rest),", "(Some(_), Some(_)) => {}", GATE),
    ("config: one argument may hide inside another", "gateway/src/config.rs", ".find(|(end, _)| seen.contains(&inner[..*end]))", ".find(|_| false)", GATE),
    ("config: a file by its name gives no warning", "gateway/src/config.rs", '["ATTACH", "FILE", "PATH", "DOCUMENTID", "DOCID", "DRIVEID", "EVENTID"]', '["ATTACH", "FILEID", "FILEPATH", "DOCUMENTID", "DOCID", "DRIVEID", "EVENTID"]', GATE),
    ("address: contacts are compared without dots", "gateway/src/address.rs", "return Address::read(text).map(|a| a.whole);", "return Some(plain(text));", GATE),
    ("engine: private values are logged", "gateway/src/engine.rs", "                *one = json!(HIDDEN);", "                let _ = &one;", GATE),
    ("engine: the agent's own spelling is paid", "gateway/src/engine.rs", "values::set(args, path, account.clone());", "let _ = (path, account);", GATE),
    ("engine: any agent may use any tool", "gateway/src/engine.rs", "agent_may_use_tool: self.config.agents.get(agent).is_some_and(|tools| tools.contains(name)),", "agent_may_use_tool: true,", GATE),
    ("engine: an agent may claim any label", "gateway/src/engine.rs", "facts.claimed_label = values::at", "let _: Option<Label> = values::at", GATE),
    ("values: no decoding", "gateway/src/values.rs", "texts.iter().flat_map(|t| readings(t)).map(|t| plain(&t)).collect();", "texts.iter().map(|t| plain(t)).collect();", GATE),
    ("values: split values are not found", "gateway/src/values.rs", "if i != j && (", "if i > j + 1000 && (", GATE),
    ("values: phone numbers need their country code", "gateway/src/values.rs", "&& (10..=15).contains(&long)", "&& (99..=99).contains(&long)", GATE),
    ("values: only our own digits", "gateway/src/values.rs", ".map(ascii_digit).collect()\n}\n\n/// The zero", ".collect()\n}\n\n/// The zero", GATE),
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
    ("terminal: a yes is for what was true before", "gateway/src/terminal.rs", 'if yes && same["request"] != request["request"] {', "if false {", GATE),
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
    ("report: what slipped through is not shown", "gateway/src/report.rs", "if slipped > 0 {", "if slipped > 9999 {", GATE),
    ("upstream: programs see every secret", "gateway/src/upstream.rs", ".env_clear()", "", GATE),
]


def main() -> int:
    wanted = sys.argv[1:] or [""]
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
        chosen = [b for b in BREAKS if any(word in b[0] for word in wanted)]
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
        print(f"\n{len(chosen) - len(missed)} of {len(chosen)} breaks were noticed.")
    finally:
        shutil.rmtree(copy, ignore_errors=True)
    return 1 if missed else 0


if __name__ == "__main__":
    sys.exit(main())
