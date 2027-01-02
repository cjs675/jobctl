//! # jobctl
//!
//! Run coding agents in parallel Git worktrees and review their work from one terminal.
//!
//! `jobctl` is a local, model-agnostic development orchestration control plane. It coordinates
//! coding agents (Claude Code, OpenCode, Codex, Pi, or custom scripts), assigns them dedicated
//! Git worktrees, tracks progress, streams unified telemetry, and provides interactive diff
//! review and merge workflows before changes land on your main branch.
//!
//! ## Key Capabilities
//!
//! - **Parallel Worktree Isolation**: Every worker runs in an independent, temporary Git worktree so branches stay clean.
//! - **Unified Terminal Dashboard**: Fullscreen TUI built on Ratatui with split-pane inspector, real-time activity feeds, and multiple themes (Crimson, Ember, Slate, Nord).
//! - **Model-Agnostic Supervision**: Manages diverse agent CLIs with structured heartbeats, timeouts, turn-based input/output, and automatic cleanup.
//! - **Integrated Code Review**: Interactive diff viewer with per-file cherry-picking, conflict detection, verification gates, and squash/merge controls.
//! - **Local Daemon & SQLite Store**: Crash-resilient Unix domain socket daemon with transactional state recording.
//!
//! ## Installation
//!
//! ```bash
//! cargo install --locked jobctl
//! ```
//!
//! ## Quick Start
//!
//! Launch the interactive dashboard:
//!
//! ```bash
//! jobctl
//! ```
//!
//! Or run commands directly via the CLI:
//!
//! ```bash
//! # Create a task with an isolated git branch and worktree
//! jobctl task create "refactor database migration runner"
//!
//! # Dispatch a worker (e.g. opencode, codex) to the task
//! jobctl dispatch <task_id> --worker opencode
//!
//! # Follow live progress
//! jobctl follow <task_id>
//!
//! # Review git diff and merge
//! jobctl review <task_id>
//! ```
//!
//! For complete documentation, visit [docs.jobctl.systems](https://docs.jobctl.systems).

mod attach;
mod config;
mod daemon;
mod dependencies;
mod lifecycle;
mod mcp;
mod output;
mod perf;
mod profile;
mod review;
mod store;
mod theme;
mod ui;
mod update;
mod worker;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use std::io::IsTerminal;
use std::{fs, io, path::PathBuf, process::ExitCode};

const MAX_BODY: usize = 256 * 1024;

#[derive(Parser)]
#[command(version, about = "Local, model-agnostic development orchestration")]
struct Cli {
    /// Private state directory (default ~/.jobctl)
    #[arg(long, env = "JOBCTL_HOME", global = true)]
    home: Option<PathBuf>,
    /// Participant label, e.g. codex or opencode-a
    #[arg(long = "as", global = true, default_value = "codex")]
    actor: String,
    /// Emit JSON even on an interactive terminal
    #[arg(long, global = true)]
    json: bool,
    /// Require an existing daemon instead of starting one automatically
    #[arg(long, global = true)]
    no_start: bool,
    /// Deduplicate an assignment or dispatch for this participant
    #[arg(long, global = true)]
    request_id: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Serialize, Deserialize)]
struct Request {
    actor: String,
    command: Command,
}

fn read_markdown(option: &str, path: &mut String) -> Result<()> {
    let text = fs::read_to_string(&*path).map_err(|e| {
        let reason = match e.kind() {
            io::ErrorKind::NotFound => "file not found",
            io::ErrorKind::IsADirectory => "expected a file",
            io::ErrorKind::InvalidData => "expected UTF-8 text",
            io::ErrorKind::PermissionDenied => "permission denied",
            _ => return anyhow::anyhow!("{option} '{path}': {e}"),
        };
        anyhow::anyhow!("{option} '{path}': {reason}")
    })?;
    ensure!(text.len() <= MAX_BODY, "{option} '{path}' exceeds 256 KiB");
    *path = text;
    Ok(())
}

#[derive(clap::Args, Serialize, Deserialize)]
struct Assignment {
    project: String,
    worker: String,
    title: String,
    #[arg(long, value_name = "FILE")]
    spec: Option<String>,
}

#[derive(clap::Args, Serialize, Deserialize)]
struct DispatchOptions {
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// Worker CLI to launch
    #[arg(
        long,
        visible_alias = "harness",
        value_enum,
        default_value = "opencode"
    )]
    #[serde(default)]
    backend: worker::Backend,
    /// Worker model (provider/model for OpenCode, Pi and OMP, agent mode for Amp)
    #[arg(long)]
    model: Option<String>,
    #[arg(skip)]
    base: String,
}

impl DispatchOptions {
    async fn resolve(&mut self) -> Result<()> {
        let Self { repo, base, .. } = self;
        let metadata = repo.metadata().map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => anyhow::anyhow!(
                "--repo '{}' does not exist. Check the path.",
                repo.display()
            ),
            _ => anyhow::anyhow!("cannot access --repo '{}': {e}", repo.display()),
        })?;
        ensure!(
            metadata.is_dir(),
            "--repo '{}' must be a directory.",
            repo.display()
        );
        *repo = PathBuf::from(worker::git(repo, &["rev-parse", "--show-toplevel"]).await?)
            .canonicalize()?;
        *base = worker::git(repo, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;

        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Decision {
    Answer,
    Revise,
    Approve,
}

#[derive(Clone, Copy, clap::ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DaemonAction {
    Start,
    Status,
    Stop,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Scope {
    project: Option<String>,
    worker: Option<String>,
}

#[derive(clap::Args, Clone)]
struct Limits {
    /// Grant every Copilot turn all tools and paths, including outside its worktree
    #[arg(long)]
    copilot_allow_all_tools_and_paths: bool,
    /// Maximum seconds per turn, including worktree preparation
    #[arg(long,env="JOBCTL_TIMEOUT",default_value_t=3600,value_parser=clap::value_parser!(u64).range(1..=604800))]
    timeout: u64,
    /// Mark turns idle after this many seconds without activity
    #[arg(long,env="JOBCTL_STALL_AFTER",default_value_t=300,value_parser=clap::value_parser!(u32).range(1..))]
    stall_after: u32,
    /// Per-backend limits, e.g. codex=2,opencode=1
    #[arg(long,env="JOBCTL_BACKEND_LIMITS",value_delimiter=',',value_parser=lifecycle::parse_limit)]
    backend_limit: Vec<(worker::Backend, u32)>,
    /// Maximum simultaneous automatic worker turns across all projects
    #[arg(
        long, allow_negative_numbers = true, env = "JOBCTL_MAX_WORKERS",
        default_value_t = 4, value_parser = clap::value_parser!(u32).range(1..=128)
    )]
    max_workers: u32,
    /// Maximum waiting turns. Set to zero to reject when all slots are busy
    #[arg(
        long, allow_negative_numbers = true, env = "JOBCTL_MAX_QUEUE",
        default_value_t = 32, value_parser = clap::value_parser!(u32).range(0..=10000)
    )]
    max_queue: u32,
}

#[derive(Subcommand, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Command {
    /// Serve jobctl tools over MCP stdio (read-only by default)
    #[serde(skip)]
    Mcp {
        /// Also allow manual assign, start, ask, submit and ack
        #[arg(long)]
        allow_handoffs: bool,
    },
    /// Create a jobctl.toml template in the Git root
    #[serde(skip)]
    Init {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Assign and dispatch a worker role from a trusted jobctl.toml
    #[serde(skip)]
    Run {
        /// Run trusted project checks on submissions and allow configured paid repairs
        #[arg(long)]
        auto_verify: bool,
        /// Wait for approved tasks to be integrated into the current branch
        #[arg(long, value_delimiter = ',', value_name = "TASKS")]
        after: Vec<i64>,
        role: String,
        title: String,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long, value_name = "FILE")]
        spec: Option<String>,
    },
    /// Show daemon resource use, worker pressure and recent request latencies
    Perf {
        /// Repeat once a second until interrupted
        #[arg(long)]
        watch: bool,
    },
    /// Diagnose the current repository, daemon and worker executables without starting them
    #[serde(skip)]
    Doctor {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Check for a stable release or upgrade a Homebrew installation
    #[serde(skip)]
    Update(update::Options),
    /// Manage saved worker and model choices
    Profile {
        #[command(subcommand)]
        action: profile::Profile,
    },
    #[command(skip)]
    Catalog,
    #[command(skip)]
    Control {
        task: i64,
        prompt: String,
        retry: bool,
    },
    #[command(flatten)]
    #[serde(skip)]
    Worktree(review::Action),
    #[command(skip)]
    Retained { after: i64 },
    #[command(skip)]
    GcPage {
        after: i64,
        repo: Option<PathBuf>,
        #[serde(default)]
        open_only: bool,
    },
    /// Follow recent assistant text and activity for a worker attempt
    Attach {
        task: i64,
        /// Print the available buffer and exit
        #[arg(long)]
        snapshot: bool,
    },
    /// Show the task, current run and per-turn telemetry
    Inspect { task: i64 },
    /// Stream lifecycle metadata without prompts or model output
    Logs {
        task: i64,
        #[arg(long)]
        follow: bool,
        #[arg(skip)]
        after: i64,
    },
    /// Replay task and worker metadata, optionally streaming JSON Lines
    #[command(visible_alias = "telemetry")]
    Events {
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(i64).range(0..))]
        after: i64,
        #[arg(long)]
        follow: bool,
    },
    /// Summarize worker turns by backend, project or model
    #[serde(rename = "stats_v2", alias = "stats")]
    Stats {
        /// Include attempts queued in the last seven days
        #[arg(long)]
        #[serde(default)]
        week: bool,
        #[arg(long)]
        project: Option<String>,
        #[arg(long, value_enum, default_value = "backend")]
        by: lifecycle::Group,
    },
    /// Cancel an automatic turn and keep the worktree
    Cancel { task: i64 },
    /// Explicitly replay a failed or cancelled turn (may incur charges)
    Retry {
        task: i64,
        #[arg(long)]
        confirm: bool,
    },
    #[command(skip)]
    Once { key: String, command: Box<Command> },
    /// Open the live task board (default in a terminal)
    #[serde(skip)]
    Ui,
    /// Monitor all projects fullscreen, or print a single activity snapshot with --json
    Live,
    /// List themes or save a preference, e.g. jobctl theme tokyo-night
    #[serde(skip)]
    Theme { name: Option<String> },
    /// Start in the background, check status, or stop an idle daemon
    Daemon {
        #[arg(value_enum, default_value = "status")]
        action: DaemonAction,
    },
    /// Run the foreground daemon
    #[serde(skip)]
    Serve(Limits),
    /// Create a task and send it to the named worker
    Assign(Assignment),
    /// List your waiting tasks and their prerequisites, optionally by project
    Waiting { project: Option<String> },
    /// Start a waiting task from HEAD after checking its dependencies
    #[serde(skip)]
    Advance { task: i64 },
    #[command(skip)]
    Defer {
        assignment: Assignment,
        options: DispatchOptions,
        verify: Option<config::Verify>,
        after: Vec<i64>,
        target: String,
    },
    #[command(skip)]
    ReleaseTask { task: i64, base: String },
    // Separate wire tag so an older daemon cannot silently skip verification.
    #[command(skip)]
    VerifiedLaunch {
        assignment: Assignment,
        options: DispatchOptions,
        verify: config::Verify,
    },
    // Atomic assignment and launch. Older daemons reject this instead of partially assigning.
    #[command(skip)]
    Launch {
        assignment: Assignment,
        options: DispatchOptions,
    },
    /// Run an assigned task in a new session and Git worktree
    // Old daemons ignore unknown fields. A new wire tag prevents accidental OpenCode dispatch.
    #[serde(rename = "dispatch_v2", alias = "dispatch")]
    Dispatch {
        task: i64,
        #[serde(skip)]
        #[arg(long,conflicts_with_all=["backend","model","pick"])]
        profile: Option<String>,
        #[serde(skip)]
        #[arg(long,conflicts_with_all=["backend","model","request_id"])]
        pick: bool,
        #[command(flatten)]
        #[serde(flatten)]
        options: DispatchOptions,
    },
    // A subscription carries change signals only. The dashboard reads its own scoped snapshot.
    #[command(skip)]
    Subscribe,
    // The dashboard needs project and worker filters before each tab's row limit.
    #[command(skip)]
    Workspace {
        scope: Scope,
        tab: usize,
        #[serde(default)]
        since: Option<i64>,
    },
    /// Inspect tracked worker sessions and worktrees
    Runs { task: Option<i64> },
    /// Begin an assigned task
    Start { task: i64 },
    /// Pause for a decision from the lead
    Ask { task: i64, question: String },
    // Dashboard decisions are tied to the event displayed when the draft opened.
    #[command(skip)]
    Respond {
        event: i64,
        action: Decision,
        message: String,
    },
    /// Reply to a blocked worker and resume the task
    Answer { task: i64, answer: String },
    /// Submit work for review, optionally attaching a Markdown report
    Submit {
        task: i64,
        summary: String,
        #[arg(long, value_name = "FILE")]
        report: Option<String>,
    },
    /// Return a submission to its worker
    Revise { task: i64, feedback: String },
    /// Record a review decision without changing Git
    Approve { task: i64, decision: String },
    /// List the latest tasks, optionally for one project
    Board { project: Option<String> },
    /// List task events and their identifiers
    History {
        task: i64,
        #[arg(skip)]
        #[serde(default)]
        after: i64,
    },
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
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!(
                "error: {}",
                output::clean(format!("{err:#}").lines().next().unwrap_or("unknown error"))
            );
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<()> {
    let Cli {
        home,
        actor,
        command,
        json,
        no_start,
        request_id,
    } = Cli::parse();
    let home = home
        .or_else(|| std::env::home_dir().map(|p| p.join(".jobctl")))
        .context("set JOBCTL_HOME")?;
    let interactive = io::stdout().is_terminal() && io::stdin().is_terminal();
    let mut command = command.unwrap_or(if interactive && !json {
        Command::Ui
    } else {
        Command::Board { project: None }
    });
    if let Command::Update(options) = command {
        return update::run(&home, &actor, options, json || !io::stdout().is_terminal()).await;
    }
    if let Command::Theme { name } = &command {
        return theme::command(&home, name.as_deref(), json || !io::stdout().is_terminal());
    }
    if matches!(command, Command::Live) && interactive && !json {
        return ui::run(&home, actor, true, !no_start).await;
    }
    if matches!(command, Command::Ui) {
        ensure!(
            interactive && !json,
            "ui requires an interactive terminal. Use `jobctl board --json` instead."
        );
        return ui::run(&home, actor, false, !no_start).await;
    }
    if let Command::Serve(limits) = command {
        return daemon::serve(&home, limits).await;
    }
    ensure!(!actor.trim().is_empty(), "missing participant label");
    if let Command::Run {
        repo,
        role,
        auto_verify,
        after,
        title,
        spec,
    } = command
    {
        command = config::launch(repo, role, title, spec, auto_verify, after).await?;
    }
    match &mut command {
        Command::Assign(Assignment {
            spec: Some(path), ..
        }) => read_markdown("--spec", path)?,
        Command::Submit {
            report: Some(path), ..
        } => read_markdown("--report", path)?,
        Command::Dispatch {
            options,
            profile,
            pick,
            task,
        } => {
            if *pick {
                ensure!(
                    interactive && !json,
                    "--pick requires an interactive terminal"
                );
                return ui::pick(&home, actor, !no_start, *task, &options.repo).await;
            }
            if let Some(name) = profile {
                profile::resolve(&home, &actor, !no_start, name, options).await?;
            }
            options.resolve().await?;
        }
        _ => {}
    }
    if let Some(key) = request_id {
        ensure!(
            matches!(
                command,
                Command::Assign(_)
                    | Command::Dispatch { .. }
                    | Command::Launch { .. }
                    | Command::VerifiedLaunch { .. }
                    | Command::Defer { .. }
            ),
            "--request-id requires assign, run or dispatch"
        );
        command = Command::Once {
            key,
            command: Box::new(command),
        };
    }
    if let Command::Attach { task, snapshot } = command {
        return daemon::attach(
            &home,
            actor,
            !no_start,
            task,
            snapshot,
            json || !io::stdout().is_terminal(),
        )
        .await;
    }
    if let Command::Advance { task } = command {
        let data = dependencies::advance(&home, &actor, !no_start, task).await?;
        if json || !io::stdout().is_terminal() {
            println!("{}", serde_json::to_string_pretty(&data)?);
        } else {
            output::print("jobctl", &data, theme::Theme::load(&home));
        }
        return Ok(());
    }
    if let Command::Mcp { allow_handoffs } = command {
        return mcp::serve(home, actor, !no_start, allow_handoffs).await;
    }
    if let Command::Init { repo } = command {
        return config::init(&repo).await;
    }
    if let Command::Perf { watch } = command {
        return perf::run(
            &home,
            &actor,
            !no_start,
            watch,
            json || !io::stdout().is_terminal(),
        )
        .await;
    }
    if let Command::Doctor { repo } = command {
        return profile::doctor(&home, &actor, &repo, json || !io::stdout().is_terminal()).await;
    }
    if let Command::Worktree(action) = command {
        return action
            .run(
                &home,
                &actor,
                !no_start,
                json || !io::stdout().is_terminal(),
            )
            .await;
    }
    if matches!(
        command,
        Command::Logs { follow: true, .. } | Command::Events { follow: true, .. }
    ) {
        return lifecycle::follow(
            &home,
            actor,
            command,
            !no_start,
            json || !io::stdout().is_terminal(),
        )
        .await;
    }
    let label = output::label(&command);
    let reply = daemon::call(&home, Request { actor, command }, !no_start).await?;
    if json || !io::stdout().is_terminal() {
        println!("{}", serde_json::to_string_pretty(&reply)?);
    } else {
        output::print(label, &reply, theme::Theme::load(&home));
    }
    Ok(())
}
