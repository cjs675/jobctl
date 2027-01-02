//! Git actions run in the requesting client. The daemon never executes review commands.
mod batch;
mod conflicts;
mod gc;

use crate::{Command, Request, daemon, output, worker::git};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::AsyncReadExt;

#[derive(clap::Subcommand)]
pub enum Action {
    /// Detect potential clashes across open worker checkouts
    Conflicts(conflicts::Options),
    /// Preview changes since the dispatched base, including untracked file names
    Diff { task: i64 },
    /// Run an explicit check in the worktree. Use only with trusted code
    Verify {
        task: i64,
        /// Run the trusted target repository's verify.commands
        #[arg(long, conflicts_with = "command")]
        configured: bool,
        #[arg(last = true, required_unless_present="configured",num_args=1..)]
        command: Vec<String>,
    },
    /// Fast-forward the checked-out target branch to an approved, reviewed commit
    Integrate {
        task: i64,
        /// Accept a reviewed commit that differs from the automatically checked commit
        #[arg(long)]
        allow_stale_check: bool,
        #[arg(long)]
        commit: String,
        #[arg(long)]
        into: String,
    },
    /// Preview approved branches together, then fast-forward with --confirm ID
    IntegrateMany(batch::Batch),
    /// Estimate retained worktree space. Preview by default, remove only with TASK --confirm
    Gc(gc::Gc),
    /// Preview retained worktrees or remove one clean, integrated worktree
    Cleanup {
        task: Option<i64>,
        #[arg(long, conflicts_with = "confirm")]
        dry_run: bool,
        #[arg(long, requires = "task")]
        confirm: bool,
        /// Minimum days since approval
        #[arg(long, default_value_t = 0)]
        older_than: u32,
    },
}

fn field<'a>(row: &'a Value, key: &str) -> Result<&'a str> {
    row[key].as_str().context("task has no dispatched worktree")
}

#[derive(PartialEq, Eq)]
pub struct Tree {
    repo: PathBuf,
    tree: PathBuf,
    base: String,
    pub commit: String,
    checked: Option<String>,
    pub target: String,
    pub head: String,
    pub waiting: Vec<i64>,
}

async fn root(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.canonicalize()? == path
            && Path::new(&git(path, &["rev-parse", "--show-toplevel"]).await?) == path,
        "worktree location changed"
    );
    Ok(PathBuf::from(
        git(
            path,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?,
    )
    .canonicalize()?)
}

async fn patch(path: &Path, base: &str) -> Result<(String, bool)> {
    bounded_diff(path, &[base, "--"]).await
}

async fn bounded_diff(path: &Path, args: &[&str]) -> Result<(String, bool)> {
    // Stop reading large patches at the preview limit, including on the dashboard.
    let mut child = tokio::process::Command::new("git")
        .current_dir(path)
        .args([
            "--no-optional-locks",
            "--literal-pathspecs",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
        ])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut bytes = Vec::new();
    let truncated = tokio::time::timeout(Duration::from_secs(15), async {
        child
            .stdout
            .take()
            .context("missing Git output")?
            .take(crate::MAX_BODY as u64 + 1)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() > crate::MAX_BODY {
            bytes.truncate(crate::MAX_BODY);
            child.kill().await?;
            return Ok::<_, anyhow::Error>(true);
        }
        ensure!(child.wait().await?.success(), "cannot read Git diff");
        Ok(false)
    })
    .await
    .context("diff timed out")??;
    Ok((String::from_utf8_lossy(&bytes).into_owned(), truncated))
}

impl Tree {
    pub async fn load(row: &Value) -> Result<Self> {
        let repo = PathBuf::from(field(row, "repo")?);
        let tree = PathBuf::from(field(row, "worktree")?);
        let branch = field(row, "branch")?;
        ensure!(
            tree != repo
                && tree.parent() == repo.parent()
                && tree.file_name().and_then(|s| s.to_str()) == branch.strip_prefix("exp/")
                && tree.join(".git").is_file(),
            "missing or changed linked worktree"
        );
        ensure!(
            root(&repo).await? == root(&tree).await?
                && git(&tree, &["branch", "--show-current"]).await? == branch,
            "worktree branch or repository changed"
        );
        let commit = git(&tree, &["rev-parse", "HEAD"]).await?;
        let target = git(&repo, &["branch", "--show-current"]).await?;
        let head = git(&repo, &["rev-parse", "HEAD"]).await?;
        let base = field(row, "base")?.to_owned();
        Ok(Self {
            repo,
            tree,
            base,
            commit,
            checked: row["check_commit"].as_str().map(str::to_owned),
            target,
            head,
            waiting: row["waiting_tasks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
                .collect(),
        })
    }

    fn check_stale(&self) -> bool {
        self.checked.as_ref().is_some_and(|sha| sha != &self.commit)
    }

    fn require_current_check(&self, allow_stale: bool) -> Result<()> {
        ensure!(
            allow_stale || !self.check_stale(),
            "stale verification: checked {}, current {}. Review and verify again before using --allow-stale-check.",
            self.checked.as_deref().unwrap_or_default(),
            self.commit
        );
        Ok(())
    }

    pub async fn diff(&self) -> Result<Value> {
        let (patch, truncated) = patch(&self.tree, &self.base).await?;
        let status = git(
            &self.tree,
            &["status", "--porcelain", "--untracked-files=normal"],
        )
        .await?;
        ensure!(
            git(&self.tree, &["rev-parse", "HEAD"]).await? == self.commit,
            "commit changed during review"
        );
        Ok(
            json!({"commit":self.commit,"check_commit":self.checked,"check_stale":self.check_stale(),
            "target":self.target,"target_head":self.head,"base":self.base,
            "waiting_tasks":self.waiting,"status":status,"patch":patch,"truncated":truncated,"repo":self.repo,"worktree":self.tree}),
        )
    }

    pub async fn integrate(
        &self,
        row: &Value,
        actor: &str,
        commit: &str,
        into: &str,
        allow_stale: bool,
    ) -> Result<Value> {
        approved(row, actor)?;
        self.require_current_check(allow_stale)?;
        ensure!(
            commit == self.commit,
            "worktree commit changed. Review the full commit ID with jobctl diff"
        );
        ensure!(
            !into.is_empty() && self.target == into,
            "target branch changed or detached"
        );
        for path in [&self.tree, &self.repo] {
            ensure!(
                git(path, &["status", "--porcelain"]).await?.is_empty(),
                "both worktrees must be clean"
            );
        }
        git(
            &self.tree,
            &["merge-base", "--is-ancestor", &self.base, commit],
        )
        .await
        .context("worker history changed")?;
        git(
            &self.repo,
            &["merge-base", "--is-ancestor", &self.head, commit],
        )
        .await
        .context("cannot fast-forward. Integrate manually")?;
        ensure!(
            git(&self.repo, &["branch", "--show-current"]).await? == into
                && git(&self.repo, &["rev-parse", "HEAD"]).await? == self.head,
            "target moved during review"
        );
        git(
            &self.repo,
            &["merge", "--ff-only", "--no-overwrite-ignore", commit],
        )
        .await?;
        Ok(json!({"task_id":row["task_id"],"branch":into,"integrated":commit}))
    }

    async fn removable(&self) -> Result<()> {
        let git_dir = git(&self.tree, &["rev-parse", "--absolute-git-dir"]).await?;
        ensure!(
            !Path::new(&git_dir).join("locked").try_exists()?,
            "worktree is locked"
        );
        ensure!(
            git(
                &self.tree,
                &[
                    "status",
                    "--porcelain",
                    "--ignored",
                    "--untracked-files=all"
                ]
            )
            .await?
            .is_empty(),
            "worktree must be clean, including untracked and ignored files"
        );
        git(
            &self.repo,
            &["merge-base", "--is-ancestor", &self.commit, &self.head],
        )
        .await
        .context("worker commit is not integrated into repository HEAD")?;
        Ok(())
    }
}

fn run_checks(path: &Path, commands: &[Vec<String>]) -> Result<()> {
    for command in commands {
        let program = command.first().context("missing check command")?;
        let status = std::process::Command::new(program)
            .args(&command[1..])
            .current_dir(path)
            .stdout(std::io::stderr())
            .status()?;
        ensure!(status.success(), "check failed ({status})");
    }
    Ok(())
}

fn approved(row: &Value, actor: &str) -> Result<()> {
    ensure!(
        row["lead"] == actor,
        "only the lead can integrate or clean up"
    );
    ensure!(row["state"] == "approved", "task must be approved first");
    Ok(())
}

async fn cleanup(row: &Value, actor: &str, days: u32, remove: bool) -> Result<()> {
    approved(row, actor)?;
    ensure!(
        row["approval_age"].as_i64().unwrap_or(-1) >= i64::from(days) * 86400,
        "inside retention period"
    );
    let tree = Tree::load(row).await?;
    tree.removable().await?;
    if remove {
        git(
            &tree.repo,
            &["worktree", "remove", "--", field(row, "worktree")?],
        )
        .await?;
    }
    Ok(())
}

impl Action {
    pub async fn run(self, home: &Path, actor: &str, auto: bool, machine: bool) -> Result<()> {
        let call = |command| {
            daemon::call(
                home,
                Request {
                    actor: actor.to_owned(),
                    command,
                },
                auto,
            )
        };
        let task = match &self {
            Self::Conflicts(options) => return options.run(home, actor, auto, machine).await,
            Self::Gc(gc) => return gc.run(home, actor, auto, machine).await,
            Self::Diff { task } | Self::Verify { task, .. } | Self::Integrate { task, .. } => *task,
            Self::IntegrateMany(batch) => {
                let data = batch.run(home, actor, auto).await?;
                if machine {
                    println!("{}", serde_json::to_string_pretty(&data)?);
                } else {
                    batch::print(&data);
                }
                return Ok(());
            }
            Self::Cleanup {
                task,
                dry_run,
                confirm,
                older_than,
            } => {
                ensure!(
                    *dry_run || *confirm,
                    "use --dry-run or specify a task and --confirm"
                );
                let mut results = Vec::new();
                let mut after = 0;
                loop {
                    let ids = if let Some(id) = task {
                        json!([{"task_id":id}])
                    } else {
                        call(Command::Retained { after }).await?
                    };
                    let rows = ids.as_array().context("missing retained tasks")?;
                    for id in rows {
                        after = id["task_id"].as_i64().context("missing task ID")?;
                        let row = call(Command::Inspect { task: after }).await?;
                        let check = cleanup(&row, actor, *older_than, *confirm).await;
                        let reason = if *confirm {
                            check?;
                            None
                        } else {
                            check.err().map(|e| e.to_string())
                        };
                        results.push(json!({"task_id":after,"worktree":row["worktree"],"eligible":reason.is_none(),"reason":reason,"removed":confirm}));
                    }
                    if rows.len() < 100 {
                        break;
                    }
                }
                println!("{}", serde_json::to_string_pretty(&results)?);
                return Ok(());
            }
        };
        let row = call(Command::Inspect { task }).await?;
        let tree = Tree::load(&row).await?;
        let data = match self {
            Self::Diff { .. } => {
                let data = tree.diff().await?;
                if !machine {
                    println!("{}", output::clean(&preview(&data)));
                    return Ok(());
                }
                data
            }
            Self::Verify {
                command,
                configured,
                ..
            } => {
                ensure!(row["lead"] == actor, "only the lead can run checks");
                ensure!(
                    !matches!(
                        row["phase"].as_str(),
                        Some("queued" | "preparing" | "watching")
                    ),
                    "worker still active"
                );
                let checks = if configured {
                    crate::config::checks(&tree.repo)?
                } else {
                    vec![command]
                };
                run_checks(&tree.tree, &checks)?;
                json!({"task_id":task,"passed":true})
            }
            Self::Integrate {
                commit,
                into,
                allow_stale_check,
                ..
            } => {
                let mut receipt = tree
                    .integrate(&row, actor, &commit, &into, allow_stale_check)
                    .await?;
                crate::dependencies::after_merge(home, actor, &tree.waiting, &mut receipt).await;
                receipt
            }
            Self::Conflicts(_) | Self::Cleanup { .. } | Self::IntegrateMany(_) | Self::Gc(_) => {
                unreachable!()
            }
        };
        println!("{}", serde_json::to_string_pretty(&data)?);
        Ok(())
    }
}

fn waiting_notice(data: &Value) -> String {
    if data["waiting_tasks"]
        .as_array()
        .is_some_and(|ids| !ids.is_empty())
    {
        format!(
            "Integration may launch paid tasks {}\n",
            data["waiting_tasks"]
        )
    } else {
        String::new()
    }
}

pub fn preview(data: &Value) -> String {
    let get = |key: &str| data[key].as_str().unwrap_or("");
    let verification = data["check_commit"]
        .as_str()
        .map_or_else(String::new, |sha| {
            let warning = if data["check_stale"] == true {
                " (stale)"
            } else {
                ""
            };
            format!("checked {sha}{warning}\n")
        });
    format!(
        "{}{}  →  {} [{}]\ncommit {}\n{verification}base   {}\n{}\n{}{}",
        waiting_notice(data),
        get("worktree"),
        get("repo"),
        get("target"),
        get("commit"),
        get("base"),
        get("status"),
        get("patch"),
        if data["truncated"] == true {
            "\nPreview truncated. Review the full patch in Git."
        } else {
            ""
        }
    )
}
