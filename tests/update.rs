use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn check(mut cmd: Command, args: &[&str]) -> Value {
    let out = cmd.arg("--json").args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn update_checks_stable_versions_without_starting_the_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    script(&h.join("curl"), r#"cat "$JOBCTL_HOME/release""#);
    let cli = |tag: &str| {
        fs::write(
            h.join("release"),
            format!(r#"{{"tag_name":"{tag}","draft":false,"prerelease":false}}"#),
        )
        .unwrap();
        let mut c = Command::new(env!("CARGO_BIN_EXE_jobctl"));
        c.env("JOBCTL_HOME", h)
            .env("PATH", format!("{}:/usr/bin:/bin", h.display()));
        c
    };
    let status = check(cli("v99.10.0"), &["update"]);
    assert_eq!(status["available"], true);
    assert_eq!(status["latest"], "99.10.0");
    assert_eq!(status["homebrew"], false);
    assert_eq!(
        check(cli("v0.3.0"), &["update", "--check"])["available"],
        false
    );
    for tag in ["v1.0.0-beta.1", "invalid", "v1.0.0;exit"] {
        assert!(!cli(tag).arg("update").output().unwrap().status.success());
    }
    let out = cli("v99.0.0")
        .args(["update", "--install"])
        .output()
        .unwrap();
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("Homebrew"));
    assert!(!h.join("jobctl.db").exists());
}

#[test]
fn installs_only_a_matching_new_release_from_the_owning_tap() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    fs::set_permissions(h, fs::Permissions::from_mode(0o700)).unwrap();
    let keg = h.join("Cellar/jobctl").join(env!("CARGO_PKG_VERSION"));
    fs::create_dir_all(keg.join("bin")).unwrap();
    fs::create_dir_all(h.join("bin")).unwrap();
    let binary = keg.join("bin/jobctl");
    fs::copy(env!("CARGO_BIN_EXE_jobctl"), &binary).unwrap();
    let receipt = keg.join("INSTALL_RECEIPT.json");
    fs::write(&receipt, r#"{"source":{"tap":"wrong/tap"}}"#).unwrap();
    script(
        &h.join("bin/curl"),
        r#"echo '{"tag_name":"v99.0.0","draft":false,"prerelease":false}'"#,
    );
    script(
        &h.join("bin/brew"),
        r#"
echo "$*" >> "$JOBCTL_HOME/commands"
case "$1" in
  update) ;;
  info) linked=old
        if test -f "$JOBCTL_HOME/result"; then linked=$FORMULA; fi
        printf '{"formulae":[{"full_name":"cjs675/tap/jobctl","linked_keg":"%s","versions":{"stable":"%s"},"pinned":false}]}' "$linked" "$FORMULA" ;;
  upgrade) test ! -e "$JOBCTL_HOME/jobctl.sock"; echo upgraded > "$JOBCTL_HOME/result" ;;
  *) exit 1 ;;
esac"#,
    );
    let cli = || {
        let mut c = Command::new(&binary);
        c.env("JOBCTL_HOME", h)
            .env("PATH", format!("{}/bin:/usr/bin:/bin", h.display()))
            .env("FORMULA", "99.0.0");
        c
    };
    let install = ["update", "--install"];
    assert!(!cli().args(install).output().unwrap().status.success());
    assert!(!h.join("commands").exists());
    fs::write(&receipt, r#"{"source":{"tap":"cjs675/tap"}}"#).unwrap();
    assert_eq!(check(cli(), &["update"])["homebrew"], true);
    assert_eq!(check(cli(), &["update", "--auto", "on"])["auto"], true);
    assert_eq!(check(cli(), &["update"])["auto"], true);
    assert_eq!(check(cli(), &["update", "--auto", "off"])["auto"], false);
    assert_eq!(check(cli(), &["update"])["auto"], false);
    assert!(!h.join("commands").exists());
    assert!(
        !cli()
            .env("FORMULA", "0.1.0")
            .args(install)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!h.join("result").exists());
    // A turn can start after the release check. The final idle-only stop must succeed.
    let socket = h.join("jobctl.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let busy = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut stream, _) = listener.accept().unwrap();
        let mut size = [0; 4];
        stream.read_exact(&mut size).unwrap();
        let mut data = vec![0; u32::from_be_bytes(size) as usize];
        stream.read_exact(&mut data).unwrap();
        let req: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(req["command"]["daemon"]["action"], "stop");
        let msg = br#"{"Err":"workers are active"}"#;
        stream.write_all(&(msg.len() as u32).to_be_bytes()).unwrap();
        stream.write_all(msg).unwrap();
    });
    let out = cli().args(install).output().unwrap();
    assert!(
        !out.status.success()
            && String::from_utf8_lossy(&out.stderr).contains("workers are active")
    );
    busy.join().unwrap();
    fs::remove_file(socket).unwrap();
    assert!(
        !fs::read_to_string(h.join("commands"))
            .unwrap()
            .contains("upgrade")
    );
    assert_eq!(check(cli(), &["daemon", "start"])["status"], "running");
    let installed = check(cli(), &install);
    assert_eq!(installed["installed"], true);
    assert_eq!(check(cli(), &["daemon", "status"])["status"], "stopped");
    assert!(
        fs::read_to_string(h.join("commands"))
            .unwrap()
            .contains("upgrade cjs675/tap/jobctl\ninfo ")
    );
    assert!(h.join("result").exists());
}
