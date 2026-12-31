mod daemon;
mod opencode;
mod store;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

const MAX_BODY: usize = 256 * 1024;

#[derive(Parser)]
#[command(
    version,
    about = "Local development task inbox and searchable handoffs"
)]
struct Cli {
    /// Private state directory (default ~/.relay)
    #[arg(long, env = "RELAY_HOME", global = true)]
    home: Option<PathBuf>,
    /// Participant label, e.g. codex or opencode-a
    #[arg(long = "as", global = true, default_value = "codex")]
    actor: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Serialize, Deserialize)]
struct Request {
    actor: String,
    command: Command,
}

fn read_markdown(path: &str) -> Result<String, String> {
    let body = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    if body.len() > MAX_BODY {
        return Err("document exceeds 256 KiB".into());
    }
    Ok(body)
}

#[derive(Subcommand, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Command {
    /// Run the foreground daemon
    Serve,
    /// Create a task and send it to the named worker
    Assign {
        project: String,
        worker: String,
        title: String,
        #[arg(long,value_parser=read_markdown,value_name="FILE")]
        spec: Option<String>,
    },
    /// Run an assigned task in a new OpenCode session and Git worktree
    Dispatch {
        task: i64,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Override the OpenCode default with provider/model
        #[arg(long)]
        model: Option<String>,
        #[arg(skip)]
        base: String,
    },
    /// Inspect tracked OpenCode sessions and worktrees
    Runs { task: Option<i64> },
    /// Begin an assigned task
    Start { task: i64 },
    /// Pause for a decision from the lead
    Ask { task: i64, question: String },
    /// Reply to a blocked worker and resume the task
    Answer { task: i64, answer: String },
    /// Submit work for review, optionally attaching a Markdown report
    Submit {
        task: i64,
        summary: String,
        #[arg(long,value_parser=read_markdown,value_name="FILE")]
        report: Option<String>,
    },
    /// Return a submission to its worker
    Revise { task: i64, feedback: String },
    /// Record a review decision without changing Git
    Approve { task: i64, decision: String },
    /// List the latest tasks, optionally for one project
    Board { project: Option<String> },
    /// List task events and their identifiers
    History { task: i64 },
    /// Show an event's full text, including any attached document
    Read { event: i64 },
    /// List unread messages, optionally waiting up to N seconds for the first
    Inbox {
        #[arg(long,default_value_t=0,value_parser=clap::value_parser!(u64).range(0..=86400))]
        wait: u64,
    },
    /// Mark a received event as read
    Ack { event: i64 },
    /// Find ranked snippets in a project's event history
    Recall { project: String, query: String },
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let Cli {
        home,
        actor,
        mut command,
    } = Cli::parse();
    let home = home
        .or_else(|| std::env::home_dir().map(|p| p.join(".relay")))
        .context("set RELAY_HOME")?;
    if matches!(command, Command::Serve) {
        return daemon::serve(&home).await;
    }
    ensure!(!actor.trim().is_empty(), "missing participant label");
    if let Command::Dispatch { repo, base, .. } = &mut command {
        *repo = PathBuf::from(opencode::git(repo, &["rev-parse", "--show-toplevel"]).await?)
            .canonicalize()?;
        *base = opencode::git(repo, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
    }
    let reply = daemon::call(&home, Request { actor, command }).await?;
    println!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}
