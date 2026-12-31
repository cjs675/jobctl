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
    task: i64,
    repo: PathBuf,
    base: String,
    branch: String,
    tree: PathBuf,
    model: String,
    session: String,
    prompt_id: String,
    input: String,
    phase: String,
}

pub enum Progress {
    Created(String),
    Watching,
    Submitted(String),
    Blocked(String),
    Failed(String),
}

impl DispatchOptions {
    pub(crate) fn validate_model(&self) -> Result<()> {
        if let Some(m) = &self.model {
            ensure!(
                !m.trim().is_empty() && !m.starts_with('-') && !m.contains(char::is_control),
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
            "SELECT lead,worker,state,e.id FROM tasks JOIN events e ON e.task_id=tasks.id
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
        // The latest event orders dispatches, answers and revisions by queue
        // entry, independently of task creation time. Only claim free slots.
        let jobs = tx
            .prepare(
                "SELECT r.task_id,repo,base,branch,worktree,model,session,prompt_id,body,phase,backend
            FROM runs r JOIN events e ON e.id=r.input_event
            WHERE phase IN ('queued','preparing','watching')
              AND r.task_id NOT IN (SELECT task_id FROM claimed)
            ORDER BY phase='queued', (SELECT max(id) FROM events WHERE task_id=r.task_id)
            LIMIT max(0, ? - (SELECT count(*) FROM claimed))",
            )?
            .query_map([self.limits.max_workers], |r| {
                Ok(Run {
                    task: r.get(0)?,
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
        let (phase, event) = match change {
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
        tx.commit()?;
        Ok(finished)
    }
}

impl Run {
    async fn record(&self, tx: &Mailbox, change: Progress) -> Result<()> {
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

    pub async fn supervise(mut self, tx: Mailbox) {
        let change = match self.execute(&tx).await {
            Ok(change) => change,
            Err(e) => Progress::Failed(format!(
                "{}: {}. Check `jobctl runs {}` before retrying.",
                self.backend.name(),
                e.to_string().lines().next().unwrap_or("worker failed"),
                self.task
            )),
        };
        if let Err(e) = self.record(&tx, change).await {
            eprintln!("task {} could not save result: {e:#}", self.task);
        }
    }

    async fn execute(&mut self, tx: &Mailbox) -> Result<Progress> {
        ensure!(
            self.phase != "preparing",
            "daemon stopped during dispatch, delivery uncertain"
        );
        if self.phase == "queued" {
            if self.session.is_empty() {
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
                git(&self.tree, &["branch", "--show-current"]).await? == self.branch,
                "worktree branch changed"
            );
        }
        match self.backend {
            Backend::Opencode => self.opencode_turn(tx).await,
            _ => self.cli_turn(tx).await,
        }
    }

    fn prompt(&self) -> String {
        format!(
            "You are the worker on task {}. Work only in this worktree on {}. \
                Keep changes local, commit your work when permitted, never push or merge. Do not invoke jobctl. \
                Report outcomes, checks, commit IDs and remaining risks in the final reply. \
                If you need a decision or cannot complete the task start the final reply with BLOCKED: and state why.\n\n{}",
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
