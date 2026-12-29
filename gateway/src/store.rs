//! What the gate remembers, in one SQLite file: the log, labels, approvals and today's payments.
//!
//! The log is a chain. Each line holds a fingerprint of the line before it, so a changed or missing
//! line shows. Values that agents read are kept only as keyed fingerprints (see `values.rs`).

use crate::values::{Marker, Owner, PrivateIndex};
use keptgate_core::Label;
pub use rusqlite::Connection;
use rusqlite::{OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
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
CREATE TABLE IF NOT EXISTS task (agent TEXT PRIMARY KEY, at INTEGER NOT NULL, state TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS sent (target TEXT NOT NULL, at INTEGER NOT NULL, amount INTEGER NOT NULL, event INTEGER NOT NULL) STRICT;
CREATE INDEX IF NOT EXISTS sent_target ON sent (target, at);
CREATE TABLE IF NOT EXISTS approval (
  id TEXT PRIMARY KEY, at INTEGER NOT NULL, print TEXT NOT NULL, agent TEXT NOT NULL, tool TEXT NOT NULL,
  request TEXT NOT NULL, event INTEGER NOT NULL, status TEXT NOT NULL, answered_by TEXT, answered_at INTEGER) STRICT;
CREATE INDEX IF NOT EXISTS approval_print ON approval (print, at);
CREATE TABLE IF NOT EXISTS note (
  id INTEGER PRIMARY KEY, at INTEGER NOT NULL, writer TEXT NOT NULL, reader TEXT, state TEXT NOT NULL, text TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS agent_key (hash TEXT PRIMARY KEY, agent TEXT NOT NULL, at INTEGER NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS staff (name TEXT PRIMARY KEY, password TEXT NOT NULL, at INTEGER NOT NULL) STRICT;
";

/// What an agent has read in its current task.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    /// The least trusted label of everything read. `None` when nothing has been read.
    pub label: Option<Label>,
    pub read_private: bool,
    /// Whose private data was read. An empty name means the gate could not tell.
    pub customers: BTreeSet<String>,
}

impl Task {
    pub fn add(&mut self, other: &Task) {
        self.label = match (self.label, other.label) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.read_private |= other.read_private;
        self.customers.extend(other.customers.iter().cloned());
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

#[derive(Clone, Debug)]
pub struct Note {
    pub writer: String,
    pub state: Task,
    pub text: String,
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

    pub fn task(&self, agent: &str, since: i64) -> Result<Task> {
        let state: Option<String> =
            self.tx.query_row("SELECT state FROM task WHERE agent = ?1 AND at >= ?2", params![agent, since], |r| r.get(0)).optional().map_err(sql)?;
        state.map_or(Ok(Task::default()), |s| serde_json::from_str(&s).map_err(|e| e.to_string()))
    }

    pub fn set_task(&self, agent: &str, now: i64, task: &Task) -> Result<()> {
        let state = serde_json::to_string(task).map_err(|e| e.to_string())?;
        self.run("INSERT OR REPLACE INTO task VALUES (?1, ?2, ?3)", params![agent, now, state]).map(drop)
    }

    pub fn end_task(&self, agent: &str) -> Result<()> {
        self.run("DELETE FROM task WHERE agent = ?1", [agent]).map(drop)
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

    pub fn waiting(&self) -> Result<Vec<Approval>> {
        waiting(&self.tx)
    }

    pub fn saw_private(&mut self, value: &str, owner: &Owner) -> Result<()> {
        for form in PrivateIndex::forms(value) {
            let (length, roll) = self.marker.quick(&form);
            let mark = self.marker.mark(&form);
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

    /// `None` when the total is too large to work out.
    pub fn sent_since(&self, target: &str, since: i64) -> Result<Option<i64>> {
        let mut q = self.tx.prepare_cached("SELECT amount FROM sent WHERE target = ?1 AND at > ?2").map_err(sql)?;
        let amounts = q.query_map(params![self.marker.mark(target), since], |r| r.get::<_, i64>(0)).map_err(sql)?;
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

    /// The newest request with exactly these values that is waiting or was answered.
    pub fn approval_for(&self, print: &str) -> Result<Option<Approval>> {
        self.tx
            .query_row(
                "SELECT * FROM approval WHERE print = ?1 AND status IN ('waiting', 'yes', 'no') ORDER BY at DESC, rowid DESC LIMIT 1",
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

    /// Moves a request on. Returns false if it was no longer in the expected state.
    pub fn move_approval(&self, id: &str, from: &str, to: &str, by: Option<&str>, at: i64) -> Result<bool> {
        self.run(
            "UPDATE approval SET status = ?3, answered_by = coalesce(?4, answered_by), answered_at = CASE WHEN ?4 IS NULL THEN answered_at ELSE ?5 END
             WHERE id = ?1 AND status = ?2",
            params![id, from, to, by, at],
        )
        .map(|n| n == 1)
    }

    /// Once a request is closed, only the log's masked copy of its values is kept.
    pub fn forget_old_requests(&self, waiting_since: i64, answered_since: i64) -> Result<()> {
        self.run("UPDATE approval SET status = 'expired' WHERE status = 'waiting' AND at < ?1", [waiting_since])?;
        self.run("UPDATE approval SET status = 'expired' WHERE status IN ('yes', 'no') AND answered_at < ?1", [answered_since])?;
        self.run("UPDATE approval SET request = '{}' WHERE status IN ('used', 'expired', 'no')", []).map(drop)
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
            .prepare_cached(&format!("SELECT id, writer, state, text FROM note WHERE reader IS ?1 ORDER BY id {order} LIMIT ?2"))
            .map_err(sql)?;
        let mut rows = q.query(params![reader, most]).map_err(sql)?;
        let (mut notes, mut length) = (vec![], 0);
        while let Some(r) = rows.next().map_err(sql)? {
            let (id, state): (i64, String) = (r.get(0).map_err(sql)?, r.get(2).map_err(sql)?);
            let note = Note {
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
