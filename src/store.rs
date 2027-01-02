use crate::{Assignment, Command, Decision, Limits, MAX_BODY, Request, Scope};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, Params, Transaction, params};
use serde_json::{Value, json};
use std::path::Path;

mod backup;

pub const SCHEMA_VERSION: i64 = 12;

pub struct Store {
    pub(crate) db: Connection,
    pub(crate) limits: Limits,
    pub(crate) metrics: crate::perf::Metrics,
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Capacity {
    pub active: u32,
    pub queued: u32,
    pub max_workers: u32,
    pub max_queue: u32,
}

impl Store {
    pub fn open(path: &Path, limits: Limits) -> Result<Self> {
        let db = Connection::open(path)?;
        let version = db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?;
        ensure!(
            (0..=SCHEMA_VERSION).contains(&version),
            "unsupported schema {version}"
        );
        if version == 0 {
            ensure!(
                !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |r| r
                    .get::<_, bool>(0))?,
                "refusing to initialize a nonempty database with no schema version"
            );
        } else if version < SCHEMA_VERSION {
            let home = path.parent().context("missing database directory")?;
            backup::snapshot(&db, home, version).with_context(|| format!(
                "pre-migration backup failed in {}. Check free space and permissions. Schema {version} unchanged",
                home.join("backups").display()
            ))?;
        }
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
        )?;
        if version == 0 {
            db.execute_batch(include_str!("../migrations/001.sql"))?;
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
        if version < 6 {
            db.execute_batch(include_str!("../migrations/006.sql"))?;
        }
        if version < 7 {
            db.execute_batch(include_str!("../migrations/007.sql"))?;
        }
        if version < 8 {
            db.execute_batch(include_str!("../migrations/008.sql"))?;
        }
        if version < 9 {
            db.execute_batch(include_str!("../migrations/009.sql"))?;
        }
        if version < 10 {
            db.execute_batch(include_str!("../migrations/010.sql"))?;
        }
        if version < 11 {
            db.execute_batch(include_str!("../migrations/011.sql"))?;
        }
        if version < 12 {
            db.execute_batch(include_str!("../migrations/012.sql"))?;
        }
        db.execute_batch(
            "CREATE TEMP TABLE backend_caps(backend TEXT PRIMARY KEY, slots INTEGER NOT NULL)",
        )?;
        for (name, count) in &limits.backend_limit {
            db.execute(
                "INSERT INTO backend_caps VALUES(?,?)",
                params![name.name(), count],
            )
            .context("duplicate backend limit")?;
        }
        // Claims last only for this daemon. A restart must recover unfinished
        // turns before launching any queued prompts, even if the cap was lowered.
        db.execute_batch(
            "CREATE TEMP TABLE claimed (task_id INTEGER PRIMARY KEY);
            CREATE INDEX IF NOT EXISTS pending_runs ON runs(phase)
            WHERE phase IN ('queued','preparing','watching');",
        )?;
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
        Ok(Self {
            db,
            limits,
            metrics: Default::default(),
        })
    }

    pub(crate) fn capacity(&self) -> Result<Capacity> {
        Ok(self.db.query_row(
            "SELECT count(*) FILTER (WHERE phase!='queued'),count(*) FILTER (WHERE phase='queued')
             FROM runs WHERE phase IN ('queued','preparing','watching')",
            [],
            |row| {
                Ok(Capacity {
                    active: row.get(0)?,
                    queued: row.get(1)?,
                    max_workers: self.limits.max_workers,
                    max_queue: self.limits.max_queue,
                })
            },
        )?)
    }

    pub fn handle(&mut self, request: &Request) -> Result<Value> {
        let start = std::time::Instant::now();
        let result = self.handle_inner(request);
        if !matches!(request.command, Command::Perf { .. }) {
            self.metrics.record(&request.command, start.elapsed());
        }
        result
    }

    fn handle_inner(&mut self, request: &Request) -> Result<Value> {
        use Command::*;
        let Request { actor, command } = request;
        label(actor)?;
        let db = &self.db;
        match command {
            Control{task,prompt,retry}=>{
                // Only the store actor writes. Check the displayed attempt before transitioning.
                let current:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM runs WHERE task_id=? AND prompt_id=?)",params![task,prompt],|r|r.get(0))?;
                ensure!(current,"Worker attempt changed. Inspect again.");
                self.handle_inner(&Request{actor:actor.clone(),command:if *retry {Retry{task:*task,confirm:true}}else{Cancel{task:*task}}})
            }
            Perf{..}=>self.perf(),
            Catalog=>self.catalog(),
            Profile{action}=>self.profile(action),
            Retained{after}=>list(db,"SELECT task_id FROM runs JOIN tasks ON tasks.id=runs.task_id WHERE task_id>? AND lead=? AND state='approved' ORDER BY task_id LIMIT 100",params![after,actor]),
            GcPage{after,repo:Some(repo),open_only:true}=>list(db,"SELECT t.id task_id,t.state,r.repo,r.worktree,r.branch,r.base
                FROM tasks t JOIN runs r ON r.task_id=t.id WHERE t.state!='approved' AND t.id>? AND r.repo=?
                ORDER BY t.id LIMIT 100",params![after,repo.to_str()]),
            GcPage{after,repo,..}=>list(db,"SELECT r.task_id,t.lead,t.state,r.repo,r.worktree,r.branch,r.base,
                (SELECT unixepoch()-unixepoch(created_at) FROM events WHERE task_id=t.id AND kind='approved' ORDER BY id DESC LIMIT 1) approval_age
                FROM runs r JOIN tasks t ON t.id=r.task_id WHERE r.task_id>?1
                AND ((?2 IS NULL AND t.lead=?3 AND t.state='approved') OR r.repo=?2)
                ORDER BY r.task_id LIMIT 100",params![after,repo.as_deref().and_then(Path::to_str),actor]),
            Waiting{project}=>list(db,"SELECT id task_id,project,title,worker,state,waiting_on,target FROM deferred_runs d JOIN tasks ON id=d.task_id
                WHERE lead=?1 AND (?2 IS NULL OR project=?2) ORDER BY id",params![actor,project]),
            Inspect{task}=>self.inspect(*task),
            Stats{project,by,week}=>crate::lifecycle::stats(db,project.as_deref(),*by,*week),
            Events{project,after,..}=>crate::lifecycle::events(db,project.as_deref(),*after),
            Logs{task,after,..}=>crate::lifecycle::logs(db,*task,*after),
            Cancel{task}=>self.cancel(actor,*task),
            Daemon { action: crate::DaemonAction::Stop } => {
                let active: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM runs WHERE phase IN ('queued','preparing','watching'))",
                    [], |row| row.get(0),
                )?;
                ensure!(!active, "workers are active. Check `jobctl runs` and wait for them to finish.");
                Ok(json!({"status":"stopped"}))
            }
            Daemon { .. } => {
                let mut status = json!(self.capacity()?);
                status["status"] = json!("running");
                status["pid"] = json!(std::process::id());
                status["version"] = json!(env!("CARGO_PKG_VERSION"));
                Ok(status)
            }
            Subscribe | Serve(_) | Ui | Theme { .. } => bail!("expected a daemon request"),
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
            Runs { task } => runs(db, *task, &Scope::default()),
            Board { project } => board(db, &Scope { project: project.clone(), worker: None }),
            Inbox { .. } => inbox(db, actor, &Scope::default()),
            Workspace { scope, tab, since } => {
                // Every board change appends an event in the same transaction.
                let cursor: i64 = match &scope.project {
                    Some(project) => db.query_row("SELECT coalesce(max(id),0) FROM timeline WHERE project=?", [project], |r|r.get(0))?,
                    None => db.query_row("SELECT coalesce(max(id),0) FROM timeline", [], |r|r.get(0))?,
                };
                let groups = list(db,
                    "SELECT * FROM workspace_counts ORDER BY project,worker", [])?;
                let unread = inbox(db, actor, scope)?;
                let count = unread.as_array().context("invalid inbox response")?.len();
                let rows = match tab {
                    0 if *since == Some(cursor) => Value::Null,
                    0 => board(db, scope)?,
                    1 => unread,
                    2 => runs(db, None, scope)?,
                    _ => bail!("unknown dashboard tab"),
                };
                Ok(json!({"cursor":cursor,"groups":groups, "rows":rows, "unread":count, "capacity":self.capacity()?}))
            }
            History { task,after } => list(
                db,
                "SELECT id AS event_id,kind,sender,recipient,substr(body,1,240) AS preview,created_at
                 FROM events WHERE task_id=? AND id>? ORDER BY id",
                params![task,after],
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
                let tx = self.db.transaction()?;
                let (result,enqueued)=if let Once{key,command}=command {
                    ensure!(matches!(**command,Assign(_)|Dispatch{..}|Launch{..}|VerifiedLaunch{..}|Defer{..}),"invalid request");
                    label(key)?;
                    let data=serde_json::to_string(command)?;
                    if let Some((saved,reply))=tx.query_row("SELECT command,reply FROM requests WHERE actor=? AND key=?", params![actor,key],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()? {
                        ensure!(saved==data,"request ID already used with different input");
                        return Ok(serde_json::from_str(&reply)?)
                    }
                    let outcome=apply(&tx,actor,command)?;
                    tx.execute("INSERT INTO requests VALUES(?,?,?,?)",params![actor,key,data,outcome.0.to_string()])?;
                    outcome
                }else{apply(&tx,actor,command)?};
                if enqueued {
                    ensure!(queue_fits(&tx, &self.limits, None)?,
                        "worker queue full. Check `jobctl daemon status` and retry when capacity frees up.");
                }
                tx.commit()?;
                Ok(result)
            }
        }
    }
}

// A repair replaces its finishing turn. Count it as queued before consuming
// the repair budget, and reserve slots for older eligible turns first.
pub(crate) fn queue_fits(db: &Connection, limits: &Limits, replacing: Option<i64>) -> Result<bool> {
    Ok(db.query_row(
        "WITH counts AS (
            SELECT backend, count(*) AS total,
                   count(*) FILTER (WHERE phase='queued' OR task_id=?3) AS queued
            FROM runs WHERE phase IN ('queued','preparing','watching') GROUP BY backend
        )
        SELECT coalesce(sum(queued) - min(
            max(0, ?1 - sum(total-queued)),
            sum(min(queued, max(0, coalesce(slots,?1) - (total-queued))))
        ), 0) <= ?2
        FROM counts LEFT JOIN backend_caps USING(backend)",
        params![limits.max_workers, limits.max_queue, replacing],
        |r| r.get(0),
    )?)
}

fn board(db: &Connection, scope: &Scope) -> Result<Value> {
    let filter = if scope.project.is_some() {
        "project=?1"
    } else {
        "?1 IS NULL"
    };
    list(
        db,
        &format!(
            "SELECT id AS task_id,project,title,lead,worker,state,check_status,waiting_on,
                    CASE WHEN check_status='passed' THEN (
                        SELECT check_commit FROM attempts WHERE task_id=tasks.id ORDER BY id DESC LIMIT 1
                    ) END AS check_commit FROM tasks
         WHERE {filter} AND (?2 IS NULL OR worker=?2)
         ORDER BY id DESC LIMIT 100"
        ),
        params![scope.project, scope.worker],
    )
}

fn runs(db: &Connection, task: Option<i64>, scope: &Scope) -> Result<Value> {
    list(
        db,
        "SELECT task_id,backend,repo,base,branch,worktree,model,session,phase,updated_at
         FROM runs JOIN tasks ON tasks.id=runs.task_id
         WHERE (?1 IS NULL OR task_id=?1) AND (?2 IS NULL OR project=?2)
           AND (?3 IS NULL OR worker=?3) ORDER BY task_id DESC LIMIT 100",
        params![task, scope.project, scope.worker],
    )
}

fn inbox(db: &Connection, actor: &str, scope: &Scope) -> Result<Value> {
    list(
        db,
        "SELECT e.id AS event_id,task_id,project,title,kind,sender,
                substr(body,1,240) AS preview,created_at
         FROM unread u JOIN events e ON e.id=u.event_id JOIN tasks t ON t.id=e.task_id
         WHERE u.recipient=?1
           AND (?2 IS NULL OR project=?2) AND (?3 IS NULL OR worker=?3)
         ORDER BY u.event_id LIMIT 50",
        params![actor, scope.project, scope.worker],
    )
}

fn label(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= 100 && s.trim() == s && !s.chars().any(char::is_control),
        "invalid participant or project name"
    );
    Ok(())
}

pub(crate) fn list(db: &Connection, sql: &str, args: impl Params) -> Result<Value> {
    // List projections contain nullable IDs and text. Use SQL column aliases as wire keys.
    let mut stmt = db.prepare(sql)?;
    let rows = stmt.query_map(args, row_json)?;
    Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?))
}

pub(crate) fn row_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let mut obj = serde_json::Map::new();
    for (i, name) in r.as_ref().column_names().enumerate() {
        let value = match r.get_ref(i)? {
            rusqlite::types::ValueRef::Null => Value::Null,
            rusqlite::types::ValueRef::Integer(id) => json!(id),
            rusqlite::types::ValueRef::Real(n) => json!(n),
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
) -> Result<(Value, bool)> {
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
        ("question" | "failed" | "cancelled", Decision::Answer) => Command::Answer {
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

pub(crate) fn apply(tx: &Transaction, actor: &str, c: &Command) -> Result<(Value, bool)> {
    use Command::*;
    if let ReleaseTask { task, base } = c {
        return Ok((crate::dependencies::release(tx, actor, *task, base)?, true));
    }
    if let Retry { task, confirm } = c {
        ensure!(
            *confirm,
            "review the worktree, then retry with --confirm (may duplicate paid work)"
        );
        return Ok((crate::lifecycle::retry(tx, actor, *task)?, true));
    }
    let (id, kind, state, recipient, body) = if let Assign(assignment)
    | Launch { assignment, .. }
    | Defer { assignment, .. }
    | VerifiedLaunch { assignment, .. } = c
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
            Dispatch { task, options, .. } => {
                return Ok((crate::worker::dispatch(tx, actor, *task, options)?, true));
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
                "SELECT lead,worker,CASE WHEN waiting_on IS NULL THEN state ELSE 'waiting' END FROM tasks WHERE id=?",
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
    if let VerifiedLaunch { verify, .. }
    | Defer {
        verify: Some(verify),
        ..
    } = c
    {
        verify.validate()?;
        tx.execute(
            "INSERT INTO verification_plans(task_id,commands,max_retries) VALUES(?,?,?)",
            params![
                id,
                serde_json::to_string(&verify.commands)?,
                verify.max_retries
            ],
        )?;
    }
    if let Defer {
        options,
        after,
        target,
        ..
    } = c
    {
        return Ok((
            crate::dependencies::defer(tx, id, actor, options, after, target)?,
            false,
        ));
    }
    if let Launch { options, .. } | VerifiedLaunch { options, .. } = c {
        return Ok((crate::worker::dispatch(tx, actor, id, options)?, true));
    }
    let event_id = tx.last_insert_rowid();
    let enqueued = matches!(c, Answer { .. } | Revise { .. })
        && tx.execute(
            "UPDATE runs SET phase='queued',prompt_id='msg_'||lower(hex(randomblob(16))),
             input_event=?,updated_at=unixepoch() WHERE task_id=? AND phase IN ('submitted','blocked')",
            params![event_id, id],
        )? == 1;
    Ok((
        json!({"task_id":id,"event_id":event_id,"state":state,"kind":kind,"recipient":recipient}),
        enqueued,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_limits() -> Limits {
        Limits {
            copilot_allow_all_tools_and_paths: false,
            backend_limit: vec![],
            timeout: 3600,
            stall_after: 300,
            max_workers: 4,
            max_queue: 32,
        }
    }

    fn test_store() -> Store {
        Store::open(Path::new(":memory:"), test_limits()).unwrap()
    }

    #[test]
    fn sqlite_query_budgets() -> Result<()> {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let mut store = test_store();
        // One completed turn per task, with every message acknowledged. Keep the
        // normal indexes, full-text and timeline triggers active during setup.
        store.db.execute_batch("
            BEGIN;
            WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<10000)
            INSERT INTO tasks(id,project,lead,worker,title,state)
              SELECT n,'p'||(n%20),'lead','w'||(n%3),'task '||n,'approved' FROM ids;
            INSERT INTO events(task_id,kind,sender,recipient,body)
              SELECT id,'assigned',lead,worker,title FROM tasks ORDER BY id;
            INSERT INTO events(task_id,kind,sender,recipient,body)
              SELECT id,'started',worker,lead,'Working' FROM tasks;
            INSERT INTO events(task_id,kind,sender,recipient,body)
              SELECT id,'submitted',worker,lead,'Tests passed' FROM tasks;
            INSERT INTO events(task_id,kind,sender,recipient,body)
              SELECT id,'approved',lead,worker,'Reviewed' FROM tasks;
            INSERT INTO receipts SELECT id FROM events;
            INSERT INTO attempts(task_id,prompt_id,input_event,backend,model,queued_ms,started_ms,finished_ms,outcome)
              SELECT id,'prompt-'||id,id,'codex','test',1000,2000,3000,'submitted' FROM tasks;
            INSERT INTO turn_log(task_id,attempt,phase,at_ms)
              SELECT task_id,id,'first_response',2300 FROM attempts;
            INSERT INTO turn_log(task_id,attempt,phase,at_ms)
              SELECT task_id,id,'tool_completed',2400 FROM attempts;
            COMMIT;
        ")?;

        // Count small batches of SQLite VM operations across all statements in
        // each real store request. Runner load does not affect the budget.
        let mut check = |name: &str, command, budget| -> Result<Value> {
            let steps = Arc::new(AtomicUsize::new(0));
            let counter = Arc::clone(&steps);
            // Interrupt runaway queries here, before a lost index can stall CI.
            store.db.progress_handler(
                10,
                Some(move || counter.fetch_add(10, Ordering::Relaxed) >= budget),
            )?;
            let result = store.handle(&Request {
                actor: "lead".into(),
                command,
            });
            let used = steps.load(Ordering::Relaxed);
            println!("{name}: ~{used} SQLite VM steps (budget {budget})");
            ensure!(
                used > 0 && used <= budget,
                "{name}: measured {used} SQLite VM steps, budget {budget}. Check the query plan and indexes."
            );
            result
        };

        // These reads should only visit a bounded window, even with old data.
        let board = check("board", Command::Board { project: None }, 2_000)?;
        assert_eq!(board.as_array().unwrap().len(), 100);
        assert_eq!(board[0]["task_id"], 10_000);
        let archived = check(
            "empty project board",
            Command::Board {
                project: Some("quiet".into()),
            },
            200,
        )?;
        assert_eq!(archived, json!([]));
        let history = check("history", Command::History { task: 1, after: 0 }, 200)?;
        assert_eq!(history.as_array().unwrap().len(), 4);
        // Resume ten entries before the end of 40k task events and 20k turn logs.
        let events = check(
            "events",
            Command::Events {
                project: None,
                after: 59_990,
                follow: false,
            },
            1_500,
        )?;
        assert_eq!(events.as_array().unwrap().len(), 10);
        assert_eq!(events[0]["id"], 59_991);

        let quiet = check(
            "quiet project",
            Command::Events {
                project: Some("quiet".into()),
                after: 0,
                follow: false,
            },
            200,
        )?;
        assert_eq!(quiet, json!([]));
        let scoped = check(
            "project events",
            Command::Events {
                project: Some("p1".into()),
                after: 59_900,
                follow: false,
            },
            700,
        )?;
        assert_eq!(scoped.as_array().unwrap().len(), 5);
        assert!(
            scoped
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e["project"] == "p1")
        );
        let inbox = check("empty inbox", Command::Inbox { wait: 0 }, 200)?;
        assert_eq!(inbox, json!([]));
        let workspace = check(
            "workspace",
            Command::Workspace {
                since: None,
                scope: Scope::default(),
                tab: 0,
            },
            6_000,
        )?;
        assert_eq!(workspace["rows"], board);
        assert_eq!(workspace["groups"].as_array().unwrap().len(), 60);
        let stats = check(
            "stats",
            Command::Stats {
                project: None,
                week: false,
                by: crate::lifecycle::Group::Backend,
            },
            3_600_000,
        )?;
        assert_eq!(stats[0]["approved"], 10_000);
        assert_eq!(stats[0]["observed_tools"], 10_000);
        let stats = |week, project| Command::Stats {
            week,
            project,
            by: crate::lifecycle::Group::Backend,
        };
        let weekly = check("empty week", stats(true, None), 500)?;
        assert_eq!(weekly, json!([]));
        let scoped = check("project stats", stats(false, Some("p1".into())), 200_000)?;
        assert_eq!(scoped[0]["observed_tools"], 500);
        assert_eq!(scoped[0]["approved"], 500);
        Ok(())
    }

    #[test]
    fn migration_backup_is_private_standalone_and_includes_wal() -> Result<()> {
        use std::{fs, os::unix::fs::PermissionsExt};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("jobctl.db");
        let backups = dir.path().join("backups");
        let db = Connection::open(&path)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")?;
        db.execute_batch(include_str!("../migrations/001.sql"))?;
        db.execute_batch(
            "PRAGMA wal_checkpoint(TRUNCATE);
            INSERT INTO tasks VALUES(1,'demo','lead','worker','old task','assigned');
            INSERT INTO events(task_id,kind,sender,recipient,body)
            VALUES(1,'assigned','lead','worker','recoverable');",
        )?;
        assert!(dir.path().join("jobctl.db-wal").metadata()?.len() > 0);
        // Keep the original connection open so a plain file copy would miss the task.
        drop(Store::open(&path, test_limits())?);
        assert_eq!(
            db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            SCHEMA_VERSION
        );
        drop(db);
        drop(Store::open(&path, test_limits())?);
        let entries = fs::read_dir(&backups)?.collect::<std::io::Result<Vec<_>>>()?;
        assert_eq!(entries.len(), 1);
        let snapshot = entries[0].path();
        assert!(
            entries[0]
                .file_name()
                .to_string_lossy()
                .starts_with("jobctl-v1-")
        );
        assert_eq!(backups.metadata()?.permissions().mode() & 0o777, 0o700);
        assert_eq!(snapshot.metadata()?.permissions().mode() & 0o777, 0o600);
        let restored = dir.path().join("restored.db");
        fs::copy(&snapshot, &restored)?;
        let old = Connection::open(&restored)?;
        assert_eq!(
            old.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            1
        );
        assert_eq!(
            old.query_row("SELECT body FROM events WHERE id=1", [], |r| r
                .get::<_, String>(0))?,
            "recoverable"
        );
        drop(old);
        // Upgrading the restored copy must preserve the previous backup.
        let upgraded = Store::open(&restored, test_limits())?;
        assert_eq!(
            upgraded
                .db
                .query_row("SELECT count(*) FROM unread", [], |r| r.get::<_, i64>(0))?,
            1
        );
        assert!(snapshot.exists());
        assert_eq!(fs::read_dir(&backups)?.count(), 2);
        Ok(())
    }

    #[test]
    fn migration_backup_failure_blocks_changes_and_rejects_symlinks() -> Result<()> {
        use std::{fs, os::unix::fs::symlink};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("jobctl.db");
        let db = Connection::open(&path)?;
        db.execute_batch(include_str!("../migrations/001.sql"))?;
        let outside = tempfile::tempdir()?;
        symlink(outside.path(), dir.path().join("backups"))?;
        let err = Store::open(&path, test_limits())
            .err()
            .context("migration skipped the backup")?;
        assert!(err.to_string().contains("backup"));
        assert_eq!(fs::read_dir(outside.path())?.count(), 0);
        assert_eq!(
            db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            1
        );
        assert_eq!(
            db.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))?,
            "delete"
        );
        Ok(())
    }

    #[test]
    fn migration_backup_skips_fresh_current_and_unsupported_databases() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("jobctl.db");
        drop(Store::open(&path, test_limits())?);
        let store = Store::open(&path, test_limits())?;
        store
            .db
            .pragma_update(None, "user_version", SCHEMA_VERSION + 1)?;
        drop(store);
        assert!(Store::open(&path, test_limits()).is_err());
        Connection::open(&path)?.pragma_update(None, "user_version", 0)?;
        assert!(
            Store::open(&path, test_limits())
                .err()
                .unwrap()
                .to_string()
                .contains("nonempty")
        );
        assert!(!dir.path().join("backups").exists());
        Ok(())
    }

    #[test]
    fn upgrade_backfills_workspace_and_unread_events() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("jobctl.db");
        let db = Connection::open(&path)?;
        for script in [
            include_str!("../migrations/001.sql"),
            include_str!("../migrations/002.sql"),
            include_str!("../migrations/003.sql"),
            include_str!("../migrations/004.sql"),
            include_str!("../migrations/005.sql"),
            include_str!("../migrations/006.sql"),
            include_str!("../migrations/007.sql"),
            include_str!("../migrations/008.sql"),
        ] {
            db.execute_batch(script)?;
        }
        db.execute_batch("INSERT INTO tasks VALUES(1,'demo','lead','worker','a','running');
            INSERT INTO events(task_id,kind,sender,recipient,body) VALUES(1,'started','worker','lead','one'),(1,'question','worker','lead','two');
            INSERT INTO receipts VALUES(1);")?;
        drop(db);
        let mut store = Store::open(&path, test_limits())?;
        let snapshot = Request {
            actor: "lead".into(),
            command: Command::Workspace {
                since: None,
                tab: 1,
                scope: Scope::default(),
            },
        };
        let first = store.handle(&snapshot)?;
        assert_eq!(first["rows"][0]["event_id"], 2);
        assert_eq!(first["unread"], 1);
        assert_eq!(first["groups"][0]["running"], 1);
        assert_eq!(
            crate::lifecycle::events(&store.db, Some("demo"), 0)?
                .as_array()
                .unwrap()
                .len(),
            2
        );
        store.db.execute_batch(
            "BEGIN; UPDATE tasks SET state='blocked'; INSERT INTO receipts VALUES(2); ROLLBACK;",
        )?;
        assert_eq!(store.handle(&snapshot)?, first);
        store
            .db
            .execute_batch("UPDATE tasks SET state='approved'; INSERT INTO receipts VALUES(2);")?;
        let last = store.handle(&snapshot)?;
        assert_eq!(last["unread"], 0);
        assert_eq!(last["groups"][0]["open"], 0);
        assert_eq!(last["groups"][0]["running"], 0);
        Ok(())
    }

    #[test]
    fn workspace_scopes_before_limits_and_keeps_cli_views_global() {
        let mut store = test_store();
        store.db.execute_batch("
            WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<105)
            INSERT INTO tasks(id,project,lead,worker,title,state)
              SELECT n,CASE WHEN n<=2 THEN 'old' ELSE 'new' END,'lead',
                CASE WHEN n=2 THEN 'b' ELSE 'a' END,'sample','running' FROM ids;
            INSERT INTO events(task_id,kind,sender,recipient,body)
              SELECT id,'started',worker,lead,'hello' FROM tasks ORDER BY id DESC;
            INSERT INTO runs(task_id,repo,base,branch,worktree,model,prompt_id,input_event,phase)
              SELECT id,'repo','base','branch',printf('work-%d',id),'',printf('prompt-%d',id),106-id,'watching' FROM tasks;
        ").unwrap();
        let mut call = |command| {
            store
                .handle(&Request {
                    actor: "lead".into(),
                    command,
                })
                .unwrap()
        };
        let scope = Scope {
            project: Some("old".into()),
            worker: Some("a".into()),
        };
        for tab in 0..3 {
            let view = call(Command::Workspace {
                since: None,
                scope: scope.clone(),
                tab,
            });
            assert_eq!(view["rows"].as_array().unwrap().len(), 1);
            assert_eq!(view["rows"][0]["task_id"], 1);
            assert_eq!(view["unread"], 1);
            assert_eq!(view["groups"][0]["running"], 103);
        }
        assert_eq!(
            call(Command::Board { project: None })
                .as_array()
                .unwrap()
                .len(),
            100
        );
        assert_eq!(
            call(Command::Inbox { wait: 0 }).as_array().unwrap().len(),
            50
        );
        assert_eq!(
            call(Command::Runs { task: None }).as_array().unwrap().len(),
            100
        );
    }
}
