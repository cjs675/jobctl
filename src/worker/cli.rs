//! One subprocess per turn. Resume by the persisted session ID, never by recency.
use super::{Backend, Progress, Run};
use crate::{MAX_BODY, daemon::Mailbox};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{io::Read, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

const MAX_EVENT: u64 = 8 * 1024 * 1024;

impl Run {
    // Only allowlisted display fields. Never relay the raw worker protocol.
    fn display_event(&self, kind: &str, event: &Value) -> bool {
        let mut responded = false;
        let mut text = |v: &Value| {
            if let Some(s) = v.as_str().filter(|s| !s.trim().is_empty()) {
                self.feed.push("assistant", s);
                responded = true;
            }
        };
        match (self.backend, kind) {
            (Backend::Codex, "item.started" | "item.completed") => {
                let item = &event["item"];
                match item["type"].as_str() {
                    Some("agent_message") if kind == "item.completed" => text(&item["text"]),
                    Some("file_change") => {
                        for file in item["changes"].as_array().into_iter().flatten() {
                            if let Some(path) = file["path"].as_str() {
                                self.feed.push("file", path);
                            }
                        }
                    }
                    Some(tool @ ("command_execution" | "mcp_tool_call" | "web_search")) => {
                        self.feed.push(
                            "tool",
                            &format!(
                                "{tool} {}",
                                if kind == "item.started" {
                                    "started"
                                } else {
                                    "finished"
                                }
                            ),
                        );
                    }
                    _ => (),
                }
            }
            (Backend::Claude | Backend::Amp, "assistant") => {
                let body = &event["message"]["content"];
                text(body);
                for part in body.as_array().into_iter().flatten() {
                    if part["type"] == "text" {
                        text(&part["text"]);
                    } else if part["type"] == "tool_use" {
                        self.feed
                            .push("tool", part["name"].as_str().unwrap_or("tool call"));
                    }
                }
            }
            (Backend::Hermes, "text") => text(&event["text"]),
            (Backend::Copilot, "assistant.message") if event["data"]["phase"] == "final_answer" => {
                text(&event["data"]["content"])
            }
            (Backend::Copilot, "tool.execution_complete") => self.feed.push("tool", "finished"),
            (Backend::Pi | Backend::Omp, "tool_execution_start" | "tool_execution_end") => {
                self.feed.push("tool", kind)
            }
            (Backend::Agy, "step_update") => text(&event["step_update"]["text_delta"]),
            _ => (),
        }
        responded
    }

    pub(super) async fn stop_child(&mut self) -> Result<()> {
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        let Some(pid) = child.id() else { return Ok(()) };
        let signal = |sig| {
            // SAFETY: the worker was spawned as its own group leader. Keep it
            // unreaped through both signals so its PID cannot be reused.
            if unsafe { libc::kill(-(pid as i32), sig) } == 0 {
                return Ok(true);
            }
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ESRCH) {
                return Ok(false);
            }
            Err(error)
        };
        // Waiting for the leader here would miss descendants that outlive it.
        if signal(libc::SIGTERM)? {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            signal(libc::SIGKILL)?;
        }
        child.wait().await?;
        Ok(())
    }

    pub(super) async fn cli_turn(&mut self, tx: &Mailbox) -> Result<Progress> {
        // The previous process owned its stdout pipe. Re-dispatching would bill a second turn.
        ensure!(
            self.phase == "queued",
            "lost the CLI stream on restart, inspect the worktree"
        );
        self.stream(tx).await
    }

    fn invocation(&self) -> Result<(Command, String, Option<tempfile::NamedTempFile>)> {
        let mut cmd = Command::new(self.backend.name());
        cmd.current_dir(&self.tree)
            .process_group(0)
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
            Backend::Claude | Backend::Hermes => {
                if self.backend == Backend::Claude {
                    cmd.args([
                        "--print",
                        "--verbose",
                        "--output-format",
                        "stream-json",
                        "--permission-mode",
                        "acceptEdits",
                    ]);
                } else {
                    cmd.args([
                        "chat",
                        "--query-file",
                        "-",
                        "--format",
                        "stream-json",
                        "--in",
                    ])
                    .arg(&self.tree);
                }
                if !self.model.is_empty() {
                    cmd.arg("--model").arg(&self.model);
                }
                if !self.session.is_empty() {
                    cmd.arg("--resume").arg(&self.session);
                }
                prompt
            }
            Backend::Amp => {
                cmd.args(["--execute", "--stream-json", "--stream-json-input"]);
                if self.session.is_empty() {
                    cmd.args([
                        "--executor",
                        "local",
                        "--visibility",
                        "private",
                        "--no-archive-after-execute",
                    ]);
                    if !self.model.is_empty() {
                        cmd.arg("--mode").arg(&self.model);
                    }
                } else {
                    // Amp retains the selected mode on the thread.
                    cmd.args(["threads", "continue"]).arg(&self.session);
                }
                format!(
                    "{}\n",
                    json!({"type":"user","message":{"role":"user",
                    "content":[{"type":"text","text":prompt}]}})
                )
            }
            Backend::Pi | Backend::Omp => {
                cmd.args(["--mode", "json"]);
                if !self.model.is_empty() {
                    cmd.arg("--model").arg(&self.model);
                }
                // --session-id may create a new conversation when the original is missing.
                if !self.session.is_empty() {
                    cmd.arg("--session").arg(&self.session);
                }
                prompt
            }
            Backend::Copilot => {
                cmd.args(["--output-format", "json", "--no-ask-user"]);
                if self.copilot_allow_all_tools_and_paths {
                    cmd.args(["--allow-all-tools", "--allow-all-paths"]);
                }
                if !self.model.is_empty() {
                    cmd.arg("--model").arg(&self.model);
                }
                if !self.session.is_empty() {
                    cmd.arg(format!("--resume={}", self.session));
                }
                prompt
            }
            Backend::Opencode => unreachable!(),
        };
        Ok((cmd, input, last_message))
    }

    async fn stream(&mut self, tx: &Mailbox) -> Result<Progress> {
        let (mut cmd, input, last_message) = self.invocation()?;
        let mut child = cmd.spawn().with_context(|| {
            format!(
                "cannot start worker, check `{} --help` on the daemon's PATH",
                self.backend.name()
            )
        })?;
        let mut stdout = BufReader::new(child.stdout.take().context("missing stdout")?);
        let mut stdin = child.stdin.take().context("missing stdin")?;
        self.child = Some(child);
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
            let mut copilot_session_verified = false;
            let mut completed = false;
            let mut responded = false;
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
                let kind = event[if self.backend == Backend::Agy {
                    "event"
                } else {
                    "type"
                }]
                .as_str()
                .context("missing CLI event type")?;
                self.heartbeat(tx).await?;
                if started && !completed {
                    if self.display_event(kind, &event) && !responded {
                        self.record(tx, Progress::FirstResponse).await?;
                        responded = true;
                    }
                    if self.backend == Backend::Codex
                        && kind == "item.completed"
                        && matches!(
                            event["item"]["type"].as_str(),
                            Some("command_execution" | "mcp_tool_call" | "web_search")
                        )
                    {
                        self.record(tx, Progress::ToolCompleted).await?;
                    }
                }
                match (self.backend, kind) {
                    (Backend::Pi | Backend::Omp, "session") => {
                        ensure!(!started, "unexpected second session");
                        ensure!(event["cwd"].is_string(), "missing session worktree");
                        self.check_cwd(&event)?;
                        self.identify(tx, &event["id"]).await?;
                        started = true;
                    }
                    (Backend::Pi | Backend::Omp, "agent_start") => {
                        ensure!(started && !completed, "unexpected agent start");
                        response.clear();
                    }
                    (Backend::Pi | Backend::Omp, "agent_end") => {
                        ensure!(started && !completed, "unexpected agent end");
                        // Both protocols may close a model loop while the task is still running.
                        if event["willRetry"] == true || event["isTerminal"] == false {
                            response.clear();
                            continue;
                        }
                        response = pi_reply(&event)?;
                        completed = self.backend == Backend::Omp;
                    }
                    (Backend::Pi, "agent_settled") => {
                        ensure!(
                            event["aborted"] == false,
                            "Pi turn aborted or missing completion status"
                        );
                        ensure!(
                            started && !completed && !response.is_empty(),
                            "Pi settled without a final reply"
                        );
                        completed = true;
                    }
                    (Backend::Copilot, "session.start") => {
                        ensure!(!started && !completed, "unexpected second session");
                        self.check_cwd(&event["data"]["context"])?;
                        self.identify(tx, &event["data"]["sessionId"]).await?;
                        copilot_session_verified = true;
                        started = true;
                    }
                    (Backend::Copilot, "session.resume") => {
                        ensure!(!started && !completed, "unexpected second session");
                        ensure!(
                            !self.session.is_empty(),
                            "unexpected Copilot resume without a session"
                        );
                        self.check_cwd(&event["data"]["context"])?;
                        // Some CLI versions only echo the session ID on the result.
                        copilot_session_verified = self.check_copilot_session(&event)?;
                        self.record(tx, Progress::Watching).await?;
                        started = true;
                    }
                    (Backend::Copilot, "assistant.message") => {
                        ensure!(started && !completed, "unexpected assistant message");
                        if event["data"]["phase"] == "final_answer"
                            && let Some(text) = event["data"]["content"].as_str()
                            && !text.is_empty()
                        {
                            response = text.to_owned();
                        }
                    }
                    (Backend::Copilot, "tool.execution_complete") => {
                        ensure!(started && !completed, "unexpected tool completion");
                        self.record(tx, Progress::ToolCompleted).await?;
                    }
                    (Backend::Copilot, "result") => {
                        ensure!(started && !completed, "unexpected result");
                        ensure!(
                            self.check_copilot_session(&event)? || copilot_session_verified,
                            "missing resumed Copilot session ID"
                        );
                        ensure!(
                            event["exitCode"] == 0,
                            "turn failed, check Copilot login and model"
                        );
                        completed = true;
                    }
                    (Backend::Codex, "thread.started") | (Backend::Agy, "init") => {
                        ensure!(!started && !completed, "unexpected second session");
                        let id = if self.backend == Backend::Codex {
                            &event["thread_id"]
                        } else {
                            self.check_cwd(&event["init"])?;
                            &event["conversation_id"]
                        };
                        self.identify(tx, id).await?;
                        started = true;
                    }
                    (Backend::Claude | Backend::Amp | Backend::Hermes, "system")
                        if event["subtype"] == "init" =>
                    {
                        ensure!(!started && !completed, "unexpected second session");
                        self.check_cwd(&event)?;
                        // Hermes can emit init before its gateway assigns the ID.
                        if self.backend != Backend::Hermes || event["session_id"] != "" {
                            self.identify(tx, &event["session_id"]).await?;
                        }
                        started = true;
                    }
                    (Backend::Claude | Backend::Amp | Backend::Hermes, "result") => {
                        ensure!(started && !completed, "unexpected result");
                        let reply = if self.backend == Backend::Hermes {
                            ensure!(
                                event["exit_code"] == 0 && event["error"].is_null(),
                                "turn failed, check Hermes provider and model"
                            );
                            &event["text"]
                        } else {
                            ensure!(
                                event["subtype"] == "success" && event["is_error"] == false,
                                "turn failed, check worker login and configuration"
                            );
                            &event["result"]
                        };
                        if self.session.is_empty() {
                            self.identify(tx, &event["session_id"]).await?;
                        }
                        ensure!(event["session_id"] == self.session, "session ID changed");
                        self.usage.capture(&event["usage"]);
                        self.usage.cost = event["total_cost_usd"].as_f64().filter(|v| *v >= 0.);
                        response = reply.as_str().context("missing response")?.to_owned();
                        completed = true;
                    }
                    (Backend::Codex, "turn.failed") => {
                        bail!("turn failed, check Codex login and model")
                    }
                    (Backend::Codex, "turn.completed") => {
                        self.usage.capture(&event["usage"]);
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
        let status = self
            .child
            .as_mut()
            .context("missing worker")?
            .wait()
            .await?;
        self.child = None;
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

    fn check_copilot_session(&self, event: &Value) -> Result<bool> {
        let mut verified = false;
        for id in [event.get("sessionId"), event["data"].get("sessionId")]
            .into_iter()
            .flatten()
        {
            ensure!(id == &self.session, "session ID changed");
            verified = true;
        }
        Ok(verified)
    }

    fn check_cwd(&self, init: &Value) -> Result<()> {
        if let Some(cwd) = init["cwd"].as_str() {
            ensure!(
                std::path::Path::new(cwd).canonicalize()? == self.tree,
                "incorrect {} session worktree",
                self.backend.name()
            );
        }
        Ok(())
    }

    async fn identify(&mut self, tx: &Mailbox, value: &Value) -> Result<()> {
        let id = value.as_str().context("missing CLI session ID")?;
        ensure!(
            !id.is_empty()
                && id.len() <= 128
                && !id.starts_with('-')
                && !id.eq_ignore_ascii_case("latest")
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

/// Pi and Oh My Pi include tool calls, intermediate answers and thinking in the run.
fn pi_reply(event: &Value) -> Result<String> {
    let last = event["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .context("missing final message")?;
    ensure!(
        last["role"] == "assistant"
            && last["stopReason"] == "stop"
            && last["errorMessage"].is_null(),
        "incomplete assistant reply, check the worker session"
    );
    let mut reply = String::new();
    for block in last["content"]
        .as_array()
        .context("missing assistant content")?
    {
        if block["type"] == "text" {
            reply.push_str(block["text"].as_str().context("invalid text block")?);
        }
    }
    Ok(reply)
}
