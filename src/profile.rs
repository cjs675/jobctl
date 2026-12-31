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
            "copilot_allow_all_tools_and_paths":self.limits.copilot_allow_all_tools_and_paths,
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

fn database_health(home: &Path) -> Result<Value> {
    let path = home.join("jobctl.db");
    if !path.try_exists()? {
        return Ok(json!({"status":"missing"}));
    }
    let meta = home.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "JOBCTL_HOME must be a private directory (mode 700)"
    );
    ensure!(
        path.symlink_metadata()?.is_file(),
        "expected a regular database file"
    );
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let schema: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let journal: String = db.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
    let check: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    ensure!(check == "ok", "SQLite quick_check failed");
    ensure!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
            [],
            |r| r.get::<_, bool>(0)
        )?,
        "foreign key check failed"
    );
    let status = match schema.cmp(&crate::store::SCHEMA_VERSION) {
        std::cmp::Ordering::Less => "upgrade_required",
        std::cmp::Ordering::Greater => "newer_schema",
        std::cmp::Ordering::Equal => "ok",
    };
    Ok(json!({"status":status,"schema":schema,"journal_mode":journal}))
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
    data["database"] =
        database_health(home).unwrap_or_else(|e| json!({"status":"error","error":e.to_string()}));
    data["git_version"] = json!(git(Path::new("."), &["--version"]).await.ok());
    data["repository"] = match git(repo, &["rev-parse", "--verify", "HEAD^{commit}"]).await {
        Ok(head) => json!({"head":head,"branch":git(repo,&["branch","--show-current"]).await.ok()}),
        Err(e) => json!({"error":e.to_string()}),
    };
    let mut actions = Vec::<String>::new();
    if data["copilot_allow_all_tools_and_paths"] == true {
        actions.push("This daemon grants Copilot all tools and paths. Restart without --copilot-allow-all-tools-and-paths to disable.".into());
    }
    match data["database"]["status"].as_str() {
        Some("error")=>actions.push("Check home permissions and back up the entire home before investigating database damage.".into()),
        Some("upgrade_required")=>actions.push("Finish active work, stop the daemon and upgrade. The first start automatically snapshots the database to backups/ before migrating and blocks the migration if the backup fails.".into()),
        Some("newer_schema")=>actions.push("Use a newer jobctl binary for this database.".into()),
        _=>{}
    }
    if data["daemon"]["status"] == "unreachable"
        || (data["daemon"]["status"] == "running" && data["daemon"]["version"] != data["version"])
    {
        actions.push("Check daemon status and restart after active work completes.".into());
    }
    if data["git_version"].is_null() {
        actions.push("Install Git and check PATH.".into());
    }
    if data["repository"]["error"].is_string() {
        actions.push("Use --repo with a Git checkout containing a commit.".into());
    }
    data["config"] = match git(repo, &["rev-parse", "--show-toplevel"]).await {
        Ok(root) if Path::new(&root).join("jobctl.toml").exists() => {
            match crate::config::diagnose(Path::new(&root)) {
                Ok(backends) => {
                    for backend in &backends {
                        if data["workers"][backend.name()]["available"] == false {
                            actions.push(format!(
                                "Install {} or update PATH before launching the daemon.",
                                backend.name()
                            ));
                        }
                    }
                    json!({"status":"ok","backends":backends})
                }
                Err(e) => {
                    actions.push("Fix jobctl.toml before running a project role.".into());
                    json!({"status":"invalid","error":e.to_string()})
                }
            }
        }
        _ => json!({"status":"missing"}),
    };
    data["actions"] = json!(actions);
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
            get(&data["database"], "schema"),
            get(&data["daemon"], "error")
        );
        let repo = &data["repository"];
        for key in ["database", "config"] {
            println!(
                "{key}  {}  {}",
                get(&data[key], "status"),
                get(&data[key], "error")
            );
        }
        println!("{}", get(&data, "git_version"));
        for action in actions {
            println!("→ {action}");
        }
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
