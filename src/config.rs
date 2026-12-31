//! Repository settings are only loaded by explicit client commands.
use crate::{
    Assignment, Command, DispatchOptions,
    worker::{Backend, git},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    project: Project,
    workers: BTreeMap<String, Role>,
    verify: Option<Verify>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    name: String,
    default_branch: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Role {
    backend: Backend,
    model: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Verify {
    pub commands: Vec<Vec<String>>,
    #[serde(default)]
    pub max_retries: u8,
    #[serde(default)]
    automatic: bool,
}

impl Verify {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.max_retries <= 5, "verify.max_retries must be 0–5");
        ensure!(
            serde_json::to_vec(self)?.len() <= crate::MAX_BODY,
            "verification plan too large"
        );
        validate_checks(&self.commands)
    }
}

fn load(repo: &Path) -> Result<Config> {
    let path = repo.join("jobctl.toml");
    let contents =
        fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
    toml::from_str(&contents).map_err(|e| anyhow::anyhow!("invalid jobctl.toml: {}", e.message()))
}

pub async fn init(repo: &Path) -> Result<()> {
    let root = PathBuf::from(git(repo, &["rev-parse", "--show-toplevel"]).await?);
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project");
    let branch = git(&root, &["branch", "--show-current"]).await?;
    let mut template = format!("[project]\nname = {}\n", toml::Value::String(name.into()));
    if !branch.is_empty() {
        template.push_str(&format!(
            "default_branch = {}\n",
            toml::Value::String(branch)
        ));
    }
    template.push_str(
        r#"
[workers.builder]
backend = "codex"
# model = "your-model"

# [verify]
# commands = [["cargo", "test"]]
# automatic = true  # require --auto-verify on run
# max_retries = 1
"#,
    );
    let path = root.join("jobctl.toml");
    let mut file = fs::File::create_new(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => anyhow::anyhow!("{} already exists", path.display()),
        _ => anyhow::anyhow!("cannot create {}: {}", path.display(), e.kind()),
    })?;
    file.write_all(template.as_bytes())?;
    println!("{}", serde_json::json!({"created":path}));
    Ok(())
}

pub async fn launch(
    repo: PathBuf,
    worker: String,
    title: String,
    mut spec: Option<String>,
    auto_verify: bool,
    after: Vec<i64>,
) -> Result<Command> {
    let mut options = DispatchOptions {
        repo,
        backend: Backend::default(),
        model: None,
        base: String::new(),
    };
    options.resolve().await?;
    let mut config = load(&options.repo)?;
    let role = config
        .workers
        .remove(&worker)
        .with_context(|| format!("unknown worker role '{worker}' in jobctl.toml"))?;
    if let Some(expected) = config.project.default_branch {
        ensure!(
            !expected.is_empty()
                && git(&options.repo, &["branch", "--show-current"]).await? == expected,
            "jobctl.toml requires branch {expected}"
        );
    }
    options.backend = role.backend;
    options.model = role.model;
    options.validate_model()?;
    if let Some(path) = &mut spec {
        crate::read_markdown("--spec", path)?;
    }
    let assignment = Assignment {
        project: config.project.name,
        worker,
        title,
        spec,
    };
    ensure!(
        auto_verify || !config.verify.as_ref().is_some_and(|v| v.automatic),
        "review verify.commands and max_retries, then run with --auto-verify"
    );
    let verify = if auto_verify {
        let verify = config.verify.context("missing [verify] in jobctl.toml")?;
        verify.validate()?;
        Some(verify)
    } else {
        None
    };
    if !after.is_empty() {
        let target = git(&options.repo, &["branch", "--show-current"]).await?;
        ensure!(!target.is_empty(), "--after requires a checked-out branch");
        return Ok(Command::Defer {
            assignment,
            options,
            verify,
            after,
            target,
        });
    }
    if let Some(verify) = verify {
        return Ok(Command::VerifiedLaunch {
            assignment,
            options,
            verify,
        });
    }
    Ok(Command::Launch {
        assignment,
        options,
    })
}

pub fn checks(repo: &Path) -> Result<Vec<Vec<String>>> {
    let commands = load(repo)?
        .verify
        .context("missing [verify] in jobctl.toml")?
        .commands;
    validate_checks(&commands)?;
    Ok(commands)
}

fn validate_checks(commands: &[Vec<String>]) -> Result<()> {
    ensure!(
        !commands.is_empty()
            && commands
                .iter()
                .all(|c| c.first().is_some_and(|s| !s.trim().is_empty())),
        "expected nonempty verify.commands argument lists"
    );
    Ok(())
}

pub fn diagnose(repo: &Path) -> Result<Vec<Backend>> {
    let meta = repo.join("jobctl.toml").symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= crate::MAX_BODY as u64,
        "expected a regular jobctl.toml up to 256 KiB"
    );
    let config = load(repo)?;
    ensure!(
        !config.project.name.trim().is_empty(),
        "missing project name"
    );
    if let Some(verify) = config.verify {
        verify.validate()?;
    }
    let mut backends = Vec::new();
    for role in config.workers.into_values() {
        DispatchOptions {
            repo: repo.into(),
            backend: role.backend,
            model: role.model,
            base: String::new(),
        }
        .validate_model()?;
        if !backends.contains(&role.backend) {
            backends.push(role.backend);
        }
    }
    Ok(backends)
}
