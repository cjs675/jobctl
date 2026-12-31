//! One subprocess per turn. Resume by the persisted session ID, never by recency.
use super::{Backend, Progress, Run};
use crate::{MAX_BODY, daemon::Mailbox};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{io::Read, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

const MAX_EVENT: u64 = 8 * 1024 * 1024;

impl Run {
    pub(super) async fn cli_turn(&mut self, tx: &Mailbox) -> Result<Progress> {
        // The previous process owned its stdout pipe. Re-dispatching would bill a second turn.
        ensure!(
            self.phase == "queued",
            "lost the CLI stream on restart, inspect the worktree"
        );
        timeout(Duration::from_secs(3600), self.stream(tx))
            .await
            .context("worker exceeded one hour")?
    }

    async fn stream(&mut self, tx: &Mailbox) -> Result<Progress> {
        let mut cmd = Command::new(self.backend.name());
        cmd.current_dir(&self.tree)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let prompt = self.prompt();
        let mut last_message = None;
        let input = match self.backend {
            Backend::Codex => {
                // The dedicated last-message file excludes commentary and command output.
                let file = tempfile::NamedTempFile::new()?;
                cmd.args([
                    "exec",
                    "--sandbox",
                    "workspace-write",
                    "--json",
                    "--output-last-message",
                ])
                .arg(file.path());
                last_message = Some(file);
                if !self.model.is_empty() {
                    cmd.arg("--model").arg(&self.model);
                }
                if !self.session.is_empty() {
                    cmd.arg("resume").arg(&self.session);
                }
                cmd.arg("-");
                prompt
            }
            Backend::Agy => {
                cmd.args([
                    "--sandbox",
                    "--mode",
                    "accept-edits",
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                ]);
                if !self.model.is_empty() {
                    cmd.arg("--model").arg(&self.model);
                }
                if !self.session.is_empty() {
                    cmd.arg("--conversation").arg(&self.session);
                }
                format!("{}\n", json!({"event":"user","message":{"content":prompt}}))
            }
            Backend::Opencode => unreachable!(),
        };
        let mut child = cmd
            .spawn()
            .context("cannot start worker, check the daemon's PATH")?;
        let mut stdout = BufReader::new(child.stdout.take().context("missing stdout")?);
        let mut stdin = child.stdin.take().context("missing stdin")?;
        // Drain stdout concurrently. Large specifications may fill a pipe before initialization.
        let send = async move {
            stdin
                .write_all(input.as_bytes())
                .await
                .context("worker closed stdin")?;
            drop(stdin);
            Ok::<_, anyhow::Error>(())
        };
        let receive = async {
            let mut started = false;
            let mut completed = false;
            let mut response = String::new();
            let mut line = Vec::new();
            loop {
                line.clear();
                let size = (&mut stdout)
                    .take(MAX_EVENT + 1)
                    .read_until(b'\n', &mut line)
                    .await?;
                if size == 0 {
                    break;
                }
                ensure!(size as u64 <= MAX_EVENT, "oversized CLI event");
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let event: Value = serde_json::from_slice(&line).context("invalid CLI event")?;
                let kind = event[if self.backend == Backend::Codex {
                    "type"
                } else {
                    "event"
                }]
                .as_str()
                .context("missing CLI event type")?;
                match (self.backend, kind) {
                    (Backend::Codex, "thread.started") | (Backend::Agy, "init") => {
                        ensure!(!started && !completed, "unexpected second session");
                        let field = if self.backend == Backend::Codex {
                            "thread_id"
                        } else {
                            if let Some(cwd) = event["init"]["cwd"].as_str() {
                                ensure!(
                                    std::path::Path::new(cwd).canonicalize()? == self.tree,
                                    "incorrect agy session worktree"
                                );
                            }
                            "conversation_id"
                        };
                        self.identify(tx, &event[field]).await?;
                        started = true;
                    }
                    (Backend::Codex, "turn.failed") => {
                        bail!("turn failed, check Codex login and model")
                    }
                    (Backend::Codex, "turn.completed") => {
                        ensure!(started && !completed, "unexpected completion event");
                        completed = true;
                    }
                    (Backend::Agy, "result") => {
                        let result = &event["result"];
                        if result["status"] != "SUCCESS" {
                            if result["error"]
                                .as_str()
                                .is_some_and(|s| s.contains("authentication"))
                            {
                                bail!("authentication required, run `agy login`")
                            }
                            bail!("turn failed, check agy login and model")
                        }
                        ensure!(!completed, "duplicate result");
                        if !started {
                            self.identify(tx, &result["conversation_id"]).await?;
                            started = true;
                        }
                        ensure!(
                            result["conversation_id"] == self.session,
                            "conversation ID changed"
                        );
                        response = result["response"]
                            .as_str()
                            .context("missing response")?
                            .to_owned();
                        completed = true;
                    }
                    _ => {}
                }
            }
            Ok::<_, anyhow::Error>((completed, response))
        };
        let ((), (completed, mut response)) = tokio::try_join!(send, receive)?;
        let status = child.wait().await?;
        ensure!(status.success(), "worker exited unsuccessfully ({status})");
        ensure!(completed, "worker exited without a completed turn");
        if let Some(file) = last_message {
            // Read only the private last-message file, with a hard limit on reply size.
            file.reopen()?
                .take(MAX_BODY as u64 + 1)
                .read_to_string(&mut response)?;
            ensure!(response.len() <= MAX_BODY, "oversized final reply");
        }
        Progress::reply(&response)
    }

    async fn identify(&mut self, tx: &Mailbox, value: &Value) -> Result<()> {
        let id = value.as_str().context("missing CLI session ID")?;
        ensure!(
            !id.is_empty()
                && id.len() <= 128
                && !id.starts_with('-')
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "invalid CLI session ID"
        );
        ensure!(
            self.session.is_empty() || self.session == id,
            "resumed a different session"
        );
        if self.session.is_empty() {
            self.session = id.to_owned();
            self.record(tx, Progress::Created(self.session.clone()))
                .await?;
        }
        self.record(tx, Progress::Watching).await
    }
}
