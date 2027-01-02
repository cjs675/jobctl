use crate::daemon::{Envelope, Mailbox};
use crate::{DispatchOptions, store::Store};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{process::Command, sync::oneshot, time::timeout};

mod cli;
mod opencode;
mod verify;

pub async fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = timeout(
        Duration::from_secs(60),
        Command::new("git")
            .env("LC_ALL", "C")
            .current_dir(repo)
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("Git timed out")?
    .with_context(|| format!("cannot run Git in '{}'", repo.display()))?;
    if !out.status.success() && args[0] == "rev-parse" {
        let detail = String::from_utf8_lossy(&out.stderr);
        if detail.contains("not a git repository") {
            anyhow::bail!("--repo '{}' is outside a Git repository.", repo.display());
        }
        if args.contains(&"--verify") && detail.contains("Needed a single revision") {
            anyhow::bail!(
                "--repo '{}' has no valid HEAD. Check its commits.",
                repo.display()
            );
        }
    }
    ensure!(
        out.status.success(),
        "git {} failed: {}",
        args[0],
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8(out.stdout)?.trim_end().to_owned())
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, ValueEnum, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    Opencode,
    Agy,
    Codex,
    #[value(alias = "claude-code")]
    Claude,
    Hermes,
    Amp,
    Pi,
    Omp,
    Copilot,
}

impl Backend {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Opencode => "opencode",
            Self::Agy => "agy",
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Hermes => "hermes",
            Self::Amp => "amp",
            Self::Pi => "pi",
            Self::Omp => "omp",
            Self::Copilot => "copilot",
        }
    }
}

impl rusqlite::types::FromSql for Backend {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        Self::from_str(value.as_str()?, false)
            .map_err(|e| rusqlite::types::FromSqlError::Other(e.into()))
    }
}

pub struct Run {
    backend: Backend,
    copilot_allow_all_tools_and_paths: bool,
    pub(crate) task: i64,
    pub(crate) feed: crate::attach::Feed,
    repo: PathBuf,
    base: String,
    branch: String,
    tree: PathBuf,
    model: String,
    session: String,
    prompt_id: String,
    input: String,
    phase: String,
    child: Option<tokio::process::Child>,
    remote_sent: bool,
    checks: Option<String>,
    interrupted_check: bool,
    cancelled: bool,
    usage: Usage,
    last_ping: std::time::Instant,
    elapsed: u64,
}

#[derive(Default, Clone, Copy)]
pub struct Usage {
    input: Option<i64>,
    cached: Option<i64>,
    output: Option<i64>,
    cost: Option<f64>,
}
impl Usage {
    fn capture(&mut self, u: &Value) {
        let count = |key: &str| u[key].as_i64().filter(|n| *n >= 0);
        self.input = count("input_tokens");
        self.cached = count("cached_input_tokens").or_else(|| count("cache_read_input_tokens"));
        self.output = count("output_tokens");
    }
}
pub enum Progress {
    FirstResponse,
    ToolCompleted,
    Heartbeat,
    Cancelled(String),
    Timeout(String),
    Usage(Usage),
    Created(String),
    Watching,
    Checking,
    Checked(verify::Outcome),
    Submitted(String),
    Blocked(String),
    Failed(String),
}

impl DispatchOptions {
    pub(crate) fn validate_model(&self) -> Result<()> {
        if let Some(m) = &self.model {
            ensure!(
                !m.trim().is_empty()
                    && m.len() <= 4096
                    && !m.starts_with('-')
                    && !m.contains(char::is_control),
                "invalid worker model"
            );
            if self.backend == Backend::Opencode {
                opencode::parse_model(m)?;
            }
        }
        Ok(())
    }
}

pub fn dispatch(
    tx: &Transaction<'_>,
    actor: &str,
    task: i64,
    options: &DispatchOptions,
) -> Result<Value> {
    let DispatchOptions {
        repo,
        backend,
        model,
        base,
    } = options;
    let (lead, worker, state, input): (String, String, String, i64) = tx
        .query_row(
            "SELECT lead,worker,CASE WHEN waiting_on IS NULL THEN state ELSE 'waiting' END,e.id FROM tasks JOIN events e ON e.task_id=tasks.id
         WHERE tasks.id=? AND e.kind='assigned'",
            [task],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .with_context(|| format!("task {task} not found. Check `jobctl board`."))?;
    ensure!(
        actor == lead,
        "only {lead} can dispatch task {task}. Check --as."
    );
    ensure!(
        state == "assigned",
        "task {task} is {state}. Pick an assigned task from `jobctl board`."
    );
    ensure!(
        repo.is_absolute()
            && matches!(base.len(), 40 | 64)
            && base.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid repository or commit"
    );
    options.validate_model()?;
    let suffix: String = tx.query_row("SELECT lower(hex(randomblob(4)))", [], |r| r.get(0))?;
    let name = format!("jobctl-{task}-{suffix}");
    let tree = repo
        .parent()
        .context("expected a repository below the filesystem root")?
        .join(&name);
    let branch = format!("exp/{name}");
    tx.execute(
        "INSERT INTO runs(task_id,backend,repo,base,branch,worktree,model,input_event,prompt_id,phase)
        VALUES(?,?,?,?,?,?,?,?,'msg_'||lower(hex(randomblob(16))),'queued')",
        params![
            task,
            backend.name(),
            repo.to_str(),
            base,
            branch,
            tree.to_str(),
            model.as_deref().unwrap_or(""),
            input
        ],
    )?;
    tx.execute("UPDATE tasks SET state='running' WHERE id=?", [task])?;
    tx.execute(
        "INSERT INTO events(task_id,kind,sender,recipient,body) VALUES(?,'dispatched',?,?,?)",
        params![
            task,
            lead,
            worker,
            format!("{} dispatch on {branch} at {base}", backend.name())
        ],
    )?;
    Ok(
        json!({"backend":backend,"task_id":task,"event_id":tx.last_insert_rowid(),"phase":"queued","worktree":tree,"branch":branch,"base":base}),
    )
}

impl Store {
    pub fn pending(&mut self) -> Result<Vec<Run>> {
        let tx = self.db.transaction()?;
        if tx.query_row("SELECT count(*) FROM claimed", [], |r| r.get::<_, u32>(0))?
            >= self.limits.max_workers
        {
            return Ok(vec![]);
        }
        // Recover every interrupted turn, even above reduced limits. They rank
        // first and consume slots before any queued turn can start.
        let jobs = tx
            .prepare(
                "WITH candidates AS (
             SELECT r.task_id, r.phase='queued' waiting,a.id,a.cancel_requested,a.check_status,coalesce(max(0,unixepoch()-a.started_ms/1000),0) elapsed,
                row_number() OVER (PARTITION BY r.backend ORDER BY r.phase='queued',a.id) AS position,
                coalesce(b.slots,?1) - (SELECT count(*) FROM claimed c JOIN runs active ON active.task_id=c.task_id WHERE active.backend=r.backend) available
             FROM runs r JOIN attempts a USING(prompt_id) LEFT JOIN backend_caps b ON b.backend=r.backend
             WHERE phase IN ('queued','preparing','watching') AND r.task_id NOT IN (SELECT task_id FROM claimed)
            )
            SELECT r.task_id,repo,base,branch,worktree,model,session,prompt_id,body,phase,backend,c.cancel_requested,c.elapsed,v.commands,c.check_status,c.id
            FROM candidates c JOIN runs r USING(task_id) JOIN events e ON e.id=r.input_event
            LEFT JOIN verification_plans v ON v.task_id=r.task_id
            WHERE NOT waiting OR position<=available ORDER BY waiting,c.id
            LIMIT max((SELECT count(*) FROM candidates WHERE NOT waiting),
                      ?1 - (SELECT count(*) FROM claimed))",
            )?
            .query_map([self.limits.max_workers], |r| {
                Ok(Run {
                    task: r.get(0)?,
                    feed:crate::attach::Feed::new(r.get(0)?,r.get(15)?),
                    repo: PathBuf::from(r.get::<_, String>(1)?),
                    base: r.get(2)?,
                    branch: r.get(3)?,
                    tree: PathBuf::from(r.get::<_, String>(4)?),
                    model: r.get(5)?,
                    session: r.get(6)?,
                    prompt_id: r.get(7)?,
                    input: r.get(8)?,
                    phase: r.get(9)?,
                    backend: r.get(10)?,
                    copilot_allow_all_tools_and_paths: self.limits.copilot_allow_all_tools_and_paths,
                    cancelled: r.get(11)?,
                    elapsed: r.get::<_, i64>(12)? as u64,
                    checks: r.get(13)?,
                    interrupted_check: r.get::<_, Option<String>>(14)?.as_deref() == Some("running"),
                    usage: Usage::default(),
                    last_ping: std::time::Instant::now(),
                    remote_sent: r.get::<_, String>(9)? == "watching",
                    child: None,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for job in &jobs {
            tx.execute("INSERT INTO claimed VALUES (?)", [job.task])?;
            if job.phase == "queued" {
                tx.execute(
                    "UPDATE runs SET phase='preparing',updated_at=unixepoch() WHERE task_id=?",
                    [job.task],
                )?;
            }
        }
        tx.commit()?;
        Ok(jobs)
    }

    pub fn progress(&mut self, task: i64, id: &str, change: Progress) -> Result<bool> {
        let tx = self.db.transaction()?;
        let (worker, lead): (String, String) = tx.query_row(
            "SELECT worker,lead FROM tasks t JOIN runs r ON r.task_id=t.id
             WHERE t.id=? AND r.prompt_id=? AND t.state='running' AND phase IN ('preparing','watching')",
            params![task, id], |r| Ok((r.get(0)?, r.get(1)?)),
        ).context("stale run")?;
        let cancel: bool = tx.query_row(
            "SELECT cancel_requested FROM attempts WHERE prompt_id=?",
            [id],
            |r| r.get(0),
        )?;
        let change = if cancel
            && matches!(
                change,
                Progress::Submitted(_)
                    | Progress::Checked(_)
                    | Progress::Blocked(_)
                    | Progress::Failed(_)
            ) {
            Progress::Cancelled(
                "Stop requested as the turn finished. Inspect the session before retrying.".into(),
            )
        } else {
            change
        };
        let mut repair = None;
        let change = match change {
            Progress::Checking => {
                ensure!(!cancel, "stop requested");
                tx.execute(
                    "UPDATE attempts SET check_status='running' WHERE prompt_id=?",
                    [id],
                )?;
                tx.execute("INSERT INTO turn_log(task_id,attempt,phase) SELECT task_id,id,'checking' FROM attempts WHERE prompt_id=?", [id])?;
                tx.commit()?;
                return Ok(false);
            }
            Progress::Checked(outcome) => {
                outcome.finish(&tx, &self.limits, task, id, &mut repair)?
            }
            other => other,
        };
        let timed_out = matches!(change, Progress::Timeout(_));
        let (phase, event) = match change {
            Progress::Checking | Progress::Checked(_) => unreachable!(),
            Progress::FirstResponse | Progress::ToolCompleted => {
                let signal = if matches!(change, Progress::FirstResponse) {
                    "first_response"
                } else {
                    "tool_completed"
                };
                tx.execute(
                    "INSERT INTO turn_log(task_id,attempt,phase)
                    SELECT task_id,id,? FROM attempts WHERE prompt_id=?",
                    params![signal, id],
                )?;
                tx.commit()?;
                return Ok(false);
            }
            Progress::Usage(u) => {
                tx.execute("UPDATE attempts SET input_tokens=?,cached_tokens=?,output_tokens=?,cost_usd=? WHERE prompt_id=?",params![u.input,u.cached,u.output,u.cost,id])?;
                tx.commit()?;
                return Ok(false);
            }
            Progress::Heartbeat => {
                tx.execute("UPDATE attempts SET activity_ms=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE prompt_id=?",[id])?;
                tx.commit()?;
                return Ok(false);
            }
            Progress::Cancelled(s) => ("cancelled", Some(("cancelled", "blocked", s))),
            Progress::Timeout(s) => ("failed", Some(("failed", "blocked", s))),
            Progress::Created(session) => {
                tx.execute(
                    "UPDATE runs SET session=? WHERE task_id=?",
                    params![session, task],
                )?;
                ("preparing", None)
            }
            Progress::Watching => ("watching", None),
            Progress::Submitted(text) => ("submitted", Some(("submitted", "submitted", text))),
            Progress::Blocked(text) => ("blocked", Some(("question", "blocked", text))),
            Progress::Failed(reason) => ("failed", Some(("failed", "blocked", reason))),
        };
        let finished = event.is_some();
        if let Some((kind, state, body)) = event {
            tx.execute("UPDATE attempts SET check_status='interrupted' WHERE prompt_id=? AND check_status='running'", [id])?;
            tx.execute("DELETE FROM claimed WHERE task_id=?", [task])?;
            tx.execute("UPDATE tasks SET state=? WHERE id=?", params![state, task])?;
            tx.execute(
                "INSERT INTO events(task_id,kind,sender,recipient,body) VALUES(?,?,?,?,?)",
                params![task, kind, worker, lead, body],
            )?;
        }
        tx.execute(
            "UPDATE runs SET phase=?,updated_at=unixepoch() WHERE task_id=?",
            params![phase, task],
        )?;
        if let Some(feedback) = repair {
            // Replace the just-finished slot with one revision in the same transaction.
            // Its new attempt rejoins the regular scheduler behind existing work.
            tx.execute(
                "INSERT INTO receipts VALUES((SELECT max(id) FROM events WHERE task_id=?))",
                [task],
            )?;
            crate::store::apply(&tx, &lead, &crate::Command::Revise { task, feedback })?;
        }
        if timed_out {
            tx.execute(
                "UPDATE attempts SET outcome='timeout' WHERE prompt_id=?",
                [id],
            )?;
        }
        tx.commit()?;
        Ok(finished)
    }
}

impl Run {
    async fn record(&self, tx: &Mailbox, change: Progress) -> Result<()> {
        match &change {
            Progress::Watching => self.feed.push("phase", "watching"),
            Progress::Checking => self.feed.push("phase", "checking"),
            _ => (),
        }
        let (send, read) = oneshot::channel();
        tx.upgrade()
            .context("daemon stopped")?
            .send(Envelope::Update(
                self.task,
                self.prompt_id.clone(),
                change,
                send,
            ))
            .await
            .map_err(|_| anyhow::anyhow!("daemon stopped"))?;
        read.await?.map_err(anyhow::Error::msg)
    }

    async fn heartbeat(&mut self, tx: &Mailbox) -> Result<()> {
        if self.last_ping.elapsed() >= Duration::from_secs(5) {
            self.record(tx, Progress::Heartbeat).await?;
            self.last_ping = std::time::Instant::now()
        }
        Ok(())
    }
    pub async fn supervise(mut self, tx: Mailbox, cancel: oneshot::Receiver<()>, seconds: u64) {
        self.feed.push(
            "phase",
            if self.phase == "queued" {
                "preparing"
            } else {
                "recovering"
            },
        );
        let remaining = seconds.saturating_sub(self.elapsed);
        let result = if self.cancelled {
            None
        } else if remaining == 0 {
            Some(Err(()))
        } else {
            tokio::select! {
                biased;
                _=cancel=>None,
                _=tokio::time::sleep(Duration::from_secs(remaining))=>Some(Err(())),
                r=self.execute(&tx)=>Some(Ok(r))
            }
        };
        // A cancelled stream future leaves the child owned by this supervisor.
        let stopped = self.stop_child().await;
        let change = match result {
            None | Some(Err(())) => {
                let detail = if self.backend == Backend::Opencode && self.remote_sent {
                    if matches!(
                        timeout(Duration::from_secs(5), self.interrupt()).await,
                        Ok(Ok(()))
                    ) {
                        "OpenCode interrupt sent. Check session before retrying."
                    } else {
                        "OpenCode interrupt unconfirmed. Remote work may continue. Inspect session."
                    }
                } else if stopped.is_err() {
                    "Local stop unconfirmed. Check the process group and worktree before retrying."
                } else {
                    "Stopped local turn. Inspect the worktree and any external activity."
                };
                if result.is_none() {
                    Progress::Cancelled(format!("Cancelled. {detail}"))
                } else {
                    Progress::Timeout(format!("Worker timed out after {seconds}s. {detail}"))
                }
            }
            Some(Ok(outcome)) => match outcome {
                Ok(change) => change,
                Err(e) => Progress::Failed(format!(
                    "{}: {}. Check `jobctl runs {}` before retrying.",
                    self.backend.name(),
                    e.to_string().lines().next().unwrap_or("worker failed"),
                    self.task
                )),
            },
        };
        if (self.usage.input.is_some() || self.usage.output.is_some() || self.usage.cost.is_some())
            && let Err(e) = self.record(&tx, Progress::Usage(self.usage)).await
        {
            eprintln!("task {} could not save usage: {e:#}", self.task);
        }
        if let Err(e) = self.record(&tx, change).await {
            self.feed.push("phase", "could not save result");
            eprintln!("task {} could not save result: {e:#}", self.task);
        } else {
            self.feed.push("phase", "finished");
        }
    }

    async fn execute(&mut self, tx: &Mailbox) -> Result<Progress> {
        ensure!(
            self.phase != "preparing",
            "daemon stopped during dispatch, delivery uncertain"
        );
        if self.phase == "queued" {
            if self.session.is_empty() && !self.tree.try_exists()? {
                git(
                    &self.repo,
                    &[
                        "worktree",
                        "add",
                        "-b",
                        &self.branch,
                        self.tree.to_str().context("invalid path")?,
                        &self.base,
                    ],
                )
                .await?;
            }
            ensure!(
                PathBuf::from(
                    git(
                        &self.tree,
                        &["rev-parse", "--path-format=absolute", "--git-common-dir"]
                    )
                    .await?
                )
                .canonicalize()?
                    == PathBuf::from(
                        git(
                            &self.repo,
                            &["rev-parse", "--path-format=absolute", "--git-common-dir"]
                        )
                        .await?
                    )
                    .canonicalize()?,
                "worktree repository changed"
            );
            ensure!(
                git(&self.tree, &["branch", "--show-current"]).await? == self.branch,
                "worktree branch changed"
            );
        }
        ensure!(
            !self.interrupted_check,
            "verification interrupted by restart, inspect the worktree"
        );
        let reply = match self.backend {
            Backend::Opencode => self.opencode_turn(tx).await,
            _ => self.cli_turn(tx).await,
        }?;
        self.remote_sent = false;
        if let Progress::Submitted(text) | Progress::Blocked(text) = &reply {
            self.feed.push("reply", text);
        }
        match (self.checks.take(), reply) {
            (Some(plan), Progress::Submitted(report)) => {
                self.record(tx, Progress::Checking).await?;
                self.verify(&plan, report).await
            }
            (_, reply) => Ok(reply),
        }
    }

    fn prompt(&self) -> String {
        let requirement = if self.checks.is_some() {
            "Automatic checks require a clean worktree. Commit intended changes before submitting. "
        } else {
            ""
        };
        format!(
            "You are the worker on task {}. Work only in this worktree on {}. \
                Keep changes local, commit your work when permitted, never push or merge. Do not invoke jobctl. \
                Report outcomes, checks, commit IDs and remaining risks in the final reply. \
                {requirement}If you need a decision or cannot complete the task start the final reply with BLOCKED: and state why.\n\n{}",
            self.task, self.branch, self.input
        )
    }
}

impl Progress {
    fn reply(text: &str) -> Result<Self> {
        let text = text.trim();
        ensure!(
            !text.is_empty() && text.len() <= crate::MAX_BODY,
            "empty or oversized reply"
        );
        Ok(if text.starts_with("BLOCKED:") {
            Progress::Blocked(text.into())
        } else {
            Progress::Submitted(text.into())
        })
    }
}
