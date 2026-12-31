//! Waiting tasks are durable assignments. Git inspection happens in the lead's
//! client, then queue admission and removal of the wait happen atomically.
use crate::{
    Command, DispatchOptions, Request, daemon,
    store::list,
    worker::{self, git},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

pub fn defer(
    tx: &Transaction,
    task: i64,
    lead: &str,
    options: &DispatchOptions,
    after: &[i64],
    target: &str,
) -> Result<Value> {
    ensure!(
        !target.is_empty() && options.repo.is_absolute(),
        "invalid dependency target"
    );
    ensure!(
        (1..=64).contains(&after.len()),
        "expected 1–64 prerequisites"
    );
    options.validate_model()?;
    let mut seen = BTreeSet::new();
    for &parent in after {
        ensure!(seen.insert(parent), "duplicate prerequisite #{parent}");
        // Only existing, earlier tasks can be parents, so cycles are impossible.
        let valid:bool=tx.query_row("SELECT EXISTS(
          SELECT 1 FROM tasks p LEFT JOIN runs r ON r.task_id=p.id LEFT JOIN deferred_runs d ON d.task_id=p.id
          WHERE p.id=?1 AND p.id<?2 AND p.lead=?3 AND p.project=(SELECT project FROM tasks WHERE id=?2)
          AND coalesce(r.repo,json_extract(d.options,'$.repo'))=?4)",
          params![parent,task,lead,options.repo.to_str()],|r|r.get(0))?;
        ensure!(
            valid,
            "prerequisite #{parent} must be an earlier run by the same lead in this project and repository"
        );
        tx.execute(
            "INSERT INTO dependencies(task_id,parent) VALUES(?,?)",
            params![task, parent],
        )?;
    }
    let ids = after
        .iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(", ");
    tx.execute(
        "INSERT INTO deferred_runs VALUES(?,?,?)",
        params![task, serde_json::to_string(options)?, target],
    )?;
    tx.execute(
        "UPDATE tasks SET waiting_on=? WHERE id=?",
        params![ids, task],
    )?;
    tx.execute("INSERT INTO events(task_id,kind,sender,recipient,body) SELECT id,'waiting',lead,worker,? FROM tasks WHERE id=?",
        params![format!("Waiting for {ids} on {target}"),task])?;
    Ok(
        json!({"task_id":task,"phase":"waiting","after":after,"target":target,"event_id":tx.last_insert_rowid()}),
    )
}

pub fn describe(db: &Connection, task: i64, data: &mut Value) -> Result<()> {
    if data["waiting_on"].is_string() {
        let (options, target): (String, String) = db.query_row(
            "SELECT options,target FROM deferred_runs WHERE task_id=?",
            [task],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let plan: DispatchOptions = serde_json::from_str(&options)?;
        data["target"] = json!(target);
        data["repo"] = json!(plan.repo);
        data["base"] = json!(plan.base);
        data["backend"] = json!(plan.backend);
        data["model"] = json!(plan.model);
    }
    let mut waiting = db.prepare("SELECT d.task_id FROM dependencies d JOIN deferred_runs w ON w.task_id=d.task_id WHERE d.parent=? ORDER BY d.task_id")?;
    data["waiting_tasks"] = json!(
        waiting
            .query_map([task], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    );
    data["dependencies"] = list(
        db,
        "SELECT t.id task_id,t.title,t.state,t.waiting_on,r.branch,r.worktree,r.repo,r.base
        FROM dependencies d JOIN tasks t ON t.id=d.parent LEFT JOIN runs r ON r.task_id=t.id
        WHERE d.task_id=? ORDER BY t.id",
        [task],
    )?;
    Ok(())
}

pub fn cancel(tx: &Transaction, actor: &str, task: i64) -> Result<Option<Value>> {
    let Some(lead) = tx
        .query_row(
            "SELECT lead FROM tasks WHERE id=? AND waiting_on IS NOT NULL",
            [task],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    ensure!(actor == lead, "only the task lead can cancel");
    tx.execute("UPDATE tasks SET waiting_on=NULL WHERE id=?", [task])?;
    tx.execute("DELETE FROM deferred_runs WHERE task_id=?", [task])?;
    tx.execute("DELETE FROM dependencies WHERE task_id=?", [task])?;
    tx.execute("DELETE FROM verification_plans WHERE task_id=?", [task])?;
    tx.execute("INSERT INTO events(task_id,kind,sender,recipient,body) SELECT id,'unscheduled',lead,worker,'Automatic launch cancelled. Assignment available for manual work.' FROM tasks WHERE id=?",[task])?;
    Ok(Some(json!({"task_id":task,"phase":"assigned"})))
}

pub fn release(tx: &Transaction, actor: &str, task: i64, base: &str) -> Result<Value> {
    let plan:String=tx.query_row("SELECT options FROM deferred_runs JOIN tasks ON id=task_id WHERE task_id=? AND lead=? AND waiting_on IS NOT NULL",
        params![task,actor],|r|r.get(0)).optional()?.context("task no longer waiting for this lead")?;
    let pending:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM dependencies d JOIN tasks t ON t.id=d.parent WHERE d.task_id=? AND t.state!='approved')",
        [task],|r|r.get(0))?;
    ensure!(!pending, "prerequisites still pending");
    let mut options: DispatchOptions = serde_json::from_str(&plan)?;
    options.base = base.into();
    tx.execute("DELETE FROM deferred_runs WHERE task_id=?", [task])?;
    tx.execute("UPDATE tasks SET waiting_on=NULL WHERE id=?", [task])?;
    worker::dispatch(tx, actor, task, &options)
}

pub async fn advance(home: &Path, actor: &str, auto: bool, task: i64) -> Result<Value> {
    let row = daemon::call(
        home,
        Request {
            actor: actor.into(),
            command: Command::Inspect { task },
        },
        auto,
    )
    .await?;
    ensure!(row["lead"] == actor, "only the task lead can advance");
    ensure!(row["waiting_on"].is_string(), "task is not waiting");
    let repo = Path::new(row["repo"].as_str().context("missing repository")?);
    let target = row["target"].as_str().context("missing target")?;
    let head = git(repo, &["rev-parse", "HEAD"]).await?;
    git(
        repo,
        &[
            "merge-base",
            "--is-ancestor",
            row["base"].as_str().context("missing base")?,
            &head,
        ],
    )
    .await
    .context("target history changed")?;
    for parent in row["dependencies"]
        .as_array()
        .context("missing dependencies")?
    {
        let id = &parent["task_id"];
        ensure!(
            parent["state"] == "approved",
            "prerequisite #{id} is {}",
            crate::output::field(parent, "state")
        );
        ensure!(
            parent["repo"] == row["repo"],
            "prerequisite #{id} repository changed"
        );
        let branch = parent["branch"]
            .as_str()
            .context("prerequisite has no worker branch")?;
        let commit = git(
            repo,
            &[
                "rev-parse",
                "--verify",
                &format!("refs/heads/{branch}^{{commit}}"),
            ],
        )
        .await?;
        git(
            repo,
            &[
                "merge-base",
                "--is-ancestor",
                parent["base"]
                    .as_str()
                    .context("missing prerequisite base")?,
                &commit,
            ],
        )
        .await
        .with_context(|| format!("prerequisite #{id} history changed"))?;
        let tree = Path::new(
            parent["worktree"]
                .as_str()
                .context("missing worktree path")?,
        );
        if tree.try_exists()? {
            ensure!(
                git(tree, &["branch", "--show-current"]).await? == branch
                    && git(tree, &["rev-parse", "HEAD"]).await? == commit
                    && git(tree, &["status", "--porcelain"]).await?.is_empty(),
                "prerequisite #{id} worktree changed or dirty"
            );
        }
        git(repo, &["merge-base", "--is-ancestor", &commit, &head])
            .await
            .with_context(|| format!("prerequisite #{id} is not integrated into {target}"))?;
    }
    ensure!(
        git(repo, &["branch", "--show-current"]).await? == target
            && git(repo, &["rev-parse", "HEAD"]).await? == head,
        "expected unchanged target branch {target}"
    );
    daemon::call(
        home,
        Request {
            actor: actor.into(),
            command: Command::ReleaseTask { task, base: head },
        },
        false,
    )
    .await
}

// A successful Git merge is final. Report follow-up issues separately.
pub async fn after_merge(home: &Path, actor: &str, tasks: &[i64], data: &mut Value) {
    if tasks.is_empty() {
        return;
    }
    let mut outcomes = Vec::new();
    for &task in tasks {
        outcomes.push(match advance(home, actor, false, task).await {
            Ok(receipt) => receipt,
            Err(e) => json!({"task_id":task,"reason":crate::output::clean(&e.to_string())}),
        });
    }
    data["dependents"] = json!(outcomes);
}
