//! Compare working copies with their own dispatch bases, without writing the index.
use super::{Tree, bounded_diff, git};
use crate::{Command, Request, daemon, output};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(clap::Args)]
pub struct Options {
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// Rescan every two seconds and report changes
    #[arg(long)]
    watch: bool,
}

struct Checkout {
    task: i64,
    tree: Tree,
    untracked: BTreeSet<String>,
}

async fn files(tree: &Tree) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
    let tracked = git(
        &tree.tree,
        &[
            "--no-optional-locks",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--name-only",
            "-z",
            &tree.base,
            "--",
        ],
    )
    .await?;
    let others = git(
        &tree.tree,
        &[
            "--no-optional-locks",
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
        ],
    )
    .await?;
    let paths = |s: &str| {
        s.split_terminator('\0')
            .map(str::to_owned)
            .collect::<BTreeSet<_>>()
    };
    Ok((paths(&tracked), paths(&others)))
}

// Double the line coordinates to represent insertions between original lines.
fn ranges(patch: &str) -> Vec<(u64, u64)> {
    patch
        .lines()
        .filter_map(|line| {
            let old = line.strip_prefix("@@ -")?.split_once(' ')?.0;
            let (start, count) = old.split_once(',').unwrap_or((old, "1"));
            let start = start.parse::<u64>().ok()?.checked_mul(2)?;
            let count = count.parse::<u64>().ok()?;
            if count == 0 {
                Some((start + 1, start + 1))
            } else {
                Some((start, start.checked_add((count - 1).checked_mul(2)?)?))
            }
        })
        .collect()
}

fn overlap(a: &[(u64, u64)], b: &[(u64, u64)]) -> Option<u64> {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].1 < b[j].0 {
            i += 1;
        } else if b[j].1 < a[i].0 {
            j += 1;
        } else {
            return Some(a[i].0.max(b[j].0));
        }
    }
    None
}

async fn assess(path: &str, owners: &[&Checkout]) -> Result<Value> {
    let first = &owners[0].tree.base;
    let mut row = json!({"path":path,"tasks":owners.iter().map(|o|o.task).collect::<Vec<_>>()});
    if owners.iter().any(|o| o.untracked.contains(path)) {
        row["risk"] = json!("untracked");
    } else if owners.iter().any(|o| &o.tree.base != first) {
        row["risk"] = json!("different_bases");
    } else {
        type Ranges = Vec<(u64, u64)>;
        let mut changes: Vec<(i64, Ranges)> = Vec::new();
        let mut unknown = false;
        let mut overlaps = Vec::new();
        for owner in owners {
            let (patch, truncated) = bounded_diff(
                &owner.tree.tree,
                &["--unified=0", "--no-renames", first, "--", path],
            )
            .await?;
            let edits = ranges(&patch);
            unknown |= truncated || edits.is_empty();
            for (task, other) in &changes {
                if let Some(pos) = overlap(other, &edits) {
                    overlaps.push(json!({"tasks":[task,owner.task],"line":pos/2,"after":pos%2==1}));
                }
            }
            changes.push((owner.task, edits));
        }
        row["risk"] = json!(if !overlaps.is_empty() {
            "overlap"
        } else if unknown {
            "shared"
        } else {
            "separate_lines"
        });
        row["overlaps"] = json!(overlaps);
    }
    Ok(row)
}

async fn scan(home: &Path, actor: &str, auto: bool, root: &Path) -> Result<Value> {
    let mut after = 0;
    let mut checkouts = Vec::new();
    let mut paths: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut skipped = Vec::new();
    loop {
        let page = daemon::call(
            home,
            Request {
                actor: actor.into(),
                command: Command::GcPage {
                    open_only: true,
                    after,
                    repo: Some(root.into()),
                },
            },
            auto,
        )
        .await?;
        let rows = page.as_array().context("invalid worktree inventory")?;
        for row in rows {
            after = row["task_id"].as_i64().context("missing task ID")?;
            // Older daemons ignore open_only and return approved tasks too.
            if row["state"] == "approved" {
                continue;
            }
            let result = async {
                let tree = Tree::load(row).await?;
                let (tracked, untracked) = files(&tree).await?;
                ensure!(tree.repo == root, "repository changed");
                for path in tracked.union(&untracked) {
                    paths.entry(path.clone()).or_default().push(checkouts.len());
                }
                checkouts.push(Checkout {
                    task: after,
                    tree,
                    untracked,
                });
                Ok::<_, anyhow::Error>(())
            }
            .await;
            if let Err(error) = result {
                skipped.push(json!({"task_id":after,"reason":error.to_string()}));
            }
        }
        if rows.len() < 100 {
            break;
        }
    }
    let mut shared = Vec::new();
    for (path, indexes) in paths {
        if indexes.len() < 2 {
            continue;
        }
        let owners = indexes.iter().map(|&i| &checkouts[i]).collect::<Vec<_>>();
        shared.push(assess(&path, &owners).await?);
    }
    Ok(json!({"repo":root,"scanned":checkouts.len(),"shared":shared,"skipped":skipped}))
}

impl Options {
    pub async fn run(&self, home: &Path, actor: &str, auto: bool, machine: bool) -> Result<()> {
        let root = PathBuf::from(git(&self.repo, &["rev-parse", "--show-toplevel"]).await?)
            .canonicalize()?;
        let mut previous = None;
        loop {
            let report = scan(home, actor, auto && previous.is_none(), &root).await?;
            if previous.as_ref() != Some(&report) {
                if machine {
                    println!("{report}");
                } else {
                    let rows = report["shared"].as_array().unwrap();
                    println!(
                        "{} worktrees scanned · {} shared paths",
                        report["scanned"],
                        rows.len()
                    );
                    for row in rows {
                        println!(
                            "  {}  {}  {}",
                            row["tasks"],
                            output::field(row, "risk"),
                            output::field(row, "path")
                        );
                        for hit in row["overlaps"].as_array().into_iter().flatten() {
                            println!(
                                "    {}  {} base line {}",
                                hit["tasks"],
                                if hit["after"] == true { "after" } else { "at" },
                                hit["line"]
                            );
                        }
                    }
                    for skipped in report["skipped"].as_array().unwrap() {
                        println!(
                            "  Skipped #{}  {}",
                            skipped["task_id"],
                            output::field(skipped, "reason")
                        );
                    }
                }
                previous = Some(report);
            }
            if !self.watch {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}
