//! Bounded, process-local measurements. No request payloads or persistent writes.
use crate::{Command, Request, daemon, store::Store};
use anyhow::Result;
use serde_json::{Value, json};
use std::{collections::VecDeque, path::Path, time::Duration};

#[derive(Default)]
struct Window(VecDeque<u64>);

impl Window {
    fn push(&mut self, elapsed: Duration) {
        if self.0.len() == 128 {
            self.0.pop_front();
        }
        self.0.push_back(elapsed.as_micros() as u64);
    }

    fn summary(&self) -> Value {
        let mut values: Vec<_> = self.0.iter().copied().collect();
        values.sort_unstable();
        let n = values.len();
        let percentile = |p: usize| values.get((n * p).div_ceil(100).saturating_sub(1));
        json!({"count":n,"p50_us":percentile(50),"p95_us":percentile(95)})
    }
}

#[derive(Default)]
pub struct Metrics {
    store: Window,
    workspace: Window,
    dispatch: Window,
}

impl Metrics {
    pub fn record(&mut self, command: &Command, elapsed: Duration) {
        let mut command = command;
        if let Command::Once { command: inner, .. } = command {
            command = inner;
        }
        self.store.push(elapsed);
        match command {
            Command::Workspace { .. } => self.workspace.push(elapsed),
            Command::ReleaseTask { .. }
            | Command::Dispatch { .. }
            | Command::Launch { .. }
            | Command::VerifiedLaunch { .. } => self.dispatch.push(elapsed),
            _ => {}
        }
    }
}

impl Store {
    pub fn perf(&self) -> Result<Value> {
        let oldest: Option<i64> = self.db.query_row(
            "SELECT CAST(max(0,unixepoch('subsec')*1000-min(a.queued_ms)) AS INTEGER)
             FROM runs r JOIN attempts a USING(prompt_id)
             WHERE r.phase IN ('queued','preparing','watching') AND r.phase='queued'",
            [],
            |r| r.get(0),
        )?;
        let bytes: i64 = self.db.query_row(
            "SELECT page_count*page_size FROM pragma_page_count,pragma_page_size",
            [],
            |r| r.get(0),
        )?;
        Ok(
            json!({"pid":std::process::id(),"capacity":self.capacity()?,"oldest_queue_ms":oldest,
          "database_bytes":bytes,"store":self.metrics.store.summary(),"workspace":self.metrics.workspace.summary(),
          "dispatch":self.metrics.dispatch.summary()}),
        )
    }
}

async fn process(pid: u64) -> Option<(f64, u64)> {
    let mut cmd = tokio::process::Command::new("ps");
    cmd.env("LC_ALL", "C")
        .args(["-p", &pid.to_string(), "-o", "%cpu=", "-o", "rss="])
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(1), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut fields = std::str::from_utf8(&out.stdout).ok()?.split_whitespace();
    Some((
        fields.next()?.parse().ok()?,
        fields.next()?.parse::<u64>().ok()?.checked_mul(1024)?,
    ))
}

pub async fn run(home: &Path, actor: &str, auto: bool, watch: bool, machine: bool) -> Result<()> {
    let mut start = auto;
    loop {
        let mut data = daemon::call(
            home,
            Request {
                actor: actor.into(),
                command: Command::Perf { watch: false },
            },
            start,
        )
        .await?;
        // Closing the daemon must also stop a watcher.
        start = false;
        let usage = process(data["pid"].as_u64().unwrap_or_default()).await;
        data["cpu_percent"] = json!(usage.map(|v| v.0));
        data["rss_bytes"] = json!(usage.map(|v| v.1));
        if machine {
            println!("{data}");
        } else {
            if watch {
                print!("\x1b[2J\x1b[H");
            }
            let c = &data["capacity"];
            let metric = |v: &Value, unit: &str| {
                if v.is_null() {
                    "—".into()
                } else {
                    format!("{v}{unit}")
                }
            };
            println!(
                "jobctl  PID {}    CPU {}    RSS {}    SQLite {} bytes",
                data["pid"],
                metric(&data["cpu_percent"], "%"),
                metric(&data["rss_bytes"], " bytes"),
                data["database_bytes"]
            );
            println!(
                "Workers {}/{}    Queue {}/{}    Oldest {}\n",
                c["active"],
                c["max_workers"],
                c["queued"],
                c["max_queue"],
                metric(&data["oldest_queue_ms"], " ms")
            );
            println!(
                "{:<13} {:>7} {:>12} {:>12}",
                "Request", "Samples", "p50", "p95"
            );
            for key in ["store", "workspace", "dispatch"] {
                let row = &data[key];
                println!(
                    "{key:<13} {:>7} {:>12} {:>12}",
                    row["count"].to_string(),
                    metric(&row["p50_us"], " µs"),
                    metric(&row["p95_us"], " µs")
                );
            }
        }
        if !watch {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
