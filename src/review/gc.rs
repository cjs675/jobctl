//! Preview by default. Removals use the same checks as explicit cleanup.
use super::{cleanup, field, git};
use crate::{Command, Request, daemon, output};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(clap::Args)]
pub struct Gc {
    task: Option<i64>,
    /// Limit the preview to this repository and include unrecognized linked worktrees
    #[arg(long, conflicts_with = "task")]
    repo: Option<PathBuf>,
    #[arg(long, conflicts_with = "confirm")]
    dry_run: bool,
    #[arg(long, requires = "task")]
    confirm: bool,
    /// Minimum days since approval
    #[arg(long, default_value_t = 0)]
    older_than: u32,
}

// Only size eligible checkouts. Shared Git objects live outside the linked tree.
async fn allocated(path: &Path) -> Option<u64> {
    let mut du = tokio::process::Command::new("du");
    du.arg("-sk").arg(path).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(10), du.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    std::str::from_utf8(&out.stdout)
        .ok()?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

impl Gc {
    pub async fn run(&self, home: &Path, actor: &str, auto: bool, machine: bool) -> Result<()> {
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
        let mut orphans = BTreeSet::new();
        let repo = if let Some(dir) = &self.repo {
            let root =
                PathBuf::from(git(dir, &["rev-parse", "--show-toplevel"]).await?).canonicalize()?;
            // Git's NUL-delimited listing handles paths containing whitespace.
            let listing = git(&root, &["worktree", "list", "--porcelain", "-z"]).await?;
            for item in listing.split("\0\0") {
                let mut fields = item.split('\0');
                if let Some(path) = fields.next().and_then(|v| v.strip_prefix("worktree "))
                    && fields.any(|v| v.starts_with("branch refs/heads/exp/jobctl-"))
                {
                    orphans.insert(path.to_owned());
                }
            }
            Some(root)
        } else {
            None
        };
        let mut after = 0;
        let mut total = Some(0_u64);
        let mut worktrees = Vec::new();
        loop {
            let page = match self.task {
                Some(task) => Value::Array(vec![call(Command::Inspect { task }).await?]),
                None => {
                    call(Command::GcPage {
                        after,
                        repo: repo.clone(),
                        open_only: false,
                    })
                    .await?
                }
            };
            let rows = page.as_array().context("expected worktree inventory")?;
            for row in rows {
                after = row["task_id"].as_i64().context("missing task ID")?;
                let path = field(row, "worktree")?;
                orphans.remove(path);
                if self.task.is_none() && (row["lead"] != actor || row["state"] != "approved") {
                    continue;
                }
                let missing = matches!(Path::new(path).try_exists(), Ok(false));
                let result = cleanup(row, actor, self.older_than, self.confirm).await;
                let reason = if self.confirm {
                    result?;
                    None
                } else {
                    result.err().map(|e| e.to_string())
                };
                let eligible = reason.is_none();
                let bytes = if eligible && !self.confirm {
                    let size = allocated(Path::new(path)).await;
                    total = total.zip(size).and_then(|(a, b)| a.checked_add(b));
                    size
                } else {
                    None
                };
                worktrees.push(
                    json!({"task_id":after,"worktree":path,"eligible":eligible,"missing":missing,
                    "reason":reason,"removed":self.confirm,"allocated_bytes":bytes}),
                );
            }
            if rows.len() < 100 {
                break;
            }
        }
        if machine {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &json!({"worktrees":worktrees,"reclaimable_bytes":total,"orphans":orphans})
                )?
            );
        } else {
            for row in worktrees {
                let status = if self.confirm {
                    "removed"
                } else {
                    row["reason"].as_str().unwrap_or("eligible")
                };
                println!(
                    "#{}  {}  {}",
                    row["task_id"],
                    output::field(&row, "worktree"),
                    output::clean(status)
                );
            }
            for path in orphans {
                println!("Unrecognized, inspect manually: {}", output::clean(&path));
            }
            if !self.confirm {
                println!(
                    "Estimated reclaimable bytes: {}\nPreview only. Remove one with jobctl gc TASK --confirm --older-than {}",
                    total.map_or_else(|| "unknown".into(), |n| n.to_string()),
                    self.older_than
                );
            }
        }
        Ok(())
    }
}
