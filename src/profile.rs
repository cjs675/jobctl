//! Local CLI discovery never invokes a worker or reads provider credentials.
use crate::{
    Command, DaemonAction, DispatchOptions, Request, daemon,
    store::{Store, list},
    worker::{Backend, git},
};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(clap::Subcommand, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// Save a named backend and optional model or mode
    Set {
        name: String,
        #[arg(long)]
        backend: Backend,
        #[arg(long)]
        model: Option<String>,
    },
    List,
    Remove {
        name: String,
    },
}

fn workers(limits: Option<&crate::Limits>) -> Value {
    let mut workers = json!({});
    let path = env::var_os("PATH").unwrap_or_default();
    for &backend in Backend::value_variants() {
        let name = backend.name();
        let exe = env::split_paths(&path)
            .filter(|d| d.is_absolute())
            .map(|d| d.join(name))
            .find(|p| {
                p.metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            });
        let limit = limits.map(|l| {
            l.backend_limit
                .iter()
                .find(|(b, _)| *b == backend)
                .map_or(l.max_workers, |(_, n)| l.max_workers.min(*n))
        });
        workers[name] = json!({"available":exe.is_some(),"path":exe,"limit":limit});
    }
    workers
}

impl Store {
    pub fn profile(&self, p: &Profile) -> Result<Value> {
        match p {
            Profile::Set {
                name,
                backend,
                model,
            } => {
                ensure!(
                    !name.is_empty()
                        && name.len() <= 64
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                        && !name.starts_with('-'),
                    "invalid profile name"
                );
                DispatchOptions {
                    repo: PathBuf::new(),
                    base: String::new(),
                    backend: *backend,
                    model: model.clone(),
                }
                .validate_model()?;
                self.db.execute("INSERT INTO profiles(name,backend,model) VALUES(?,?,?) ON CONFLICT(name) DO UPDATE SET backend=excluded.backend,model=excluded.model",params![name,backend.name(),model])?;
                Ok(json!({"name":name,"backend":backend,"model":model}))
            }
            Profile::Remove { name } => {
                ensure!(
                    self.db
                        .execute("DELETE FROM profiles WHERE name=?", [name])?
                        == 1,
                    "unknown profile"
                );
                Ok(json!({"removed":name}))
            }
            Profile::List => list(
                &self.db,
                "SELECT name,backend,model FROM profiles ORDER BY name",
                [],
            ),
        }
    }

    pub fn catalog(&self) -> Result<Value> {
        let recent = list(
            &self.db,
            "SELECT backend,model FROM (SELECT backend,model,id FROM attempts WHERE model<>'' ORDER BY id DESC LIMIT 100) GROUP BY backend,model ORDER BY max(id) DESC LIMIT 10",
            [],
        )?;
        let schema: i64 = self
            .db
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        Ok(
            json!({"workers":workers(Some(&self.limits)),"schema":schema,"timeout":self.limits.timeout,"stall_after":self.limits.stall_after,
            "profiles":self.profile(&Profile::List)?,"recent":recent}),
        )
    }
}

pub async fn resolve(
    home: &Path,
    actor: &str,
    auto: bool,
    name: &str,
    options: &mut DispatchOptions,
) -> Result<()> {
    let rows = daemon::call(
        home,
        Request {
            actor: actor.into(),
            command: Command::Profile {
                action: Profile::List,
            },
        },
        auto,
    )
    .await?;
    let row = rows
        .as_array()
        .context("invalid profiles")?
        .iter()
        .find(|p| p["name"] == name)
        .context("unknown profile. Check jobctl profile list")?;
    options.backend = serde_json::from_value(row["backend"].clone())?;
    options.model = serde_json::from_value(row["model"].clone())?;
    Ok(())
}

pub async fn doctor(home: &Path, actor: &str, repo: &Path, machine: bool) -> Result<()> {
    let call = |command| {
        daemon::call(
            home,
            Request {
                actor: actor.into(),
                command,
            },
            false,
        )
    };
    let status = call(Command::Daemon {
        action: DaemonAction::Status,
    })
    .await
    .unwrap_or_else(|e| json!({"status":"unreachable","error":e.to_string()}));
    let mut data = if status["status"] == "running" {
        call(Command::Catalog).await.unwrap_or_else(|_|json!({"warning":"Restart the daemon after active workers finish to use the new client."}))
    } else {
        json!({"workers":workers(None)})
    };
    data.as_object_mut().unwrap().remove("profiles");
    data.as_object_mut().unwrap().remove("recent");
    data["daemon"] = status;
    data["home"] = json!(home);
    data["version"] = json!(env!("CARGO_PKG_VERSION"));
    data["repository"] = match git(repo, &["rev-parse", "--verify", "HEAD^{commit}"]).await {
        Ok(head) => json!({"head":head,"branch":git(repo,&["branch","--show-current"]).await.ok()}),
        Err(e) => json!({"error":e.to_string()}),
    };
    if machine {
        println!("{}", serde_json::to_string_pretty(&data)?);
    } else {
        let get = |row: &Value, key: &str| crate::output::field(row, key);
        println!(
            "jobctl {}   {}   daemon {} {}   schema {}\n{}",
            get(&data, "version"),
            get(&data, "home"),
            get(&data["daemon"], "status"),
            get(&data["daemon"], "version"),
            get(&data, "schema"),
            get(&data["daemon"], "error")
        );
        let repo = &data["repository"];
        println!(
            "Git  {} {} {}",
            get(repo, "branch"),
            get(repo, "head"),
            get(repo, "error")
        );
        if let Some(w) = data["workers"].as_object() {
            for (name, worker) in w {
                let path = get(worker, "path");
                println!(
                    "{name:<10} {:>3}   {}",
                    get(worker, "limit"),
                    if path.is_empty() {
                        "missing from PATH"
                    } else {
                        &path
                    }
                );
            }
        }
        println!(
            "{}  Availability checks PATH only. Login and model access are unknown.",
            get(&data, "warning")
        );
    }
    Ok(())
}
