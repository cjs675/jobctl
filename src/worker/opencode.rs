use super::{Progress, Run};
use crate::daemon::Mailbox;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::{process::Command, time::timeout};

pub(super) fn parse_model(m: &str) -> Result<Value> {
    let (provider, id) = m.split_once('/').context("expected provider/model")?;
    ensure!(
        !provider.is_empty() && !id.is_empty() && !m.contains(char::is_whitespace),
        "expected provider/model"
    );
    Ok(json!({"providerID":provider,"id":id}))
}

impl Run {
    pub(super) async fn interrupt(&self) -> Result<()> {
        let data = self
            .api(
                &format!("/api/session/{}/interrupt", self.session),
                Some(json!({})),
            )
            .await?;
        ensure!(data != false, "interrupt rejected");
        Ok(())
    }
    pub(super) async fn opencode_turn(&mut self, tx: &Mailbox) -> Result<Progress> {
        if self.phase == "queued" {
            if self.session.is_empty() {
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
            let text = self.prompt();
            let payload = json!({"text":text,"id":self.prompt_id});
            ensure!(
                serde_json::to_vec(&payload)?.len() < 120_000,
                "prompt exceeds local CLI argument limit"
            );
            self.remote_sent = true;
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
        let mut last = None;
        let mut preview = String::new();
        let mut can_wait = true;
        let mut delay = Duration::from_millis(150);
        loop {
            let path = format!("/api/session/{}/message?order=desc&limit=100", self.session);
            match self.api(&path, None).await {
                Ok(data) => {
                    failures = 0;
                    let marker = (
                        data[0]["id"].as_str().map(str::to_owned),
                        data.as_array().map(Vec::len),
                    );
                    if last.as_ref() != Some(&marker) {
                        self.heartbeat(tx).await?;
                        last = Some(marker);
                        delay = Duration::from_millis(150);
                    }
                    if let Some(result) = completed(&data, &self.prompt_id, |text| {
                        if text != preview {
                            self.feed.push("assistant", text);
                            preview = text.to_owned();
                        }
                    })? {
                        return Ok(result);
                    }
                }
                Err(e) if failures >= 2 => return Err(e),
                Err(_) => failures += 1,
            }
            // A successful wait is a wakeup, never proof of completion. Always
            // recheck the original prompt, including after a daemon restart.
            if can_wait && failures == 0 {
                let path = format!("/api/experimental/session/{}/wait", self.session);
                let mut wait = Command::new("opencode");
                wait.current_dir(&self.tree)
                    .kill_on_drop(true)
                    .args(["api", "POST", &path, "--data", "{}"]);
                match timeout(Duration::from_secs(5), wait.output()).await {
                    // Periodically refresh the activity marker on long turns.
                    Err(_) => continue,
                    Ok(Ok(out)) if out.status.success() => {
                        // An idle session can precede visibility of its final message.
                        can_wait = false;
                        continue;
                    }
                    _ => can_wait = false,
                }
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(2));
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

fn completed(
    data: &Value,
    prompt_id: &str,
    preview: impl FnOnce(&str),
) -> Result<Option<Progress>> {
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
        if let Some(parts) = turn
            .iter()
            .find(|m| m["type"] == "assistant")
            .and_then(|m| m["content"].as_array())
        {
            let text = parts
                .iter()
                .filter(|part| part["type"] == "text")
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            preview(&text);
        }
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
    Ok(Some(Progress::reply(&text)?))
}
