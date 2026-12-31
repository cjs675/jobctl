use super::IO_TIMEOUT;
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File, TryLockError},
    io,
    os::unix::{
        fs::{DirBuilderExt, FileExt, FileTypeExt, PermissionsExt},
        process::CommandExt,
    },
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    net::UnixStream,
    time::{sleep, timeout},
};

pub(crate) fn prepare(home: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(home)?;
    check_private(home)
}

fn check_private(home: &Path) -> Result<()> {
    let meta = home.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "JOBCTL_HOME must be a private directory (mode 700)"
    );
    Ok(())
}

async fn probe(socket: &Path) -> Result<Option<UnixStream>> {
    match UnixStream::connect(socket).await {
        Ok(stream) => Ok(Some(stream)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(e) => bail!("cannot connect to '{}' ({e})", socket.display()),
    }
}

// Serialize cold starts independently of the daemon's lifetime lock. Only retry
// connections here. A request that reached the daemon must never be replayed.
pub(super) async fn connect(home: &Path, start: bool) -> Result<Option<UnixStream>> {
    timeout(IO_TIMEOUT, connect_inner(home, start))
        .await
        .context("daemon startup timed out. Check `jobctl daemon status` or run `jobctl serve`.")?
}

async fn connect_inner(home: &Path, start: bool) -> Result<Option<UnixStream>> {
    let socket = home.join("jobctl.sock");
    if let Ok(meta) = socket.symlink_metadata() {
        check_private(home)?;
        ensure!(
            meta.file_type().is_socket(),
            "refusing to replace a non-socket"
        );
    }
    let existing = probe(&socket).await?;
    if existing.is_some() || !start {
        return Ok(existing);
    }

    prepare(home)?;
    let gate = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join("startup.lock"))?;
    while let Err(e) = gate.try_lock() {
        match e {
            TryLockError::WouldBlock => sleep(Duration::from_millis(20)).await,
            TryLockError::Error(e) => return Err(e.into()),
        }
    }
    if let Some(stream) = probe(&socket).await? {
        return Ok(Some(stream));
    }

    // No handles back to the invoking terminal or a caller's output pipes.
    let errors = tempfile::tempfile()?;
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("serve")
        .env("JOBCTL_HOME", std::path::absolute(home)?)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(errors.try_clone()?);
    // SAFETY: setsid is async-signal-safe. No allocation or locks before exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().context("starting jobctl daemon")?;
    loop {
        if let Some(stream) = probe(&socket).await? {
            // A long-lived dashboard may outlive a manually stopped daemon.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(Some(stream));
        }
        if child.try_wait()?.is_some() {
            let mut buf = [0; 2048];
            let len = errors.read_at(&mut buf, 0)?;
            let message = String::from_utf8_lossy(&buf[..len]);
            bail!(
                "daemon startup failed. {}",
                message.trim().trim_start_matches("error: ")
            );
        }
        sleep(Duration::from_millis(20)).await;
    }
}
