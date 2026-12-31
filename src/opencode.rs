use anyhow::{Context, Result, ensure};
use std::{path::Path, time::Duration};
use tokio::{process::Command, time::timeout};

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

use crate::{Command as Action, Request, store::Store};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::path::PathBuf;

pub struct Run {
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

pub fn dispatch(tx: &Transaction<'_>, req: &Request) -> Result<Value> {
    let Action::Dispatch {
        task,
        repo,
        model,
        base,
    } = &req.command
    else {
        unreachable!()
    };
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
        req.actor == lead,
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
    if let Some(m) = model {
        parse_model(m)?;
    }
    let suffix: String = tx.query_row("SELECT lower(hex(randomblob(4)))", [], |r| r.get(0))?;
    let name = format!("jobctl-{task}-{suffix}");
    let tree = repo
        .parent()
        .context("expected a repository below the filesystem root")?
        .join(&name);
    let branch = format!("exp/{name}");
    tx.execute(
        "INSERT INTO runs(task_id,repo,base,branch,worktree,model,input_event,prompt_id,phase)
        VALUES(?,?,?,?,?,?,?,'msg_'||lower(hex(randomblob(16))),'queued')",
        params![
            task,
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
            format!("OpenCode dispatch on {branch} at {base}")
        ],
    )?;
    Ok(
        json!({"task_id":task,"event_id":tx.last_insert_rowid(),"phase":"queued","worktree":tree,"branch":branch,"base":base}),
    )
}

fn parse_model(m: &str) -> Result<Value> {
    let (provider, id) = m.split_once('/').context("expected provider/model")?;
    ensure!(
        !provider.is_empty() && !id.is_empty() && !m.contains(char::is_whitespace),
        "expected provider/model"
    );
    Ok(json!({"providerID":provider,"id":id}))
}

impl Store {
    pub fn pending(&mut self, startup: bool) -> Result<Vec<Run>> {
        let tx = self.0.transaction()?;
        let jobs = tx
            .prepare(
                "SELECT r.task_id,repo,base,branch,worktree,model,session,prompt_id,body,phase
            FROM runs r JOIN events e ON e.id=r.input_event
            WHERE phase='queued' OR (? AND phase IN ('preparing','watching'))",
            )?
            .query_map([startup], |r| {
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
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if !jobs.is_empty() {
            tx.execute(
                "UPDATE runs SET phase='preparing',updated_at=unixepoch() WHERE phase='queued'",
                [],
            )?;
        }
        tx.commit()?;
        Ok(jobs)
    }

    pub fn progress(&mut self, task: i64, id: &str, change: Progress) -> Result<bool> {
        let tx = self.0.transaction()?;
        let (worker,lead):(String,String)=tx.query_row(
            "SELECT worker,lead FROM tasks t JOIN runs r ON r.task_id=t.id
             WHERE t.id=? AND r.prompt_id=? AND t.state='running' AND phase IN ('preparing','watching')",
            params![task,id],|r|Ok((r.get(0)?,r.get(1)?))).context("stale run")?;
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
        let notify = event.is_some();
        if let Some((kind, state, body)) = event {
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
        Ok(notify)
    }
}

use crate::daemon::{Envelope, Mailbox};
use tokio::sync::oneshot;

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
                "OpenCode: {}. Check `jobctl runs {}` before retrying.",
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
                let mut body = json!({"title":format!("jobctl #{} · {}",self.task,self.branch),
                    "location":{"directory":self.tree}});
                if !self.model.is_empty() {
                    body["model"] = parse_model(&self.model)?;
                }
                let info = self.api("/api/session", Some(body)).await?;
                let directory = info["location"]["directory"]
                    .as_str()
                    .context("missing session directory")?;
                ensure!(
                    Path::new(directory).canonicalize()? == self.tree,
                    "incorrect session worktree"
                );
                self.session = info["id"]
                    .as_str()
                    .context("missing session ID")?
                    .to_owned();
                ensure!(
                    self.session.starts_with("ses")
                        && self
                            .session
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
                    "invalid session ID"
                );
                self.record(tx, Progress::Created(self.session.clone()))
                    .await?;
            }
            ensure!(
                git(&self.tree, &["branch", "--show-current"]).await? == self.branch,
                "worktree branch changed"
            );
            let text = format!(
                "You are the worker on task {}. Work only in this worktree on {}. \
                Keep changes local, commit your work, never push or merge. Do not invoke jobctl. \
                Report outcomes, checks, commit IDs and remaining risks in the final reply. \
                If you need a decision or cannot complete the task start the final reply with BLOCKED: and state why.\n\n{}",
                self.task, self.branch, self.input
            );
            let payload = json!({"text":text,"id":self.prompt_id});
            ensure!(
                serde_json::to_vec(&payload)?.len() < 120_000,
                "prompt exceeds local CLI argument limit"
            );
            let response = self
                .api(
                    &format!("/api/session/{}/prompt", self.session),
                    Some(payload),
                )
                .await?;
            ensure!(
                response["sessionID"] == self.session && response["id"] == self.prompt_id,
                "prompt acknowledgement mismatch"
            );
            self.record(tx, Progress::Watching).await?;
        }
        // Reads are safe to retry. Never resend a prompt on a transport error.
        let mut failures = 0;
        loop {
            let path = format!("/api/session/{}/message?order=desc&limit=100", self.session);
            match self.api(&path, None).await {
                Ok(data) => {
                    failures = 0;
                    if let Some(result) = completed(&data, &self.prompt_id)? {
                        return Ok(result);
                    }
                }
                Err(e) if failures >= 2 => return Err(e),
                Err(_) => failures += 1,
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }

    async fn api(&self, path: &str, body: Option<Value>) -> Result<Value> {
        let mut cmd = Command::new("opencode");
        cmd.current_dir(&self.tree).kill_on_drop(true).args([
            "api",
            if body.is_some() { "POST" } else { "GET" },
            path,
        ]);
        if let Some(body) = body {
            cmd.arg("--data").arg(body.to_string());
        }
        let out = timeout(Duration::from_secs(30), cmd.output())
            .await
            .context("OpenCode API timed out")?
            .context("could not launch opencode api")?;
        ensure!(
            out.status.success(),
            "opencode api {path} failed ({})",
            out.status
        );
        let mut response: Value =
            serde_json::from_slice(&out.stdout).context("expected JSON from OpenCode")?;
        ensure!(
            response.get("data").is_some(),
            "missing OpenCode response data at {path}"
        );
        Ok(response["data"].take())
    }
}

fn completed(data: &Value, prompt_id: &str) -> Result<Option<Progress>> {
    let messages = data.as_array().context("expected OpenCode messages")?;
    let Some(index) = messages
        .iter()
        .position(|m| m["type"] == "user" && m["id"] == prompt_id)
    else {
        ensure!(
            messages.len() < 100,
            "prompt fell outside the message window"
        );
        return Ok(None);
    };
    let turn = &messages[..index];
    ensure!(
        !turn.iter().any(|m| m["type"] == "user"),
        "another user message interrupted this turn"
    );
    let Some(idle) = turn.iter().find(|m| m["type"] == "idle") else {
        return Ok(None);
    };
    ensure!(
        idle["outcome"] == "succeeded",
        "OpenCode outcome {}",
        idle["outcome"]
    );
    let reply = turn
        .iter()
        .find(|m| m["type"] == "assistant")
        .context("missing assistant reply")?;
    ensure!(
        reply["finish"] == "stop" && reply["error"].is_null(),
        "incomplete assistant reply"
    );
    let text = reply["content"]
        .as_array()
        .context("missing assistant content")?
        .iter()
        .filter(|part| part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.trim();
    ensure!(
        !text.is_empty() && text.len() <= crate::MAX_BODY,
        "empty or oversized reply"
    );
    Ok(Some(if text.starts_with("BLOCKED:") {
        Progress::Blocked(text.into())
    } else {
        Progress::Submitted(text.into())
    }))
}
