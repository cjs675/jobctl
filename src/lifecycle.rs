use crate::{
    Command, Request, daemon, output,
    store::{Store, list, row_json},
    worker::Backend,
};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use rusqlite::{Connection, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use tokio::io::AsyncReadExt;

#[derive(Clone, Copy, ValueEnum, Serialize, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Backend,
    Project,
    Model,
}

pub fn parse_limit(s: &str) -> Result<(Backend, u32), String> {
    let (name, n) = s.split_once('=').ok_or("expected backend=limit")?;
    let n = n
        .parse()
        .ok()
        .filter(|n| (1..=128).contains(n))
        .ok_or("expected limit 1–128")?;
    Ok((Backend::from_str(name, false)?, n))
}

impl Store {
    pub fn inspect(&self, task: i64) -> Result<Value> {
        let mut data=self.db.query_row("SELECT t.id AS task_id,t.project,t.lead,t.worker,t.state,t.waiting_on,t.title,r.backend,r.model,r.phase,r.base,r.branch,r.repo,r.worktree,r.session,r.prompt_id,a.check_status,a.check_commit,
            (SELECT repairs FROM verification_plans WHERE task_id=t.id) repairs,
            (SELECT max_retries FROM verification_plans WHERE task_id=t.id) max_retries,
            (SELECT unixepoch()-unixepoch(created_at) FROM events WHERE task_id=t.id AND kind='approved' ORDER BY id DESC LIMIT 1) AS approval_age,
            a.cancel_requested,CASE WHEN r.phase IN ('preparing','watching') THEN (unixepoch('subsec')*1000-coalesce(a.activity_ms,r.updated_at*1000))>=? ELSE 0 END AS stalled
            FROM tasks t LEFT JOIN runs r ON t.id=r.task_id LEFT JOIN attempts a USING(prompt_id) WHERE t.id=?",params![i64::from(self.limits.stall_after)*1000,task],row_json).context("task not found")?;
        crate::dependencies::describe(&self.db, task, &mut data)?;
        data["stalled"] = json!(data["stalled"] == 1);
        data["attempts"]=list(&self.db,"SELECT * FROM (SELECT id,backend,model,input_event,check_status,check_commit,queued_ms,started_ms,finished_ms,activity_ms,outcome,
            max(0,started_ms-queued_ms) AS queue_ms,max(0,finished_ms-started_ms) AS duration_ms,input_tokens,cached_tokens,output_tokens,cost_usd,
            max(0,first_ms-started_ms) first_response_ms,observed_tools
            FROM attempts LEFT JOIN (
                SELECT attempt,min(at_ms) FILTER(WHERE phase='first_response') first_ms,
                    sum(1) FILTER(WHERE phase='tool_completed') observed_tools
                FROM turn_log WHERE task_id=?1 AND phase IN ('first_response','tool_completed') GROUP BY attempt
            ) ON attempt=attempts.id WHERE task_id=?1 ORDER BY id DESC LIMIT 100) ORDER BY id",[task])?;
        Ok(data)
    }

    pub fn cancel(&mut self, actor: &str, task: i64) -> Result<Value> {
        let tx = self.db.transaction()?;
        if let Some(cancelled) = crate::dependencies::cancel(&tx, actor, task)? {
            tx.commit()?;
            return Ok(cancelled);
        }
        let (lead,phase,prompt):(String,String,String)=tx.query_row(
            "SELECT lead,phase,prompt_id FROM tasks JOIN runs ON tasks.id=runs.task_id WHERE tasks.id=? AND state='running' AND phase IN ('queued','preparing','watching')",
            [task],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).context("no active worker for this task")?;
        ensure!(actor == lead, "only the task lead can cancel");
        tx.execute(
            "UPDATE attempts SET cancel_requested=1 WHERE prompt_id=?",
            [&prompt],
        )?;
        let state = if phase == "queued" {
            tx.execute(
                "UPDATE runs SET phase='cancelled',updated_at=unixepoch() WHERE task_id=?",
                [task],
            )?;
            tx.execute("UPDATE tasks SET state='blocked' WHERE id=?", [task])?;
            tx.execute("INSERT INTO events(task_id,kind,sender,recipient,body) VALUES(?,'cancelled',?,?,'Cancelled before worker launch')",params![task,lead,lead])?;
            "cancelled"
        } else {
            "cancelling"
        };
        tx.commit()?;
        Ok(json!({"task_id":task,"phase":state}))
    }
}

pub fn retry(tx: &Transaction, actor: &str, task: i64) -> Result<Value> {
    let (lead,worker):(String,String)=tx.query_row(
        "SELECT lead,worker FROM tasks t JOIN runs r ON t.id=r.task_id WHERE t.id=? AND state='blocked' AND phase IN ('failed','cancelled')
        AND (SELECT kind FROM events WHERE task_id=t.id ORDER BY id DESC LIMIT 1) IN ('failed','cancelled')",
        [task],|r|Ok((r.get(0)?,r.get(1)?))).context("only a failed or cancelled turn can be retried")?;
    ensure!(actor == lead, "only the task lead can retry");
    tx.execute("UPDATE tasks SET state='running' WHERE id=?", [task])?;
    tx.execute("UPDATE runs SET phase='queued',prompt_id='msg_'||lower(hex(randomblob(16))),updated_at=unixepoch() WHERE task_id=?",[task])?;
    tx.execute("INSERT INTO events(task_id,kind,sender,recipient,body) VALUES(?,'retry',?,?,'Lead requested another attempt')",params![task,lead,worker])?;
    Ok(json!({"task_id":task,"event_id":tx.last_insert_rowid(),"phase":"queued"}))
}

pub fn stats(db: &Connection, project: Option<&str>, by: Group, week: bool) -> Result<Value> {
    let group = match by {
        Group::Project => "project",
        Group::Backend => "backend",
        Group::Model => "backend,model",
    };
    // Keep project and date predicates indexable. Read signals only for matching attempts.
    let scope = if project.is_some() {
        "t.project=?1"
    } else {
        "?1 IS NULL"
    };
    let period = if week {
        "AND a.queued_ms BETWEEN (unixepoch('subsec')-604800)*1000 AND unixepoch('subsec')*1000"
    } else {
        ""
    };
    // Match the worker reply to its immediate lead decision. A retry may share
    // the original input event, so only completed handoffs can incur wait time.
    list(db,&format!("WITH turns AS (
        SELECT a.*,t.project,e.kind input_kind,
          (SELECT min(at_ms) FROM turn_log WHERE attempt=a.id AND phase='first_response') first_ms,
          (SELECT nullif(count(*),0) FROM turn_log WHERE attempt=a.id AND phase='tool_completed') observed_tools,
          CASE WHEN outcome IN ('submitted','blocked') THEN
            (SELECT id FROM events WHERE task_id=a.task_id AND id>a.input_event
             AND kind IN ('submitted','question') ORDER BY id LIMIT 1) END reply_id
        FROM attempts a JOIN tasks t ON t.id=a.task_id JOIN events e ON e.id=a.input_event
        WHERE {scope} {period}
    ), measured AS (
        SELECT a.*,d.kind decision,
          CAST(round(max(0,unixepoch(d.created_at,'subsec')-unixepoch(r.created_at,'subsec'))*1000) AS INTEGER) wait_ms
        FROM turns a LEFT JOIN events r ON r.id=a.reply_id
        LEFT JOIN events d ON d.id=(SELECT id FROM events WHERE task_id=r.task_id AND id>r.id ORDER BY id LIMIT 1)
            AND d.kind IN ('approved','revision','answer')
    )
    SELECT {group},count(*) attempts,count(DISTINCT task_id) tasks,
        count(*) FILTER(WHERE decision='approved') approved,
        count(*) FILTER(WHERE outcome='submitted') submitted,
        count(*) FILTER(WHERE outcome='cancelled') cancelled,count(*) FILTER(WHERE outcome='blocked') blocked,
        count(*) FILTER(WHERE outcome IN ('failed','timeout')) failed,count(*) FILTER(WHERE outcome='timeout') timeouts,
        count(*) FILTER(WHERE outcome IS NULL) pending, count(DISTINCT input_event) FILTER(WHERE input_kind='revision') revisions,
        round(avg(max(0,started_ms-queued_ms)),1) avg_queue_ms,round(avg(max(0,finished_ms-started_ms)),1) avg_duration_ms,
        round(avg(max(0,first_ms-started_ms)),1) avg_first_response_ms,sum(observed_tools) observed_tools,
        sum(max(0,finished_ms-started_ms)) agent_ms,sum(wait_ms) human_wait_ms,
        sum(input_tokens) input_tokens,sum(cached_tokens) cached_tokens,sum(output_tokens) output_tokens,sum(cost_usd) cost_usd,
        count(input_tokens) metered_attempts,count(cost_usd) priced_attempts,
        CASE WHEN count(cost_usd)=count(*) THEN sum(cost_usd)/nullif(count(*) FILTER(WHERE decision='approved'),0) END cost_per_approval_usd
        FROM measured GROUP BY {group} ORDER BY {group}"),[project])
}

pub fn events(db: &Connection, project: Option<&str>, after: i64) -> Result<Value> {
    // Only terminal rows expose final usage and outcomes. Replaying an earlier
    // signal must never attribute future measurements to that signal.
    let filter = if project.is_some() {
        "AND x.project=?2"
    } else {
        ""
    };
    let sql = format!("SELECT 1 version,x.id,coalesce(e.task_id,l.task_id) task_id,x.project,x.event_id,l.attempt,
        coalesce(l.at_ms,CAST(round(unixepoch(e.created_at,'subsec')*1000) AS INTEGER)) at_ms,
        coalesce('task.'||e.kind,'turn.'||l.phase) kind,a.backend,a.model,
        CASE WHEN l.phase IN ('first_response','tool_completed') THEN max(0,l.at_ms-a.started_ms) END elapsed_ms,
        f.outcome,max(0,f.started_ms-f.queued_ms) queue_ms,max(0,f.finished_ms-f.started_ms) duration_ms,
        f.input_tokens,f.cached_tokens,f.output_tokens,f.cost_usd
        FROM timeline x LEFT JOIN events e ON e.id=x.event_id LEFT JOIN turn_log l ON l.id=x.log_id
        LEFT JOIN attempts a ON a.id=l.attempt
        LEFT JOIN attempts f ON f.id=l.attempt AND l.phase IN ('submitted','blocked','failed','cancelled')
        WHERE x.id>?1 {filter} ORDER BY x.id LIMIT 1000");
    match project {
        Some(name) => list(db, &sql, params![after, name]),
        None => list(db, &sql, [after]),
    }
}

pub fn logs(db: &Connection, task: i64, after: i64) -> Result<Value> {
    let _: i64 = db
        .query_row("SELECT id FROM tasks WHERE id=?", [task], |r| r.get(0))
        .context("task not found")?;
    list(db,"SELECT l.id,l.at_ms,l.task_id,l.attempt,l.phase,a.backend,a.model,a.outcome
        FROM turn_log l JOIN attempts a ON a.id=l.attempt WHERE l.task_id=? AND l.id>? ORDER BY l.id LIMIT 1000",params![task,after])
}

pub async fn follow(
    home: &Path,
    actor: String,
    source: Command,
    auto: bool,
    json: bool,
) -> Result<()> {
    let mut stream = daemon::subscribe(home, &actor, auto).await?;
    let mut after = match &source {
        Command::Events { after, .. } | Command::Logs { after, .. } => *after,
        _ => unreachable!(),
    };
    loop {
        let value = daemon::call(
            home,
            Request {
                actor: actor.clone(),
                command: match &source {
                    Command::Logs { task, .. } => Command::Logs {
                        task: *task,
                        follow: false,
                        after,
                    },
                    Command::Events { project, .. } => Command::Events {
                        project: project.clone(),
                        follow: false,
                        after,
                    },
                    _ => unreachable!(),
                },
            },
            false,
        )
        .await?;
        let rows = value.as_array().context("invalid logs")?;
        for row in rows {
            after = row["id"].as_i64().context("invalid log ID")?;
            if json {
                println!("{row}")
            } else {
                println!("{}", output::log_line(row))
            }
        }
        if rows.len() < 1000 && stream.read(&mut [0; 128]).await? == 0 {
            return Ok(());
        }
    }
}
