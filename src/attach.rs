//! Per-attempt display buffers. A slow reader can miss lines but never stalls a worker.
use crate::{output, store::Store};
use anyhow::{Context, Result, ensure};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use tokio::sync::watch;

const HISTORY: usize = 32;
const BYTES: usize = 2048;
pub type Reader = watch::Receiver<VecDeque<Value>>;
pub struct Feed {
    task: i64,
    attempt: i64,
    sender: watch::Sender<VecDeque<Value>>,
}

impl Feed {
    pub fn new(task: i64, attempt: i64) -> Self {
        Self {
            task,
            attempt,
            sender: watch::channel(VecDeque::new()).0,
        }
    }

    pub fn push(&self, kind: &str, text: &str) {
        let end = text.floor_char_boundary(BYTES.min(text.len()));
        let truncated = end < text.len();
        let text = output::clean(&text[..end]);
        if text.trim().is_empty() {
            return;
        }
        self.sender.send_modify(|lines| {
            let seq = lines.back().and_then(|v| v["seq"].as_u64()).unwrap_or(0) + 1;
            if lines.len() == HISTORY {
                lines.pop_front();
            }
            lines.push_back(json!({"task_id":self.task,"attempt":self.attempt,"seq":seq,
                "kind":kind,"text":text,"truncated":truncated}));
        });
    }
}

#[derive(Default)]
pub struct Feeds(BTreeMap<i64, Reader>);
impl Feeds {
    pub fn register(&mut self, feed: &Feed) {
        // Keep every live attempt, plus recent completions for late attachments.
        if self.0.len() >= 128
            && let Some(old) = self
                .0
                .iter()
                .find(|(_, r)| r.has_changed().is_err())
                .map(|(id, _)| *id)
        {
            self.0.remove(&old);
        }
        self.0.insert(feed.attempt, feed.sender.subscribe());
    }
    pub fn open(&self, store: &Store, actor: &str, task: i64) -> Result<Reader> {
        let (lead,worker,attempt,phase):(String,String,i64,String)=store.db.query_row(
            "SELECT lead,worker,a.id,r.phase FROM tasks t JOIN runs r ON r.task_id=t.id JOIN attempts a USING(prompt_id) WHERE t.id=?",
            [task],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?.context("task has no dispatched worker")?;
        ensure!(
            actor == lead || actor == worker,
            "only the task lead or worker can attach"
        );
        ensure!(
            phase != "queued",
            "turn queued. Attach once preparation starts"
        );
        self.0
            .get(&attempt)
            .cloned()
            .context("live output unavailable. Check jobctl history or logs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_and_utf8_safe() {
        let feed = Feed::new(1, 2);
        for _ in 0..40 {
            feed.push("assistant", "short");
        }
        feed.push("assistant", &format!("\x1b{}", "界".repeat(BYTES)));
        let lines = feed.sender.borrow();
        assert_eq!(lines.len(), HISTORY);
        assert_eq!(lines[0]["seq"], 10);
        let last = lines.back().unwrap();
        assert_eq!(last["truncated"], true);
        assert!(!last["text"].as_str().unwrap().contains('\x1b'));
    }
}
