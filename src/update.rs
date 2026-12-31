//! Updates run in the local CLI only. The release feed never supplies commands or download URLs.
use crate::{Command, DaemonAction, Request, daemon};
use anyhow::{Context, Result, ensure};
use semver::Version;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command as Process;

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const FORMULA: &str = "cjs675/tap/jobctl";
const GUIDE: &str = "https://docs.jobctl.systems/install";

#[derive(clap::Args)]
pub struct Options {
    /// Check GitHub for a newer stable release (default)
    #[arg(long, conflicts_with = "install")]
    check: bool,
    /// Stop the idle daemon and upgrade through the jobctl Homebrew tap
    #[arg(long)]
    install: bool,
    /// Upgrade jobctl through Homebrew on dashboard shutdown (Ctrl+C twice)
    #[arg(long, value_parser=["on","off"], conflicts_with_all=["check","install"])]
    auto: Option<String>,
}

pub fn automatic(home: &Path) -> bool {
    let path = home.join("auto-update");
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == 3)
        && fs::read(path).is_ok_and(|s| s == b"on\n")
}

pub fn set_automatic(home: &Path, enabled: bool) -> Result<()> {
    ensure!(
        !enabled || homebrew().is_some(),
        "Automatic updates require the cjs675/tap Homebrew installation."
    );
    daemon::prepare(home)?;
    let pref = tempfile::NamedTempFile::new_in(home)?;
    use std::io::Write;
    writeln!(pref.as_file(), "{}", if enabled { "on" } else { "off" })?;
    pref.persist(home.join("auto-update"))?;
    Ok(())
}

// Resolve the owning Homebrew installation, even with several prefixes on PATH.
fn homebrew() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let keg = exe.parent()?.parent()?;
    let cellar = keg.parent()?.parent()?;
    if exe != keg.join("bin/jobctl")
        || keg.parent()? != cellar.join("jobctl")
        || cellar.file_name()? != "Cellar"
    {
        return None;
    }
    let receipt: Value =
        serde_json::from_slice(&fs::read(keg.join("INSTALL_RECEIPT.json")).ok()?).ok()?;
    let brew = cellar.parent()?.join("bin/brew");
    (receipt["source"]["tap"] == "cjs675/tap" && brew.is_file()).then_some(brew)
}

pub struct Release {
    pub latest: Version,
    pub available: bool,
    brew: Option<PathBuf>,
}

impl Release {
    pub fn managed(&self) -> bool {
        self.brew.is_some()
    }

    pub fn message(&self) -> String {
        if !self.available {
            return format!("jobctl {CURRENT} is up to date (stable {}).", self.latest);
        }
        let hint = if self.managed() {
            "Run jobctl update --install"
        } else {
            GUIDE
        };
        format!("jobctl {CURRENT} → {}. {hint}", self.latest)
    }
}

pub async fn check() -> Result<Release> {
    let mut curl = Process::new("curl");
    curl.kill_on_drop(true)
        .current_dir("/")
        .stdin(Stdio::null())
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--max-time",
            "8",
            "--max-filesize",
            "1048576",
            "--user-agent",
            concat!("jobctl/", env!("CARGO_PKG_VERSION")),
            "https://api.github.com/repos/cjs675/jobctl/releases/latest",
        ]);
    let out = tokio::time::timeout(Duration::from_secs(10), curl.output())
        .await
        .context("Release check timed out")?
        .context("Install curl to check for updates")?;
    ensure!(
        out.status.success(),
        "Could not check GitHub releases. Check your connection or retry later."
    );
    #[derive(serde::Deserialize)]
    struct Tag {
        tag_name: String,
        draft: bool,
        prerelease: bool,
    }
    let tag: Tag = serde_json::from_slice(&out.stdout).context("Invalid GitHub release")?;
    let latest = Version::parse(
        tag.tag_name
            .strip_prefix('v')
            .context("Expected a vX.Y.Z tag")?,
    )?;
    ensure!(
        !tag.draft && !tag.prerelease && latest.pre.is_empty() && latest.build.is_empty(),
        "Expected a stable release"
    );
    Ok(Release {
        available: latest > Version::parse(CURRENT)?,
        latest,
        brew: homebrew(),
    })
}

async fn brew(path: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut cmd = Process::new(path);
    cmd.args(args)
        .current_dir("/")
        .stdin(Stdio::null())
        .env("HOMEBREW_NO_INSTALL_CLEANUP", "1");
    if args[0] != "update" {
        cmd.env("HOMEBREW_NO_AUTO_UPDATE", "1");
    }
    let out = cmd.output().await.context("Could not run Homebrew")?;
    ensure!(
        out.status.success(),
        "brew {} failed. Run brew {} manually for details.",
        args[0],
        args.join(" ")
    );
    Ok(out.stdout)
}

async fn formula(path: &Path) -> Result<Value> {
    let bytes = brew(path, &["info", "--json=v2", "--formula", FORMULA]).await?;
    let mut info: Value = serde_json::from_slice(&bytes)?;
    let formula = info
        .pointer_mut("/formulae/0")
        .context("Missing Homebrew formula")?
        .take();
    ensure!(
        formula["full_name"] == FORMULA,
        "Unexpected Homebrew formula"
    );
    Ok(formula)
}

async fn install(home: &Path, stop_as: Option<&str>, release: &Release) -> Result<()> {
    let path = release
        .brew
        .as_ref()
        .with_context(|| format!("Installation requires Homebrew from cjs675/tap. See {GUIDE}"))?;
    ensure!(release.available, "No newer release");
    daemon::prepare(home)?;
    let lock = |file: &str| -> Result<fs::File> {
        let f = fs::File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(home.join(file))?;
        f.try_lock()
            .context("Another update or daemon startup is in progress")?;
        Ok(f)
    };
    let _update = lock("update.lock")?;
    brew(path, &["update"]).await?;
    let info = formula(path).await?;
    let target = release.latest.to_string();
    ensure!(
        info["versions"]["stable"] == target,
        "Homebrew does not yet match release {target}. Retry later."
    );
    ensure!(
        info["pinned"] == false,
        "Check whether jobctl is pinned in Homebrew."
    );
    // Serialize startup against the idle-only stop and the package replacement.
    let _gate = lock("startup.lock")?;
    if let Some(actor) = stop_as {
        daemon::call(
            home,
            Request {
                actor: actor.to_owned(),
                command: Command::Daemon {
                    action: DaemonAction::Stop,
                },
            },
            false,
        )
        .await?;
    } else {
        // The dashboard already stopped its daemon. Never stop a replacement.
        ensure!(automatic(home), "Automatic updates disabled");
    }
    let _daemon = lock("jobctl.lock")?;
    brew(path, &["upgrade", FORMULA]).await?;
    let info = formula(path).await?;
    ensure!(
        info["linked_keg"]
            .as_str()
            .and_then(|v| v.split('_').next())
            == Some(&target),
        "Could not verify the linked Homebrew version. Check brew info {FORMULA}."
    );
    Ok(())
}

pub async fn after_dashboard(
    home: &Path,
    actor: &str,
    confirmed: Option<Release>,
    stopped: bool,
) -> Result<()> {
    let (release, stop_as) = if let Some(release) = confirmed {
        (release, Some(actor))
    } else if stopped && automatic(home) && homebrew().is_some() {
        eprintln!("Checking for jobctl updates…");
        let release = check().await?;
        if !release.available {
            return Ok(());
        }
        (release, None)
    } else {
        return Ok(());
    };
    eprintln!("Updating jobctl to {} through Homebrew…", release.latest);
    install(home, stop_as, &release).await?;
    println!(
        "Installed jobctl {}. Reopen jobctl to use it.",
        release.latest
    );
    Ok(())
}

pub async fn run(home: &Path, actor: &str, options: Options, machine: bool) -> Result<()> {
    if let Some(setting) = options.auto {
        let enabled = setting == "on";
        set_automatic(home, enabled)?;
        if machine {
            println!("{}", json!({"auto":enabled}));
        } else {
            println!("Automatic updates on dashboard shutdown (Ctrl+C twice) are {setting}.");
        }
        return Ok(());
    }
    let release = check().await?;
    let installed = options.install && release.available;
    if installed {
        if !machine {
            eprintln!("Updating jobctl to {} through Homebrew…", release.latest);
        }
        install(home, Some(actor), &release).await?;
    }
    if machine {
        println!(
            "{}",
            json!({"current":CURRENT,"latest":release.latest.to_string(),"available":release.available,
            "homebrew":release.managed(),"auto":automatic(home),"installed":installed,"guide":GUIDE})
        );
    } else if installed {
        println!(
            "Installed jobctl {}. Reopen jobctl to use it.",
            release.latest
        );
    } else {
        println!("{}", release.message());
    }
    Ok(())
}
