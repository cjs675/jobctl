use anyhow::{Result, ensure};
use rusqlite::{
    Connection,
    backup::{Backup, StepResult},
};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::Path,
};

// The daemon holds jobctl.lock across both this snapshot and the migration.
pub(super) fn snapshot(source: &Connection, home: &Path, version: i64) -> Result<()> {
    let dir = home.join("backups");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)?;
    let meta = dir.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "backups must be a private directory (mode 700)"
    );

    // SQLite's backup API includes committed pages still in the WAL. Publish a
    // single database file only after SQLite closes and the file is synced.
    let temp = tempfile::NamedTempFile::new_in(&dir)?;
    let mut dest = Connection::open(temp.path())?;
    ensure!(
        Backup::new(source, &mut dest)?.step(-1)? == StepResult::Done,
        "database busy during backup"
    );
    let journal: String = dest.query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))?;
    let schema: i64 = dest.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let check: String = dest.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    ensure!(
        journal == "delete" && schema == version && check == "ok",
        "backup verification failed"
    );
    let suffix: String = dest.query_row(
        "SELECT strftime('%Y%m%dT%H%M%SZ','now') || '-' || lower(hex(randomblob(6)))",
        [],
        |row| row.get(0),
    )?;
    dest.close().map_err(|(_, err)| err)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(dir.join(format!("jobctl-v{version}-{suffix}.db")))?;
    fs::File::open(&dir)?.sync_all()?;
    fs::File::open(if home.as_os_str().is_empty() {
        Path::new(".")
    } else {
        home
    })?
    .sync_all()?;
    Ok(())
}
