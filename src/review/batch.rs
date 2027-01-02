//! Build a candidate on a detached checkout. Only the final fast-forward
//! touches the target, after validating the reviewed inputs a second time.
use super::{Tree, approved, git, patch, run_checks};
use crate::{Command, Request, config, daemon, output};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

#[derive(clap::Args)]
pub struct Batch {
    /// Task IDs in merge order
    #[arg(required=true,num_args=2..)]
    tasks: Vec<i64>,
    #[arg(long)]
    into: String,
    /// Accept reviewed commits that differ from their automatically checked commits
    #[arg(long)]
    allow_stale_check: bool,
    /// Apply a reviewed preview, including the same order and checks
    #[arg(long, value_name = "PREVIEW_ID")]
    confirm: Option<String>,
    /// Run verify.commands from the trusted target repository
    #[arg(long, conflicts_with = "command")]
    configured: bool,
    /// Explicit command to check the combined checkout
    #[arg(last = true)]
    command: Vec<String>,
}

impl Batch {
    async fn sources(&self, home: &Path, actor: &str, auto: bool) -> Result<Vec<Tree>> {
        let mut trees: Vec<Tree> = Vec::new();
        let mut seen = HashSet::new();
        for &task in &self.tasks {
            ensure!(seen.insert(task), "duplicate task {task}");
            let row = daemon::call(
                home,
                Request {
                    actor: actor.to_owned(),
                    command: Command::Inspect { task },
                },
                auto,
            )
            .await?;
            approved(&row, actor)?;
            let tree = Tree::load(&row).await?;
            tree.require_current_check(self.allow_stale_check)?;
            ensure!(
                !self.into.is_empty() && tree.target == self.into,
                "target branch changed or detached"
            );
            if let Some(first) = trees.first() {
                ensure!(
                    tree.repo == first.repo && tree.head == first.head,
                    "tasks must share the same repository and target HEAD"
                );
            }
            ensure!(
                git(&tree.tree, &["status", "--porcelain"])
                    .await?
                    .is_empty(),
                "task {task} must have a clean worktree"
            );
            git(
                &tree.tree,
                &["merge-base", "--is-ancestor", &tree.base, &tree.commit],
            )
            .await
            .context("worker history changed")?;
            trees.push(tree);
        }
        let repo = &trees[0].repo;
        ensure!(
            git(repo, &["status", "--porcelain"]).await?.is_empty(),
            "target must be clean"
        );
        Ok(trees)
    }

    fn checks(&self, repo: &Path) -> Result<Vec<Vec<String>>> {
        if self.configured {
            config::checks(repo)
        } else if self.command.is_empty() {
            Ok(Vec::new())
        } else {
            Ok(vec![self.command.clone()])
        }
    }

    pub async fn run(&self, home: &Path, actor: &str, auto: bool) -> Result<Value> {
        let trees = self.sources(home, actor, auto).await?;
        let first = &trees[0];
        let repo = &first.repo;
        let checks = self.checks(repo)?;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("candidate");
        let name = path.to_str().context("invalid temporary path")?;
        git(
            repo,
            &[
                "-c",
                "core.hooksPath=/dev/null",
                "worktree",
                "add",
                "--detach",
                name,
                &first.head,
            ],
        )
        .await?;
        let result = self.candidate(&trees, &checks, &path).await;
        // Always unregister the scratch checkout, including conflicts and check failures.
        git(repo, &["worktree", "remove", "--force", "--", name])
            .await
            .context("could not remove temporary integration worktree")?;
        let (mut data, commit) = result?;
        if self.confirm.is_some() {
            ensure!(
                self.sources(home, actor, false).await? == trees && self.checks(repo)? == checks,
                "inputs changed during checks. Review a new preview"
            );
            ensure!(
                git(repo, &["branch", "--show-current"]).await? == self.into
                    && git(repo, &["rev-parse", "HEAD"]).await? == first.head,
                "target moved during review"
            );
            git(
                repo,
                &["merge", "--ff-only", "--no-overwrite-ignore", &commit],
            )
            .await?;
            data["integrated"] = json!(commit);
            let waiting = waiting_tasks(&trees);
            crate::dependencies::after_merge(home, actor, &waiting, &mut data).await;
        }
        Ok(data)
    }

    async fn candidate(
        &self,
        trees: &[Tree],
        checks: &[Vec<String>],
        path: &Path,
    ) -> Result<(Value, String)> {
        let first = &trees[0];
        let mut sources = Vec::new();
        for (task, tree) in self.tasks.iter().zip(trees) {
            if let Err(error) = git(
                path,
                &[
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "rerere.enabled=false",
                    "-c",
                    "user.name=jobctl",
                    "-c",
                    "user.email=jobctl@localhost",
                    "merge",
                    "--no-ff",
                    "--no-edit",
                    "--no-gpg-sign",
                    "-m",
                    &format!("Merge jobctl task {task}"),
                    &tree.commit,
                ],
            )
            .await
            {
                let files = git(path, &["diff", "--name-only", "--diff-filter=U"]).await?;
                if !files.is_empty() {
                    bail!(
                        "merge conflict on task {task}: {}",
                        files.lines().collect::<Vec<_>>().join(", ")
                    );
                }
                return Err(error).with_context(|| format!("could not merge task {task}"));
            }
            sources.push(json!({"task_id":task,"commit":tree.commit,
                "check_commit":tree.checked,"check_stale":tree.check_stale()}));
        }
        let commit = git(path, &["rev-parse", "HEAD"]).await?;
        ensure!(commit != first.head, "all tasks are already integrated");
        let tree = git(path, &["rev-parse", "HEAD^{tree}"]).await?;
        // The same merge can have different commit timestamps on the second run.
        // Bind confirmation to the content, ordered parent commits and check arguments.
        let waiting = waiting_tasks(trees);
        let manifest = json!([
            first.repo,
            first.target,
            first.head,
            sources,
            tree,
            checks,
            waiting
        ]);
        let file = tempfile::NamedTempFile::new()?;
        serde_json::to_writer(file.as_file(), &manifest)?;
        let id = git(
            path,
            &[
                "hash-object",
                "--no-filters",
                file.path().to_str().context("invalid temporary path")?,
            ],
        )
        .await?;
        if let Some(expected) = &self.confirm {
            ensure!(
                *expected == id,
                "preview changed. Review the new combination before confirming"
            );
        }
        let (diff, truncated) = patch(path, &first.head).await?;
        run_checks(path, checks)?;
        ensure!(
            git(path, &["rev-parse", "HEAD"]).await? == commit
                && git(path, &["status", "--porcelain", "--untracked-files=no"])
                    .await?
                    .is_empty(),
            "checks changed the candidate"
        );
        let data = json!({"waiting_tasks":waiting,"preview_id":id,"target":first.target,"target_head":first.head,"sources":sources,
            "tree":tree,"patch":diff,"truncated":truncated,"checks_passed":checks.len()});
        Ok((data, commit))
    }
}

fn waiting_tasks(trees: &[Tree]) -> Vec<i64> {
    let mut ids = trees
        .iter()
        .flat_map(|t| t.waiting.iter().copied())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    ids
}

pub fn print(data: &Value) {
    println!(
        "{}  {}  ·  {} checks passed",
        output::field(data, "target"),
        output::field(data, "target_head"),
        data["checks_passed"]
    );
    for source in data["sources"].as_array().unwrap() {
        println!(
            "  #{}  {}",
            source["task_id"],
            output::field(source, "commit")
        );
        if source["check_stale"] == true {
            println!(
                "    stale verification: checked {}",
                output::field(source, "check_commit")
            );
        }
    }
    if let Some(sha) = data["integrated"].as_str() {
        println!("Integrated {sha}");
        if let Some(warning) = data["warning"].as_str() {
            println!("{warning}");
        }
        for task in data["dependents"].as_array().into_iter().flatten() {
            println!(
                "  #{}  {}",
                task["task_id"],
                task["reason"].as_str().unwrap_or("queued")
            );
        }
    } else {
        print!("{}", super::waiting_notice(data));
        println!("{}", output::clean(data["patch"].as_str().unwrap()));
        if data["truncated"] == true {
            println!(
                "Patch truncated. Inspect the full Git tree {} before confirming.",
                output::field(data, "tree")
            );
        }
        println!(
            "Review, then repeat with --confirm {} before any command separator.",
            output::field(data, "preview_id")
        );
    }
}
