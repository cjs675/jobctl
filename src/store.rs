use crate::{Assignment, Command, Decision, MAX_BODY, Request};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, Params, Transaction, params};
use serde_json::{Value, json};
use std::path::Path;

pub struct Store(pub(crate) Connection);

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
        )?;
        let version = db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?;
        match version {
            0 => db.execute_batch(include_str!("../migrations/001.sql"))?,
            1..=5 => (),
            version => bail!("unsupported schema {version}"),
        }
        if version < 2 {
            db.execute_batch(include_str!("../migrations/002.sql"))?;
        }
        if version < 3 {
            db.execute_batch(include_str!("../migrations/003.sql"))?;
        }
        if version < 4 {
            db.execute_batch(include_str!("../migrations/004.sql"))?;
        }
        if version < 5 {
            db.execute_batch(include_str!("../migrations/005.sql"))?;
        }
        // Acknowledgements can be shorter than one UI refresh. Keep a bounded, connection-local
        // trace outside the durable event log, FTS and inboxes. The event watermark orders calls
        // between commits even when several transitions share the same millisecond.
        db.execute_batch(
            "CREATE TEMP TABLE live_calls (
                id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL, after_event INTEGER NOT NULL,
                created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
             );
             CREATE TEMP TRIGGER live_turn AFTER UPDATE OF phase ON main.runs
             WHEN new.phase='watching' AND old.phase!='watching'
             BEGIN
                INSERT INTO live_calls(task_id,after_event) VALUES(new.task_id,(SELECT max(id) FROM events));
                DELETE FROM live_calls WHERE id <= (SELECT max(id) FROM live_calls)-50;
             END;"
        )?;
        Ok(Self(db))
    }

    pub fn handle(&mut self, request: &Request) -> Result<Value> {
        use Command::*;
        let Request { actor, command } = request;
        label(actor)?;
        let db = &self.0;
        match command {
            Daemon { action: crate::DaemonAction::Stop } => {
                let active: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM runs WHERE phase IN ('queued','preparing','watching'))",
                    [], |row| row.get(0),
                )?;
                ensure!(!active, "workers are active. Check `jobctl runs` and wait for them to finish.");
                Ok(json!({"status":"stopped"}))
            }
            Daemon { .. } => Ok(json!({"status":"running","pid":std::process::id(),"version":env!("CARGO_PKG_VERSION")})),
            Serve | Ui | Theme { .. } => bail!("expected a daemon request"),
            // One turn on the store actor gives the monitor a consistent cut of all projects.
            // Project only routing metadata. Never copy report bodies, prompts or session IDs.
            Live => {
                let tasks = list(db,
                    "SELECT t.id AS task_id,t.project,t.title,t.lead,t.worker,t.state,
                            coalesce(r.phase,'') AS phase,coalesce(r.backend,'') AS backend
                     FROM tasks t LEFT JOIN runs r ON r.task_id=t.id
                     WHERE t.state!='approved' ORDER BY t.id DESC LIMIT 100", [])?;
                let events = list(db,
                    "WITH recent AS (
                        SELECT id,task_id,kind,sender,recipient,created_at FROM events ORDER BY id DESC LIMIT 50
                     ), activity AS (
                        SELECT id AS seq,id AS event_id,NULL AS call_id,task_id,kind,sender,recipient,
                               created_at,'' AS backend FROM recent
                        UNION ALL
                        SELECT c.after_event,NULL,c.id,c.task_id,'call',t.lead,t.worker,c.created_at,r.backend
                        FROM live_calls c JOIN runs r USING(task_id) JOIN tasks t ON t.id=c.task_id
                     )
                     SELECT a.event_id,a.call_id,a.task_id,a.kind,a.sender,a.recipient,a.created_at,
                            a.backend,t.title,t.project
                     FROM activity a JOIN tasks t ON t.id=a.task_id
                     ORDER BY a.seq DESC,a.call_id DESC LIMIT 50", [])?;
                Ok(json!({"tasks":tasks,"events":events}))
            }
            Runs { task } => list(
                db, "SELECT task_id,backend,repo,base,branch,worktree,model,session,phase,updated_at FROM runs
                     WHERE ?1 IS NULL OR task_id=?1 ORDER BY task_id DESC LIMIT 100", params![task],
            ),
            Board { project } => list(
                db,
                "SELECT id AS task_id,project,title,lead,worker,state FROM tasks
                 WHERE ?1 IS NULL OR project=?1 ORDER BY id DESC LIMIT 100",
                params![project],
            ),
            Inbox { .. } => list(
                db,
                "SELECT e.id AS event_id,task_id,project,title,kind,sender,
                        substr(body,1,240) AS preview,created_at
                 FROM events e JOIN tasks t ON t.id=e.task_id
                 WHERE recipient=? AND NOT EXISTS (SELECT 1 FROM receipts WHERE event_id=e.id)
                 ORDER BY e.id LIMIT 50",
                params![actor],
            ),
            History { task } => list(
                db,
                "SELECT id AS event_id,kind,sender,recipient,substr(body,1,240) AS preview,created_at
                 FROM events WHERE task_id=? ORDER BY id",
                params![task],
            ),
            Read { event } => {
                let mut stmt = db.prepare(
                    "SELECT id AS event_id,task_id,kind,sender,recipient,body,created_at
                     FROM events WHERE id=?",
                )?;
                stmt.query_row([event], row_json).optional()?.with_context(||format!("event {event} not found. Check `jobctl inbox`."))
            }
            Ack { event } => {
                let recipient: String = db.query_row(
                    "SELECT recipient FROM events WHERE id=?", [event], |r| r.get(0),
                ).optional()?.with_context(||format!("event {event} not found. Check `jobctl inbox`."))?;
                ensure!(actor == &recipient, "event {event} belongs to {recipient}. Check `jobctl --as {recipient} inbox`.");
                db.execute("INSERT OR IGNORE INTO receipts VALUES(?)", [event])?;
                Ok(json!({"acknowledged":event}))
            }
            Recall { project, query } => {
                ensure!(!query.trim().is_empty() && query.len() <= 512, "expected 1–512 bytes of search terms");
                // Treat punctuation and FTS operators as literal user input.
                let terms = query.split_whitespace()
                    .map(|w| format!("\"{}\"", w.replace('"', "\"\"")))
                    .collect::<Vec<_>>()
                    .join(" AND ");
                list(
                    db,
                    "SELECT e.id AS event_id,task_id,title,kind,created_at,
                            substr(snippet(memory,0,'[',']',' … ',24),1,480) AS snippet
                     FROM memory JOIN events e ON memory.rowid=e.id JOIN tasks t ON t.id=e.task_id
                     WHERE memory MATCH ? AND t.project=? ORDER BY rank,e.id DESC LIMIT 5",
                    params![terms, project],
                )
            }
            _ => {
                let tx = self.0.transaction()?;
                let result = apply(&tx, actor, command)?;
                tx.commit()?;
                Ok(result)
            }
        }
    }
}

fn label(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= 100 && s.trim() == s && !s.chars().any(char::is_control),
        "invalid participant or project name"
    );
    Ok(())
}

fn list(db: &Connection, sql: &str, args: impl Params) -> Result<Value> {
    // List projections contain nullable IDs and text. Use SQL column aliases as wire keys.
    let mut stmt = db.prepare(sql)?;
    let rows = stmt.query_map(args, row_json)?;
    Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?))
}

fn row_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let mut obj = serde_json::Map::new();
    for (i, name) in r.as_ref().column_names().enumerate() {
        let value = match r.get_ref(i)? {
            rusqlite::types::ValueRef::Null => Value::Null,
            rusqlite::types::ValueRef::Integer(id) => json!(id),
            _ => json!(r.get::<_, String>(i)?),
        };
        obj.insert(name.to_string(), value);
    }
    Ok(Value::Object(obj))
}

fn document(summary: &str, attachment: &Option<String>) -> Result<String> {
    ensure!(!summary.trim().is_empty(), "summary cannot be empty");
    Ok(match attachment {
        Some(text) => format!("{summary}\n\n{text}"),
        None => summary.to_owned(),
    })
}

// Compare the exact event inside the write transaction. The task can have returned
// to the same state after a different client answered or requested another turn.
fn respond(
    tx: &Transaction,
    actor: &str,
    event: i64,
    action: Decision,
    message: &str,
) -> Result<Value> {
    let (task, kind): (i64, String) = tx
        .query_row(
            "SELECT task_id, kind FROM events e WHERE e.id=? AND recipient=?
         AND NOT EXISTS (SELECT 1 FROM events WHERE task_id=e.task_id AND id>e.id)",
            params![event, actor],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .context("Event unavailable. Check latest task.")?;
    let command = match (kind.as_str(), action) {
        ("question" | "failed", Decision::Answer) => Command::Answer {
            task,
            answer: message.into(),
        },
        ("submitted", Decision::Revise) => Command::Revise {
            task,
            feedback: message.into(),
        },
        ("submitted", Decision::Approve) => Command::Approve {
            task,
            decision: message.into(),
        },
        _ => bail!("Invalid action for this event"),
    };
    let result = apply(tx, actor, &command)?;
    tx.execute("INSERT OR IGNORE INTO receipts VALUES(?)", [event])?;
    Ok(result)
}

fn apply(tx: &Transaction, actor: &str, c: &Command) -> Result<Value> {
    use Command::*;
    let (id, kind, state, recipient, body) = if let Assign(assignment) | Launch { assignment, .. } =
        c
    {
        let Assignment {
            project,
            worker,
            title,
            spec,
        } = assignment;
        label(project)?;
        label(worker)?;
        ensure!(worker != actor, "select a different worker");
        ensure!(title.len() <= 512, "title too long");
        tx.execute(
            "INSERT INTO tasks(project,lead,worker,title,state) VALUES(?,?,?,?,'assigned')",
            params![project, actor, worker, title],
        )?;
        (
            tx.last_insert_rowid(),
            "assigned",
            "assigned",
            worker.clone(),
            document(title, spec)?,
        )
    } else {
        let (id, by_worker, from, to, kind, body) = match c {
            Respond {
                event,
                action,
                message,
            } => return respond(tx, actor, *event, *action, message),
            Dispatch { task, options } => {
                return crate::worker::dispatch(tx, actor, *task, options);
            }
            Start { task } => (
                *task,
                true,
                "assigned",
                "running",
                "started",
                "Work started".into(),
            ),
            Ask { task, question } => (
                *task,
                true,
                "running",
                "blocked",
                "question",
                question.clone(),
            ),
            Answer { task, answer } => {
                (*task, false, "blocked", "running", "answer", answer.clone())
            }
            Submit {
                task,
                summary,
                report,
            } => (
                *task,
                true,
                "running",
                "submitted",
                "submitted",
                document(summary, report)?,
            ),
            Revise { task, feedback } => (
                *task,
                false,
                "submitted",
                "running",
                "revision",
                feedback.clone(),
            ),
            Approve { task, decision } => (
                *task,
                false,
                "submitted",
                "approved",
                "approved",
                decision.clone(),
            ),
            _ => bail!("expected a task transition"),
        };
        let (lead, worker, current): (String, String, String) = tx
            .query_row(
                "SELECT lead,worker,state FROM tasks WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .with_context(|| format!("task {id} not found. Check `jobctl board`."))?;
        let (expected, recipient) = if by_worker {
            (worker, lead)
        } else {
            (lead, worker)
        };
        ensure!(
            actor == expected,
            "task {id} requires participant {expected}. Check --as."
        );
        ensure!(
            current == from,
            "task {id} is {current}. This action requires state {from}. See `jobctl history {id}`."
        );
        let active:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM runs WHERE task_id=? AND phase IN ('queued','preparing','watching'))",[id],|r|r.get(0))?;
        ensure!(
            !active,
            "A worker is handling task {id}. Check `jobctl runs {id}`."
        );
        tx.execute("UPDATE tasks SET state=? WHERE id=?", params![to, id])?;
        (id, kind, to, recipient, body)
    };
    ensure!(
        !body.trim().is_empty() && body.len() <= MAX_BODY,
        "message must be 1–262144 bytes including attachments"
    );
    tx.execute(
        "INSERT INTO events(task_id,kind,sender,recipient,body) VALUES(?,?,?,?,?)",
        params![id, kind, actor, recipient, body],
    )?;
    if let Launch { options, .. } = c {
        return crate::worker::dispatch(tx, actor, id, options);
    }
    let event_id = tx.last_insert_rowid();
    if matches!(c, Answer { .. } | Revise { .. }) {
        tx.execute("UPDATE runs SET phase='queued',prompt_id='msg_'||lower(hex(randomblob(16))),
                    input_event=?,updated_at=unixepoch() WHERE task_id=? AND phase IN ('submitted','blocked')",
                   params![event_id,id])?;
    }
    Ok(json!({"task_id":id,"event_id":event_id,"state":state,"kind":kind,"recipient":recipient}))
}
