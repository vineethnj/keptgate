//! What the gate remembers, in one SQLite file: the log, labels, approvals and today's payments.
//!
//! The log is a chain. Each line holds a fingerprint of the line before it, so a changed or missing
//! line shows. Values that agents read are kept only as keyed fingerprints (see `values.rs`).

use crate::request::Brief;
use crate::values::{Marker, Owner, PrivateIndex};
use keptgate_core::Label;
pub use rusqlite::Connection;
use rusqlite::{OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, String>;

fn sql(error: rusqlite::Error) -> String {
    format!("the gate's data file: {error}")
}

const TABLES: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value BLOB NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS log (
  id INTEGER PRIMARY KEY, at INTEGER NOT NULL, kind TEXT NOT NULL, agent TEXT NOT NULL, tool TEXT NOT NULL,
  verdict TEXT NOT NULL, body TEXT NOT NULL, before TEXT NOT NULL, hash TEXT NOT NULL) STRICT;
CREATE INDEX IF NOT EXISTS log_after ON log (json_extract(body, '$.action')) WHERE kind IN ('result', 'answer');
CREATE INDEX IF NOT EXISTS log_kind ON log (kind, at);
CREATE TABLE IF NOT EXISTS known (mark TEXT NOT NULL, how TEXT NOT NULL, label TEXT NOT NULL, PRIMARY KEY (mark, how, label)) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS seen (
  mark TEXT NOT NULL, at INTEGER NOT NULL, event INTEGER NOT NULL, agent TEXT NOT NULL, tool TEXT NOT NULL,
  how TEXT NOT NULL, label TEXT NOT NULL, PRIMARY KEY (mark, event, how)) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS private (
  length INTEGER NOT NULL, roll INTEGER NOT NULL, mark TEXT NOT NULL, field TEXT NOT NULL, customer TEXT NOT NULL,
  PRIMARY KEY (mark, field, customer)) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS contact (mark TEXT NOT NULL, customer TEXT NOT NULL, PRIMARY KEY (mark, customer)) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS reached (
  customer TEXT NOT NULL, kind TEXT NOT NULL, mark TEXT NOT NULL, PRIMARY KEY (customer, kind, mark)) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS doubted (customer TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS written (mark TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS task (agent TEXT PRIMARY KEY, at INTEGER NOT NULL, state TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS brief (agent TEXT PRIMARY KEY, at INTEGER NOT NULL, state TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS sent (target TEXT NOT NULL, at INTEGER NOT NULL, amount INTEGER NOT NULL, event INTEGER NOT NULL) STRICT;
CREATE INDEX IF NOT EXISTS sent_target ON sent (target, at);
CREATE TABLE IF NOT EXISTS due (event INTEGER PRIMARY KEY, day INTEGER NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS approval (
  id TEXT PRIMARY KEY, at INTEGER NOT NULL, print TEXT NOT NULL, agent TEXT NOT NULL, tool TEXT NOT NULL,
  request TEXT NOT NULL, event INTEGER NOT NULL, status TEXT NOT NULL, answered_by TEXT, answered_at INTEGER) STRICT;
CREATE INDEX IF NOT EXISTS approval_print ON approval (print, at);
CREATE TABLE IF NOT EXISTS refused (agent TEXT NOT NULL, mark TEXT NOT NULL, at INTEGER NOT NULL, staff TEXT NOT NULL) STRICT;
CREATE INDEX IF NOT EXISTS refused_agent ON refused (agent, mark, at);
CREATE TABLE IF NOT EXISTS closed (agent TEXT PRIMARY KEY, at INTEGER NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS field (tool TEXT NOT NULL, name TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (tool, name)) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS note (
  id INTEGER PRIMARY KEY, at INTEGER NOT NULL, writer TEXT NOT NULL, reader TEXT, state TEXT NOT NULL, text TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS used (
  mark TEXT NOT NULL, event INTEGER NOT NULL, at INTEGER NOT NULL, agent TEXT NOT NULL, tool TEXT NOT NULL,
  ended INTEGER NOT NULL, PRIMARY KEY (mark, event)) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS used_event ON used (event);
CREATE INDEX IF NOT EXISTS used_open ON used (mark, event) WHERE ended = 0;
CREATE TABLE IF NOT EXISTS agent_key (hash TEXT PRIMARY KEY, agent TEXT NOT NULL, at INTEGER NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS staff (name TEXT PRIMARY KEY, password TEXT NOT NULL, at INTEGER NOT NULL) STRICT;
";

/// Up to 0.1.3, the gate did not note who had written what an agent read, or that nobody had said what a tool returns. So
/// after the update, whatever was read before could be anybody's (`?`). The table `brief` is new since then.
const FROM_0_1_3: &str = "
BEGIN IMMEDIATE;
UPDATE task SET state = json_set(state, '$.writers', json('[\"?\"]')) WHERE state ->> '$.label' IS NOT NULL;
UPDATE note SET state = json_set(state, '$.writers', json('[\"?\"]')) WHERE state ->> '$.label' IS NOT NULL;
CREATE TABLE IF NOT EXISTS brief (agent TEXT PRIMARY KEY, at INTEGER NOT NULL, state TEXT NOT NULL) STRICT;
COMMIT;
";

/// What an agent has read in its current task.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    /// The least trusted label of everything read. `None` when nothing has been read.
    pub label: Option<Label>,
    pub read_private: bool,
    /// Whose private data was read. An empty name means the gate could not tell.
    pub customers: BTreeSet<String>,
    /// Whose own words were read, if `written_by` in the settings says where that stands: a keyed fingerprint of each
    /// address. An empty one stands for a record that should hold private fields, and in which the gate found none, and
    /// `?` for a tool of which nobody said whether its text can be about customers.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub writers: BTreeSet<String>,
    /// Other agents handed over work. The numbers of the tasks in which it began, with 0 for a task that nobody announced.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub began: BTreeSet<i64>,
    /// The only tools that this work needs, if the program that started it named some.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<BTreeSet<String>>,
    /// When other agents last handed over work to this agent.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub work_at: i64,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde calls it like this
fn is_zero(at: &i64) -> bool {
    *at == 0
}

impl Task {
    pub fn add(&mut self, other: &Task) {
        self.label = match (self.label, other.label) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.read_private |= other.read_private;
        self.customers.extend(other.customers.iter().cloned());
        self.writers.extend(other.writers.iter().cloned());
        self.began.extend(other.began.iter().copied());
        self.needs_only(other.tools.as_ref());
    }

    /// Has the agent read nothing that can be about a customer?
    pub fn holds_nothing(&self) -> bool {
        !self.read_private && self.customers.is_empty() && self.writers.is_empty()
    }

    /// Of two lists of tools, only what stands on both is left.
    pub fn needs_only(&mut self, tools: Option<&BTreeSet<String>>) {
        if let Some(tools) = tools {
            self.tools = Some(self.tools.as_ref().map_or_else(|| tools.clone(), |mine| mine & tools));
        }
    }
}

/// One place where the gate saw a value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sighting {
    pub event: i64,
    pub at: i64,
    pub agent: String,
    pub tool: String,
    /// `returned` by the tool, `part` of a longer number that it returned, `repeated` by the tool after the
    /// agent sent it in the same call, `sent` by the agent, or
    /// `passed on` in a note.
    pub how: String,
    pub label: Label,
}

/// The name under which the gate remembers that an agent wrote this private value somewhere.
fn moved(mark: &str) -> String {
    format!("private {mark}")
}

/// An action that used a name, such as the name of a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Use {
    pub event: i64,
    pub at: i64,
    pub agent: String,
    pub tool: String,
    /// Has it ended, as far as the gate knows? Until then it can still change something.
    pub ended: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Line {
    pub id: i64,
    pub at: i64,
    pub kind: String,
    pub agent: String,
    pub tool: String,
    pub verdict: String,
    pub body: Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct Approval {
    pub id: String,
    pub at: i64,
    /// Identifies the agent, the tool and every value. A yes counts for this and nothing else.
    pub print: String,
    pub agent: String,
    pub tool: String,
    pub request: Value,
    pub event: i64,
    pub status: String,
    pub answered_by: Option<String>,
    pub answered_at: Option<i64>,
}

/// An agent that somebody said no to.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HeldBack {
    pub agent: String,
    /// Since when it can ask nothing at all. Without it, only what somebody said no to is closed.
    pub closed_at: Option<i64>,
    pub last_no: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Note {
    pub at: i64,
    pub writer: String,
    pub state: Task,
    pub text: String,
}

/// Stands for one no, whatever it was about. No fingerprint is empty.
const NO: &str = "";
/// Stands for any record that a tool returned. No field in the settings has this name.
const ANY_FIELD: &str = "\0any";

/// The same, for the names that the settings had at that time. After a correction, nothing is known yet.
fn any_field(named: &[&str]) -> String {
    format!("{ANY_FIELD} {}", named.join("\n"))
}

pub struct Store {
    pub(crate) db: Connection,
    path: Option<PathBuf>,
    pub marker: Marker,
    pub private: PrivateIndex,
}

/// Work that either happens completely or not at all.
pub struct Work<'a> {
    tx: Transaction<'a>,
    pub marker: &'a Marker,
    pub private: &'a mut PrivateIndex,
}

impl Store {
    pub fn open(path: Option<&Path>) -> Result<Self> {
        let db = match path {
            Some(path) => Connection::open(path),
            None => Connection::open_in_memory(),
        }
        .map_err(sql)?;
        db.busy_timeout(std::time::Duration::from_secs(5)).map_err(sql)?;
        // FULL: a decision is on disk before the action runs, even if the power fails.
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA secure_delete = ON;").map_err(sql)?;
        let has = |table: &str| db.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = ?1)", [table], |r| r.get(0)).map_err(sql);
        if has("task")? && !has("brief")? {
            db.execute_batch(FROM_0_1_3).map_err(sql)?;
        }
        db.execute_batch(TABLES).map_err(sql)?;

        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|e| format!("no random numbers: {e}"))?;
        db.execute("INSERT OR IGNORE INTO meta VALUES ('key', ?1)", [key.as_slice()]).map_err(sql)?;
        let saved: Vec<u8> = db.query_row("SELECT value FROM meta WHERE key = 'key'", [], |r| r.get(0)).map_err(sql)?;
        let marker = Marker::new(saved.try_into().map_err(|_| "the gate's data file has a damaged key")?);

        let mut private = PrivateIndex::default();
        {
            let mut all = db.prepare("SELECT length, roll, mark, field, customer FROM private").map_err(sql)?;
            let rows =
                all.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get(2)?, r.get(3)?, r.get::<_, String>(4)?))).map_err(sql)?;
            for row in rows {
                let (length, roll, mark, field, customer) = row.map_err(sql)?;
                private.add(length as usize, roll as u64, mark, Owner { field, customer: Some(customer).filter(|c| !c.is_empty()) });
            }
        }
        Ok(Store { db, path: path.map(Path::to_owned), marker, private })
    }

    pub fn work<T>(&mut self, job: impl FnOnce(&mut Work) -> Result<T>) -> Result<T> {
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql)?;
        let mut work = Work { tx, marker: &self.marker, private: &mut self.private };
        let done = job(&mut work)?;
        work.tx.commit().map_err(sql)?;
        Ok(done)
    }

    /// A second connection that can only read, so that a long look at the log holds nobody up. There is
    /// none when the data is kept in memory.
    pub fn reader(&self) -> Result<Option<Connection>> {
        let Some(path) = &self.path else { return Ok(None) };
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(sql)?;
        db.busy_timeout(std::time::Duration::from_secs(5)).map_err(sql)?;
        Ok(Some(db))
    }

    /// Removes what is no longer needed, also from the file that SQLite keeps next to the data.
    pub fn tidy(&mut self, waiting_since: i64, answered_since: i64) -> Result<()> {
        self.work(|w| w.forget_old_requests(waiting_since, answered_since))?;
        self.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").map_err(sql)
    }

    pub fn verify_log(&self) -> Result<(i64, String)> {
        verify_log(&self.db)
    }

    pub fn log_line(&self, id: i64) -> Result<Option<Line>> {
        log_line(&self.db, id)
    }

    pub fn waiting(&self) -> Result<Vec<Approval>> {
        waiting(&self.db)
    }

    pub fn approval(&self, id: &str) -> Result<Option<Approval>> {
        self.db.query_row("SELECT * FROM approval WHERE id = ?1", [id], approval).optional().map_err(sql)
    }

    /// Has this tool returned a record yet, and which fields did its records have? Only those are kept that the
    /// settings name, or that sound like the data of a person.
    pub fn fields_of(&self, tool: &str, named: &[&str]) -> Result<Option<BTreeSet<String>>> {
        let mut q = self.db.prepare_cached("SELECT name FROM field WHERE tool = ?1").map_err(sql)?;
        let mut names: BTreeSet<String> = q.query_map([tool], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)?;
        let looked = names.contains(&any_field(named));
        names.retain(|name| !name.starts_with(ANY_FIELD));
        Ok(looked.then_some(names))
    }

    pub fn agent_for_key(&self, key: &str) -> Result<Option<String>> {
        self.db.query_row("SELECT agent FROM agent_key WHERE hash = ?1", [key_hash(key)], |r| r.get(0)).optional().map_err(sql)
    }

    /// Makes a new key for an agent. Any earlier key stops working.
    pub fn new_agent_key(&mut self, agent: &str, now: i64) -> Result<String> {
        let key = format!("kept_{}", random_name(32)?);
        self.set_agent_key(agent, &key, now)?;
        Ok(key)
    }

    pub fn set_agent_key(&mut self, agent: &str, key: &str, now: i64) -> Result<()> {
        self.work(|w| {
            w.run("DELETE FROM agent_key WHERE agent = ?1", params![agent])?;
            w.run("INSERT INTO agent_key VALUES (?1, ?2, ?3)", params![key_hash(key), agent, now])?;
            w.log(now, "key_made", agent, "", "", &serde_json::json!({})).map(drop)
        })
    }

    pub fn staff_password(&self, name: &str) -> Result<Option<String>> {
        self.db.query_row("SELECT password FROM staff WHERE name = ?1", [name], |r| r.get(0)).optional().map_err(sql)
    }

    pub fn staff_names(&self) -> Result<Vec<String>> {
        let mut q = self.db.prepare("SELECT name FROM staff ORDER BY name").map_err(sql)?;
        q.query_map([], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)
    }
}

impl Work<'_> {
    fn run(&self, statement: &str, values: impl rusqlite::Params) -> Result<usize> {
        self.tx.prepare_cached(statement).and_then(|mut s| s.execute(values)).map_err(sql)
    }

    /// Adds one line to the log and returns its number.
    pub fn log(&self, at: i64, kind: &str, agent: &str, tool: &str, verdict: &str, body: &Value) -> Result<i64> {
        let (id, before): (i64, String) = self
            .tx
            .query_row("SELECT id + 1, hash FROM log ORDER BY id DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(sql)?
            .unwrap_or((1, String::new()));
        let body = body.to_string();
        let hash = link(&before, id, at, [kind, agent, tool, verdict, &body]);
        self.run("INSERT INTO log VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)", params![id, at, kind, agent, tool, verdict, body, before, hash])?;
        Ok(id)
    }

    /// What the agent has read since then. The list of tools for work that it got from others holds until its next task.
    pub fn task(&self, agent: &str, since: i64) -> Result<Task> {
        let found: Option<(i64, String)> =
            self.tx.query_row("SELECT at, state FROM task WHERE agent = ?1", [agent], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(sql)?;
        let Some((at, state)) = found else { return Ok(Task::default()) };
        let task: Task = serde_json::from_str(&state).map_err(|e| e.to_string())?;
        Ok(if at >= since { task } else { Task { tools: task.tools, ..Task::default() } })
    }

    /// New work arrived for an agent for which no task begins. What was said about its last work ends, if the agent
    /// remembers nothing of it that could go along with the new one. Its list of tools ends only with `task_hours`.
    pub fn new_work(&self, agent: &str, since: i64, now: i64) -> Result<()> {
        let mut task = self.task(agent, since)?;
        if task.holds_nothing() {
            task.began.clear();
        }
        if task.work_at < since {
            task.tools = None;
        }
        task.work_at = now;
        self.set_task(agent, now, &task)
    }

    pub fn set_task(&self, agent: &str, now: i64, task: &Task) -> Result<()> {
        let state = serde_json::to_string(task).map_err(|e| e.to_string())?;
        self.run("INSERT OR REPLACE INTO task VALUES (?1, ?2, ?3)", params![agent, now, state]).map(drop)
    }

    /// The agent begins something new. What was said about its last task ends with it.
    pub fn begin_task(&self, agent: &str, now: i64, brief: &Brief) -> Result<()> {
        self.run("DELETE FROM task WHERE agent = ?1", [agent])?;
        let state = serde_json::to_string(brief).map_err(|e| e.to_string())?;
        self.run("INSERT OR REPLACE INTO brief VALUES (?1, ?2, ?3)", params![agent, now, state]).map(drop)
    }

    /// What was said when the agent's task began, and when that was.
    pub fn brief(&self, agent: &str) -> Result<Option<(i64, Brief)>> {
        let found: Option<(i64, String)> =
            self.tx.query_row("SELECT at, state FROM brief WHERE agent = ?1", [agent], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(sql)?;
        found.map(|(at, state)| Ok((at, serde_json::from_str(&state).map_err(|e| e.to_string())?))).transpose()
    }

    /// Every way in which the gate has met this value, with its label.
    pub fn labels(&self, plain: &str) -> Result<Vec<(String, Label)>> {
        let mut q = self.tx.prepare_cached("SELECT how, label FROM known WHERE mark = ?1").map_err(sql)?;
        let rows = q.query_map([self.marker.mark(plain)], |r| Ok((r.get(0)?, label_from(&r.get::<_, String>(1)?)))).map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// The first and the last places where the gate saw this value, oldest first. `most` is even.
    pub fn trace(&self, plain: &str, since: i64, most: usize) -> Result<Vec<Sighting>> {
        let find = |order: &str, limit: usize| -> Result<Vec<Sighting>> {
            let text = format!("SELECT event, at, agent, tool, how, label FROM seen WHERE mark = ?1 AND at >= ?2 ORDER BY {order} LIMIT {limit}");
            let mut q = self.tx.prepare_cached(&text).map_err(sql)?;
            q.query_map(params![self.marker.mark(plain), since], sighting).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)
        };
        let mut route = find("event, how DESC", most + 1)?;
        if route.len() > most {
            route.truncate(most / 2);
            route.extend(find("event DESC, how", most / 2)?.into_iter().rev());
        }
        Ok(route)
    }

    /// The first time that a tool returned exactly this value.
    pub fn first_read(&self, plain: &str) -> Result<Option<Sighting>> {
        let mut q = self
            .tx
            .prepare_cached("SELECT event, at, agent, tool, how, label FROM seen WHERE mark = ?1 AND how = 'returned' ORDER BY event LIMIT 1")
            .map_err(sql)?;
        q.query_row([self.marker.mark(plain)], sighting).optional().map_err(sql)
    }

    /// The first time that the least trusted of all writers gave this value to a tool, also inside a longer number.
    pub fn least_trusted_read(&self, plain: &str) -> Result<Option<Sighting>> {
        let mut q = self
            .tx
            .prepare_cached(
                "SELECT event, at, agent, tool, how, label FROM seen WHERE mark = ?1 AND how IN ('returned', 'part')
                 ORDER BY CASE label WHEN 'unknown' THEN 0 WHEN 'outside' THEN 1 WHEN 'customer' THEN 2 WHEN 'system' THEN 3 ELSE 4 END, event LIMIT 1",
            )
            .map_err(sql)?;
        q.query_row([self.marker.mark(plain)], sighting).optional().map_err(sql)
    }

    /// The least trusted label that this value had when an agent sent it to a tool. A tool that returns it
    /// later may only give back what the agent wrote. `keeps` says which tools could have kept it.
    pub fn label_when_sent(&self, plain: &str, keeps: impl Fn(&str) -> bool) -> Result<Option<Label>> {
        let mut q = self.tx.prepare_cached("SELECT DISTINCT tool, label FROM seen WHERE mark = ?1 AND how = 'sent'").map_err(sql)?;
        let sent = q.query_map([self.marker.mark(plain)], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(sql)?;
        let sent = sent.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)?;
        Ok(sent.iter().filter(|(tool, _)| keeps(tool)).map(|(_, label)| label_from(label)).min())
    }

    /// Remembers that an action used this name.
    pub fn use_name(&self, name: &str, used: &Use) -> Result<()> {
        self.run(
            "INSERT OR IGNORE INTO used VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![self.marker.mark(name), used.event, used.at, used.agent, used.tool, used.ended],
        )
        .map(drop)
    }

    /// An action has ended, so whatever it did to a file is done only now.
    pub fn used_until(&self, action: i64, ended: i64, now: i64) -> Result<()> {
        self.run("UPDATE used SET event = ?2, at = ?3, ended = 1 WHERE event = ?1", params![action, ended, now]).map(drop)
    }

    /// The last action after this one that used one of these names. One that began earlier and has not ended
    /// counts too.
    pub fn used_since(&self, names: &BTreeSet<String>, event: i64) -> Result<Option<Use>> {
        let mut q = self
            .tx
            .prepare_cached(
                "SELECT event, at, agent, tool, ended FROM used WHERE mark = ?1 AND event > ?2
                 UNION ALL SELECT event, at, agent, tool, ended FROM used WHERE mark = ?1 AND ended = 0 ORDER BY event DESC LIMIT 1",
            )
            .map_err(sql)?;
        let mut last: Option<Use> = None;
        for name in names {
            let read = |r: &rusqlite::Row| Ok(Use { event: r.get(0)?, at: r.get(1)?, agent: r.get(2)?, tool: r.get(3)?, ended: r.get(4)? });
            let used = q.query_row(params![self.marker.mark(name), event], read).optional().map_err(sql)?;
            last = last.into_iter().chain(used).max_by_key(|u| u.event);
        }
        Ok(last)
    }

    /// Remembers that a value was seen.
    pub fn saw(&self, plain: &str, seen: &Sighting) -> Result<()> {
        let mark = self.marker.mark(plain);
        self.run("INSERT OR IGNORE INTO known VALUES (?1, ?2, ?3)", params![mark, seen.how, seen.label.as_str()])?;
        self.run(
            "INSERT OR IGNORE INTO seen VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![mark, seen.at, seen.event, seen.agent, seen.tool, seen.how, seen.label.as_str()],
        )
        .map(drop)
    }

    /// Has somebody already said what came back from this action?
    pub fn has_result(&self, action: i64) -> Result<bool> {
        self.tx
            .query_row(
                "SELECT count(*) FROM log WHERE kind IN ('result', 'answer') AND json_extract(body, '$.action') = ?1 AND kind = 'result'",
                [action],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .map_err(sql)
    }

    /// Every request that waits for an answer, or has a yes that nobody used yet.
    pub fn open_requests(&self) -> Result<Vec<Approval>> {
        let mut q = self.tx.prepare_cached("SELECT * FROM approval WHERE status IN ('waiting', 'yes') ORDER BY at, rowid").map_err(sql)?;
        q.query_map([], approval).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// This private value stands in the record of `owner`. If it was somebody else's before, and an agent has written it
    /// into some system since, it stays only theirs: the agent may have put it there.
    pub fn saw_private(&mut self, value: &str, owner: &Owner) -> Result<()> {
        for form in PrivateIndex::forms(value) {
            let (length, roll) = self.marker.quick(&form);
            let mark = self.marker.mark(&form);
            let others = self.private.owners(length, roll, &mark).is_some_and(|all| all.iter().all(|o| o.customer != owner.customer));
            if others && self.did_agent_write(&moved(&mark))? {
                continue;
            }
            self.run(
                "INSERT OR IGNORE INTO private VALUES (?1, ?2, ?3, ?4, ?5)",
                params![length as i64, roll as i64, mark, owner.field, owner.customer.as_deref().unwrap_or("")],
            )?;
            self.private.add(length, roll, mark, owner.clone());
        }
        Ok(())
    }

    pub fn saw_contact(&self, address: &str, customer: &str) -> Result<()> {
        self.run("INSERT OR IGNORE INTO contact VALUES (?1, ?2)", params![self.marker.mark(address), customer]).map(drop)
    }

    pub fn customers_with_contact(&self, address: &str) -> Result<BTreeSet<String>> {
        let mut q = self.tx.prepare_cached("SELECT customer FROM contact WHERE mark = ?1").map_err(sql)?;
        q.query_map([self.marker.mark(address)], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// Remembers an address or phone number that an agent wrote into some system.
    pub fn agent_wrote(&self, contact: &str) -> Result<()> {
        self.run("INSERT OR IGNORE INTO written VALUES (?1)", [self.marker.mark(contact)]).map(drop)
    }

    /// Remembers which private values an agent hands to a tool that could keep them.
    pub fn agent_moved(&self, texts: &[String]) -> Result<()> {
        self.private.find_marks(self.marker, texts).keys().try_for_each(|mark| self.agent_wrote(&moved(mark)))
    }

    pub fn did_agent_write(&self, contact: &str) -> Result<bool> {
        let mut q = self.tx.prepare_cached("SELECT count(*) FROM written WHERE mark = ?1").map_err(sql)?;
        q.query_row([self.marker.mark(contact)], |r| r.get::<_, i64>(0)).map(|n| n > 0).map_err(sql)
    }

    /// One record of this customer has these contacts of one kind, such as email addresses. If no earlier record shares
    /// one of them, the two could be about two people.
    pub fn compare_contacts(&self, customer: &str, kind: &str, now: &BTreeSet<String>) -> Result<()> {
        let mut q = self.tx.prepare_cached("SELECT mark FROM reached WHERE customer = ?1 AND kind = ?2").map_err(sql)?;
        let known = q.query_map([customer, kind], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<BTreeSet<String>>>().map_err(sql)?;
        let now: BTreeSet<String> = now.iter().map(|contact| self.marker.mark(contact)).collect();
        if !known.is_empty() && !now.is_empty() && known.is_disjoint(&now) {
            self.run("INSERT OR IGNORE INTO doubted VALUES (?1)", [customer])?;
        }
        now.iter().try_for_each(|mark| self.run("INSERT OR IGNORE INTO reached VALUES (?1, ?2, ?3)", [customer, kind, mark]).map(drop))
    }

    pub fn is_doubted(&self, customer: &str) -> Result<bool> {
        let mut q = self.tx.prepare_cached("SELECT count(*) FROM doubted WHERE customer = ?1").map_err(sql)?;
        q.query_row([customer], |r| r.get::<_, i64>(0)).map(|n| n > 0).map_err(sql)
    }

    /// What was sent since a moment, and what goes out on one of these days, however long ago it was ordered.
    /// `None` when the total is too large to work out.
    pub fn sent_since(&self, target: &str, since: i64, days: RangeInclusive<i64>) -> Result<Option<i64>> {
        let mut q = self
            .tx
            .prepare_cached("SELECT amount FROM sent WHERE target = ?1 AND (at > ?2 OR event IN (SELECT event FROM due WHERE day BETWEEN ?3 AND ?4))")
            .map_err(sql)?;
        let amounts = q.query_map(params![self.marker.mark(target), since, days.start(), days.end()], |r| r.get::<_, i64>(0)).map_err(sql)?;
        let mut total = Some(0i64);
        for amount in amounts {
            let amount = amount.map_err(sql)?;
            total = total.and_then(|t| t.checked_add(amount));
        }
        Ok(total)
    }

    pub fn send(&self, target: &str, at: i64, amount: i64, event: i64) -> Result<()> {
        self.run("INSERT INTO sent VALUES (?1, ?2, ?3, ?4)", params![self.marker.mark(target), at, amount, event]).map(drop)
    }

    /// The money for this action goes out on a later day.
    pub fn goes_out_on(&self, event: i64, day: i64) -> Result<()> {
        self.run("INSERT OR REPLACE INTO due VALUES (?1, ?2)", [event, day]).map(drop)
    }

    /// The newest request with exactly these values that is waiting or was answered.
    pub fn approval_for(&self, print: &str) -> Result<Option<Approval>> {
        self.tx
            .query_row(
                "SELECT * FROM approval WHERE print = ?1 AND status IN ('waiting', 'yes', 'no', 'expired') ORDER BY at DESC, rowid DESC LIMIT 1",
                [print],
                approval,
            )
            .optional()
            .map_err(sql)
    }

    pub fn approval(&self, id: &str) -> Result<Option<Approval>> {
        self.tx.query_row("SELECT * FROM approval WHERE id = ?1", [id], approval).optional().map_err(sql)
    }

    pub fn waiting_for(&self, agent: &str) -> Result<i64> {
        self.tx.query_row("SELECT count(*) FROM approval WHERE agent = ?1 AND status = 'waiting'", [agent], |r| r.get(0)).map_err(sql)
    }

    pub fn ask(&self, a: &Approval) -> Result<()> {
        self.run(
            "INSERT INTO approval VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'waiting', NULL, NULL)",
            params![a.id, a.at, a.print, a.agent, a.tool, a.request.to_string(), a.event],
        )
        .map(drop)
    }

    /// Somebody said no to this agent. `targets` are what it was about.
    pub fn refuse(&self, agent: &str, targets: &BTreeSet<String>, staff: &str, at: i64) -> Result<()> {
        for mark in targets.iter().map(|target| self.marker.mark(target)).chain([NO.to_owned()]) {
            self.run("INSERT INTO refused VALUES (?1, ?2, ?3, ?4)", params![agent, mark, at, staff])?;
        }
        Ok(())
    }

    /// Who said no to this agent about this target since then.
    pub fn refused_about(&self, agent: &str, target: &str, since: i64) -> Result<Option<String>> {
        self.tx
            .query_row(
                "SELECT staff FROM refused WHERE agent = ?1 AND mark = ?2 AND at > ?3 ORDER BY at DESC, rowid DESC LIMIT 1",
                params![agent, self.marker.mark(target), since],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)
    }

    /// How often anybody said no to this agent since then.
    pub fn refusals(&self, agent: &str, since: i64) -> Result<i64> {
        self.tx
            .query_row("SELECT count(*) FROM refused WHERE agent = ?1 AND mark = ?2 AND at > ?3", params![agent, NO, since], |r| r.get(0))
            .map_err(sql)
    }

    /// From now on, this agent can ask nothing until staff open it again.
    pub fn close(&self, agent: &str, at: i64) -> Result<()> {
        self.run("INSERT OR IGNORE INTO closed VALUES (?1, ?2)", params![agent, at]).map(drop)
    }

    pub fn closed_since(&self, agent: &str) -> Result<Option<i64>> {
        self.tx.query_row("SELECT at FROM closed WHERE agent = ?1", [agent], |r| r.get(0)).optional().map_err(sql)
    }

    /// Forgets every no. Returns false if there was none.
    pub fn open_again(&self, agent: &str) -> Result<bool> {
        let closed = self.run("DELETE FROM closed WHERE agent = ?1", [agent])?;
        let refused = self.run("DELETE FROM refused WHERE agent = ?1", [agent])?;
        self.run("UPDATE approval SET status = 'expired', request = '{}' WHERE agent = ?1 AND status = 'no'", [agent])?;
        Ok(closed + refused > 0)
    }

    /// The agents that are closed, or were told no since then. Next to each: since when it is closed, and the last no.
    pub fn held_back(&self, since: i64) -> Result<Vec<HeldBack>> {
        let mut q = self
            .tx
            .prepare_cached(
                "SELECT agent, (SELECT at FROM closed WHERE closed.agent = a.agent), (SELECT max(at) FROM refused WHERE refused.agent = a.agent AND at > ?1)
                 FROM (SELECT agent FROM closed UNION SELECT agent FROM refused WHERE at > ?1) AS a ORDER BY agent",
            )
            .map_err(sql)?;
        let rows = q.query_map([since], |r| Ok(HeldBack { agent: r.get(0)?, closed_at: r.get(1)?, last_no: r.get(2)? })).map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    /// This tool returned a record with these fields, while the settings named those of `named`.
    pub fn saw_fields(&self, tool: &str, named: &[&str], names: &BTreeSet<&str>, at: i64) -> Result<()> {
        for name in names.iter().copied().chain([any_field(named).as_str()]) {
            self.run("INSERT OR IGNORE INTO field VALUES (?1, ?2, ?3)", params![tool, name, at])?;
        }
        Ok(())
    }

    /// Somebody approved the tool at that time, so what it returned before says nothing about it.
    pub fn forget_fields(&self, tool: &str, before: i64) -> Result<()> {
        self.run("DELETE FROM field WHERE tool = ?1 AND at < ?2", params![tool, before]).map(drop)
    }

    /// Moves a request on. Returns false if it was no longer in the expected state.
    pub fn move_approval(&self, id: &str, from: &str, to: &str, by: Option<&str>, at: i64) -> Result<bool> {
        self.run(
            "UPDATE approval SET status = ?3, answered_by = coalesce(?4, answered_by), answered_at = CASE WHEN ?4 IS NULL THEN answered_at ELSE ?5 END
             WHERE id = ?1 AND status = ?2",
            params![id, from, to, by, at],
        )
        .map(|n| n == 1)
    }

    /// Keeps what a person was shown next to the request.
    pub fn set_request(&self, id: &str, request: &Value) -> Result<()> {
        self.run("UPDATE approval SET request = ?2 WHERE id = ?1", params![id, request.to_string()]).map(drop)
    }

    /// Once a request is closed, only the log's masked copy of its values is kept.
    pub fn forget_old_requests(&self, waiting_since: i64, answered_since: i64) -> Result<()> {
        self.run("UPDATE approval SET status = 'expired' WHERE status = 'waiting' AND at < ?1", [waiting_since])?;
        self.run("UPDATE approval SET status = 'expired' WHERE status = 'yes' AND answered_at < ?1", [answered_since])?;
        self.run("UPDATE approval SET status = 'expired' WHERE status = 'no' AND answered_at < ?1", [waiting_since])?;
        self.run("UPDATE approval SET request = '{}' WHERE status IN ('used', 'expired', 'no')", [])?;
        self.run("DELETE FROM refused WHERE at < ?1", [waiting_since])?;
        self.run("DELETE FROM used WHERE at < ?1", [waiting_since]).map(drop)
    }

    pub fn write_note(&self, at: i64, writer: &str, reader: Option<&str>, state: &Task, text: &str) -> Result<()> {
        let state = serde_json::to_string(state).map_err(|e| e.to_string())?;
        self.run("INSERT INTO note (at, writer, reader, state, text) VALUES (?1, ?2, ?3, ?4, ?5)", params![at, writer, reader, state, text]).map(drop)
    }

    /// The newest shared notes, or with a reader, the oldest messages for this agent. Those are
    /// deleted once they are read, because they can hold customer data.
    pub fn notes(&self, reader: Option<&str>, most: i64) -> Result<Vec<Note>> {
        let order = if reader.is_some() { "ASC" } else { "DESC" };
        let mut q = self
            .tx
            .prepare_cached(&format!("SELECT id, writer, state, text, at FROM note WHERE reader IS ?1 ORDER BY id {order} LIMIT ?2"))
            .map_err(sql)?;
        let mut rows = q.query(params![reader, most]).map_err(sql)?;
        let (mut notes, mut length) = (vec![], 0);
        while let Some(r) = rows.next().map_err(sql)? {
            let (id, state): (i64, String) = (r.get(0).map_err(sql)?, r.get(2).map_err(sql)?);
            let note = Note {
                at: r.get(4).map_err(sql)?,
                writer: r.get(1).map_err(sql)?,
                text: r.get(3).map_err(sql)?,
                state: serde_json::from_str(&state).map_err(|e| e.to_string())?,
            };
            length += note.text.len();
            if length > crate::values::LONGEST_CHECKED / 2 && !notes.is_empty() {
                break;
            }
            if reader.is_some() {
                self.run("DELETE FROM note WHERE id = ?1", [id])?;
            }
            notes.push(note);
        }
        if reader.is_none() {
            notes.reverse();
        }
        Ok(notes)
    }

    pub fn set_staff(&self, name: &str, password: Option<&str>, at: i64) -> Result<()> {
        match password {
            Some(password) => self.run("INSERT OR REPLACE INTO staff VALUES (?1, ?2, ?3)", params![name, password, at]).map(drop),
            None => self.run("DELETE FROM staff WHERE name = ?1", [name]).map(drop),
        }
    }
}

// ---------- Reading the log ----------

const LINE: &str = "SELECT id, at, kind, agent, tool, verdict, body FROM log";

/// Recomputes the whole chain. Returns the number of lines and the last fingerprint.
pub fn verify_log(db: &Connection) -> Result<(i64, String)> {
    let mut all = db.prepare("SELECT id, at, kind, agent, tool, verdict, body, before, hash FROM log ORDER BY id").map_err(sql)?;
    let mut rows = all.query([]).map_err(sql)?;
    let (mut count, mut last) = (0, String::new());
    while let Some(r) = rows.next().map_err(sql)? {
        let id: i64 = r.get(0).map_err(sql)?;
        let get = |i| r.get::<_, String>(i).map_err(sql);
        let (before, hash) = (get(7)?, get(8)?);
        let real = link(&last, id, r.get(1).map_err(sql)?, [&get(2)?, &get(3)?, &get(4)?, &get(5)?, &get(6)?]);
        if id != count + 1 || before != last || hash != real {
            return Err(format!("the log was changed at line {}", count + 1));
        }
        (count, last) = (id, hash);
    }
    Ok((count, last))
}

pub fn log_line(db: &Connection, id: i64) -> Result<Option<Line>> {
    db.query_row(&format!("{LINE} WHERE id = ?1"), [id], line).optional().map_err(sql)
}

/// The newest actions first. With `stopped`, only those that were blocked or had to wait.
pub fn log_page(db: &Connection, before: Option<i64>, limit: i64, stopped: bool) -> Result<Vec<Line>> {
    let text = format!("{LINE} WHERE id < ?1 AND kind = 'action' AND (?3 = 0 OR verdict <> 'allow') ORDER BY id DESC LIMIT ?2");
    let mut q = db.prepare(&text).map_err(sql)?;
    q.query_map(params![before.unwrap_or(i64::MAX), limit, stopped], line).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)
}

/// What happened after an action: its result, and what a person said.
pub fn log_about(db: &Connection, action: i64) -> Result<Vec<Line>> {
    let text = format!("{LINE} WHERE kind IN ('result', 'answer') AND json_extract(body, '$.action') = ?1 ORDER BY id LIMIT 20");
    let mut q = db.prepare(&text).map_err(sql)?;
    q.query_map([action], line).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)
}

/// Every action since a moment, one at a time, so that a long log does not fill the memory.
pub fn each_action(db: &Connection, since: i64, mut each: impl FnMut(Line) -> Result<()>) -> Result<()> {
    let mut q = db.prepare(&format!("{LINE} WHERE kind = 'action' AND at >= ?1 ORDER BY id")).map_err(sql)?;
    let mut rows = q.query([since]).map_err(sql)?;
    while let Some(row) = rows.next().map_err(sql)? {
        each(line(row).map_err(sql)?)?;
    }
    Ok(())
}

fn waiting(db: &Connection) -> Result<Vec<Approval>> {
    let mut q = db.prepare_cached("SELECT * FROM approval WHERE status = 'waiting' ORDER BY at, rowid").map_err(sql)?;
    q.query_map([], approval).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)
}

fn line(r: &rusqlite::Row) -> rusqlite::Result<Line> {
    let body: String = r.get(6)?;
    Ok(Line {
        id: r.get(0)?,
        at: r.get(1)?,
        kind: r.get(2)?,
        agent: r.get(3)?,
        tool: r.get(4)?,
        verdict: r.get(5)?,
        body: serde_json::from_str(&body).unwrap_or(Value::Null),
    })
}

fn approval(r: &rusqlite::Row) -> rusqlite::Result<Approval> {
    let request: String = r.get("request")?;
    Ok(Approval {
        id: r.get("id")?,
        at: r.get("at")?,
        print: r.get("print")?,
        agent: r.get("agent")?,
        tool: r.get("tool")?,
        request: serde_json::from_str(&request).unwrap_or(Value::Null),
        event: r.get("event")?,
        status: r.get("status")?,
        answered_by: r.get("answered_by")?,
        answered_at: r.get("answered_at")?,
    })
}

fn sighting(r: &rusqlite::Row) -> rusqlite::Result<Sighting> {
    Ok(Sighting { event: r.get(0)?, at: r.get(1)?, agent: r.get(2)?, tool: r.get(3)?, how: r.get(4)?, label: label_from(&r.get::<_, String>(5)?) })
}

fn label_from(text: &str) -> Label {
    serde_json::from_value(Value::String(text.to_owned())).unwrap_or_default()
}

/// Each part is measured first, so two different lines can never look the same.
fn link(before: &str, id: i64, at: i64, parts: [&str; 5]) -> String {
    let mut hash = blake3::Hasher::new();
    for part in [before, &id.to_string(), &at.to_string()].into_iter().chain(parts) {
        hash.update(&(part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize().to_hex().to_string()
}

fn key_hash(key: &str) -> String {
    blake3::derive_key("keptgate 2026 agent key", key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// A name nobody can guess.
pub fn random_name(bytes: usize) -> Result<String> {
    use base64::Engine as _;
    let mut raw = vec![0; bytes];
    getrandom::fill(&mut raw).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw))
}

/// Used by the replay to read what each past action looked like.
pub fn part<T: serde::de::DeserializeOwned>(body: &Value, key: &str) -> Option<T> {
    serde_json::from_value(body.get(key)?.clone()).ok()
}

/// For the screen: for each argument, every value in it, and where the gate saw that value.
pub type Routes = BTreeMap<String, Vec<Vec<Sighting>>>;
