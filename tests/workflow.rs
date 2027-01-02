use serde_json::Value;
use std::{
    path::Path,
    process::{Child, Command},
    thread::sleep,
    time::Duration,
};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn cli(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_jobctl"));
    c.env("JOBCTL_HOME", home)
        .env_remove("JOBCTL_MAX_WORKERS")
        .env_remove("JOBCTL_MAX_QUEUE")
        .env_remove("JOBCTL_TIMEOUT")
        .env_remove("JOBCTL_BACKEND_LIMITS")
        .env_remove("JOBCTL_STALL_AFTER");
    c
}

fn start(home: &Path) -> Server {
    start_with(home, &[])
}

fn start_with(home: &Path, args: &[&str]) -> Server {
    let mut cmd = cli(home);
    if home.join("opencode").exists() {
        cmd.env("PATH", format!("{}:/usr/bin:/bin", home.display()));
    }
    let mut server = Server(cmd.arg("serve").args(args).spawn().unwrap());
    for _ in 0..150 {
        assert!(server.0.try_wait().unwrap().is_none(), "daemon exited");
        // A killed server can leave a stale socket. Probing with an auto-starting
        // command could launch a second daemon without this test's worker limits.
        let probe = cli(home)
            .args(["--no-start", "daemon", "status"])
            .output()
            .unwrap();
        if probe.status.success()
            && let Ok(status) = serde_json::from_slice::<Value>(&probe.stdout)
            && status["pid"] == server.0.id()
        {
            return server;
        }
        sleep(Duration::from_millis(20));
    }
    panic!("daemon never started")
}

fn run(home: &Path, args: &[&str]) -> Value {
    let out = cli(home).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn home() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    std::fs::set_permissions(
        h,
        <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700),
    )
    .unwrap();
    dir
}

#[test]
fn handoff_survives_worker_and_daemon_exit() {
    let dir = home();
    let h = dir.path();
    let s = start(h);
    let call = |args: &[&str]| run(h, args);
    let a = call(&["assign", "lighter", "a", "Fix cache"]);
    assert_eq!(a["task_id"], 1);
    assert_eq!(call(&["--as", "a", "inbox"])[0]["kind"], "assigned");
    assert!(
        !cli(h)
            .args(["--as", "b", "start", "1"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let started = call(&["--as", "a", "start", "1"]);
    call(&["ack", &started["event_id"].to_string()]);
    call(&["--as", "a", "ask", "1", "Which cache?"]);
    assert_eq!(call(&["inbox"])[0]["kind"], "question");
    call(&["answer", "1", "The wallet cache"]);
    std::fs::write(
        h.join("report.md"),
        "# Result\nFixed invalidation for wallets.",
    )
    .unwrap();
    let submit = || {
        cli(h)
            .current_dir(h)
            .args(["--as", "a", "submit", "1", "Fixed", "--report", "report.md"])
            .output()
            .unwrap()
    };
    assert!(submit().status.success());
    assert!(!submit().status.success());
    std::fs::remove_file(h.join("report.md")).unwrap();
    drop(s);
    let _s = start(h);
    let hits = call(&["recall", "lighter", "invalidation"]);
    assert_eq!(hits[0]["task_id"], 1);
    assert_eq!(
        call(&["recall", "other", "invalidation"]),
        serde_json::json!([])
    );
    let inbox = call(&["inbox"]);
    let id = inbox.as_array().unwrap().last().unwrap()["event_id"].to_string();
    assert_eq!(inbox.as_array().unwrap().len(), 2);
    assert!(
        call(&["read", &id])["body"]
            .as_str()
            .unwrap()
            .contains("wallets")
    );
    call(&["ack", &id]);
    assert_eq!(call(&["inbox"]).as_array().unwrap().len(), 1);
    call(&["approve", "1", "Verified"]);
    assert_eq!(call(&["board"])[0]["state"], "approved");
}

#[test]
fn waiting_inbox_ignores_other_workers() {
    let dir = home();
    let h = dir.path();
    let _s = start(h);
    let mut waiter = cli(h)
        .args(["--as", "a", "inbox", "--wait", "5"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    sleep(Duration::from_millis(100));
    run(h, &["assign", "demo", "b", "Other work"]);
    sleep(Duration::from_millis(100));
    assert!(waiter.try_wait().unwrap().is_none());
    run(h, &["assign", "demo", "a", "My work"]);
    let out = waiter.wait_with_output().unwrap();
    assert!(out.status.success());
    let messages: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(messages[0]["task_id"], 2);
    assert_eq!(messages.as_array().unwrap().len(), 1);
}

#[test]
fn competing_submissions_and_failed_transitions_leave_consistent_history() {
    let dir = home();
    let h = dir.path();
    let _s = start(h);
    run(h, &["assign", "demo", "a", "Test atomicity"]);
    run(h, &["--as", "a", "start", "1"]);
    assert!(
        !cli(h)
            .args(["--as", "a", "ask", "1", " "])
            .output()
            .unwrap()
            .status
            .success()
    );
    let submit = || {
        cli(h)
            .args(["--as", "a", "submit", "1", "First try"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let (mut first, mut second) = (submit(), submit());
    assert_ne!(
        first.wait().unwrap().success(),
        second.wait().unwrap().success()
    );
    assert_eq!(run(h, &["history", "1"]).as_array().unwrap().len(), 3);
    assert!(
        !cli(h)
            .args(["--as", "a", "ack", "3"])
            .output()
            .unwrap()
            .status
            .success()
    );
    run(h, &["revise", "1", "Add evidence"]);
    run(h, &["--as", "a", "submit", "1", "Revised"]);
    assert_eq!(run(h, &["history", "1"])[4]["kind"], "submitted");
}

#[test]
fn single_daemon_and_empty_inbox_timeout() {
    let dir = home();
    let h = dir.path();
    let _s = start(h);
    let mut duplicate = Server(
        cli(h)
            .arg("serve")
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    for _ in 0..100 {
        if duplicate.0.try_wait().unwrap().is_some() {
            break;
        }
        sleep(Duration::from_millis(20));
    }
    assert!(
        !duplicate
            .0
            .try_wait()
            .unwrap()
            .expect("second daemon started")
            .success()
    );
    let before = std::time::Instant::now();
    assert_eq!(run(h, &["inbox", "--wait", "1"]), serde_json::json!([]));
    assert!(before.elapsed() >= Duration::from_millis(950));
}

#[test]
fn specs_are_copied_and_empty_assignments_roll_back() {
    let dir = home();
    let h = dir.path();
    let _s = start(h);
    assert!(
        !cli(h)
            .args(["assign", "demo", "a", " "])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(run(h, &["board"]), serde_json::json!([]));
    let spec = h.join("spec.md");
    std::fs::write(&spec, "Investigate the zero-balance issue in wallet.rs").unwrap();
    run(
        h,
        &[
            "assign",
            "demo",
            "a",
            "Wallet audit",
            "--spec",
            spec.to_str().unwrap(),
        ],
    );
    std::fs::write(&spec, "Replaced").unwrap();
    assert_eq!(
        run(h, &["recall", "demo", "zero-balance wallet.rs"])[0]["event_id"],
        1
    );
    assert!(
        run(h, &["read", "1"])["body"]
            .as_str()
            .unwrap()
            .contains("Investigate")
    );
}

fn fixture(home: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let fake = home.join("opencode");
    std::fs::write(&fake, include_str!("fake_opencode.py")).unwrap();
    std::fs::set_permissions(fake, std::fs::Permissions::from_mode(0o700)).unwrap();
    for args in [
        vec!["init", "-b", "main", "repo"],
        vec![
            "-C",
            "repo",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "--allow-empty",
            "-m",
            "base",
        ],
    ] {
        assert!(
            Command::new("git")
                .current_dir(home)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
}

fn dispatch(h: &Path, id: &str, title: &str) -> std::path::PathBuf {
    run(h, &["assign", "demo", &format!("worker-{id}"), title]);
    let reply = run(
        h,
        &[
            "dispatch",
            id,
            "--repo",
            h.join("repo").to_str().unwrap(),
            "--model",
            "test/tiny",
        ],
    );
    reply["worktree"].as_str().unwrap().into()
}

fn wait_phase(h: &Path, id: &str, phase: &str) {
    for _ in 0..150 {
        if run(h, &["runs", id])[0]["phase"] == phase {
            return;
        }
        sleep(Duration::from_millis(50));
    }
    panic!("expected {phase}, history {}", run(h, &["history", id]));
}

#[test]
fn parallel_dispatch_routes_questions_and_failures() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start(h);
    let a = dispatch(h, "1", "Ask first");
    let b = dispatch(h, "2", "Fail");
    assert_ne!(a, b);
    wait_phase(h, "1", "blocked");
    wait_phase(h, "2", "failed");
    assert_eq!(run(h, &["history", "2"])[2]["kind"], "failed");
    assert!(
        !cli(h)
            .args(["dispatch", "1", "--repo", h.join("repo").to_str().unwrap()])
            .output()
            .unwrap()
            .status
            .success()
    );
    run(h, &["answer", "1", "blue"]);
    wait_phase(h, "1", "submitted");
    run(h, &["revise", "1", "Add tests"]);
    wait_phase(h, "1", "submitted");
    let prompts = std::fs::read_to_string(a.join(".prompts")).unwrap();
    assert_eq!(prompts.lines().count(), 3);
    assert!(prompts.contains("blue") && prompts.contains("Add tests"));
    let history = run(h, &["history", "1"]);
    assert_eq!(history[6]["preview"], "Completed fixture");
    let live = run(h, &["live", "--json"]);
    let calls: Vec<_> = live["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "call" && e["task_id"] == 1)
        .collect();
    assert_eq!(calls.len(), 3);
    assert!(
        calls
            .iter()
            .all(|c| c["backend"] == "opencode" && c["event_id"].is_null())
    );
    assert_eq!(live["events"][0]["kind"], "submitted");
    assert_eq!(live["events"][1]["kind"], "call");
    assert_eq!(live["events"][2]["kind"], "revision");
    assert_eq!(live["tasks"][0]["phase"], "failed");
    assert!(!live.to_string().contains("Completed fixture"));
    assert_eq!(
        run(h, &["recall", "demo", "private"]),
        serde_json::json!([])
    );
    run(h, &["approve", "1", "Reviewed"]);
    assert!(!h.join("repo/.prompts").exists());
}

#[test]
fn opencode_wait_and_fallback_never_resend_prompts() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start(h);
    for (id, title) in [("1", "Wait"), ("2", "Legacy Wait")] {
        let tree = dispatch(h, id, title);
        for _ in 0..100 {
            if tree.join(".waiting").exists() {
                break;
            }
            sleep(Duration::from_millis(30));
        }
        assert!(tree.join(".waiting").exists(), "expected a session wait");
        assert_eq!(run(h, &["runs", id])[0]["phase"], "watching");
        std::fs::write(tree.join(".finish"), "").unwrap();
        wait_phase(h, id, "submitted");
        assert_eq!(
            std::fs::read_to_string(tree.join(".prompts"))
                .unwrap()
                .lines()
                .count(),
            1
        );
    }
}

#[test]
fn restart_supervises_all_active_turns_before_filling_slots() {
    for limit in ["2", "1"] {
        let dir = home();
        let h = dir.path();
        cli_fixture(h);
        let server = start_with(h, &["--max-workers", "2"]);
        let first = dispatch(h, "1", "Wait");
        let second = dispatch(h, "2", "Wait");
        wait_phase(h, "1", "watching");
        wait_phase(h, "2", "watching");
        let queued = launch(h, "codex", "Complete");
        drop(server);

        let _server = start_with(
            h,
            &["--max-workers", limit, "--backend-limit", "opencode=1"],
        );
        assert_eq!(run(h, &["runs", &queued])[0]["phase"], "queued");
        run(h, &["cancel", "2"]);
        wait_phase(h, "2", "cancelled");
        assert!(second.join(".interrupted").exists());
        assert_eq!(run(h, &["runs", "1"])[0]["phase"], "watching");
        if limit == "1" {
            assert_eq!(run(h, &["runs", &queued])[0]["phase"], "queued");
        } else {
            wait_phase(h, &queued, "submitted");
        }
        std::fs::write(first.join(".finish"), "").unwrap();
        wait_phase(h, "1", "submitted");
        wait_phase(h, &queued, "submitted");
    }
}

#[test]
fn restart_watches_without_resending() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let server = start(h);
    let tree = dispatch(h, "1", "Wait");
    wait_phase(h, "1", "watching");
    assert!(failure(h, &["daemon", "stop"]).contains("workers are active"));
    assert_eq!(run(h, &["daemon", "status"])["status"], "running");
    drop(server);
    std::fs::write(tree.join(".finish"), "").unwrap();
    let _restarted = start(h);
    wait_phase(h, "1", "submitted");
    assert_eq!(
        std::fs::read_to_string(tree.join(".prompts"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert_eq!(run(h, &["inbox"])[0]["kind"], "submitted");
}

fn failure(h: &Path, args: &[&str]) -> String {
    let output = cli(h).current_dir(h).args(args).output().unwrap();
    assert!(!output.status.success(), "{args:?} unexpectedly succeeded");
    assert!(output.stdout.is_empty(), "errors belong on stderr");
    let error = String::from_utf8(output.stderr).unwrap();
    assert_eq!(error.lines().count(), 1, "{error}");
    assert!(error.starts_with("error: "), "{error}");
    assert!(
        !error.contains("os error") && !error.contains("Query returned"),
        "{error}"
    );
    error
}

#[test]
fn cli_errors_identify_the_bad_input() {
    let dir = home();
    let h = dir.path();
    let dispatch = |path: &str| failure(h, &["dispatch", "1", "--repo", path]);
    let missing = dispatch("ligther");
    assert!(missing.contains("ligther") && missing.contains("--repo"));
    std::fs::write(h.join("notes"), "").unwrap();
    assert!(dispatch("notes").contains("directory"));
    assert!(dispatch(".").contains("Git"));
    assert!(failure(h, &["--no-start", "board"]).contains("jobctl serve"));
    let spec = failure(
        h,
        &["assign", "proj", "agent", "demo", "--spec", "missing.md"],
    );
    assert!(spec.contains("missing.md") && spec.contains("--spec"));
    let report = failure(h, &["submit", "1", "done", "--report", "missing.md"]);
    assert!(report.contains("missing.md") && report.contains("--report"));
}

#[test]
fn dispatch_errors_offer_recovery_without_changing_tasks() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start(h);
    let missing = failure(h, &["dispatch", "42", "--repo", "repo"]);
    assert!(missing.contains("42") && missing.contains("jobctl board"));
    run(h, &["assign", "demo", "worker", "test"]);
    let denied = failure(h, &["--as", "other", "dispatch", "1", "--repo", "repo"]);
    assert!(denied.contains("codex") && denied.contains("1"));
    run(h, &["--as", "worker", "start", "1"]);
    run(h, &["--as", "worker", "submit", "1", "done"]);
    let err = failure(h, &["dispatch", "1", "--repo", "repo"]);
    assert!(
        err.contains("task 1")
            && err.contains("submitted")
            && err.contains("assigned")
            && err.contains("jobctl board"),
        "{err}"
    );
    let wrong = failure(h, &["--as", "worker", "start", "1"]);
    assert!(wrong.contains("task 1") && wrong.contains("submitted"));
    assert!(failure(h, &["ack", "73"]).contains("event 73"));
    assert_eq!(run(h, &["runs"]), serde_json::json!([]));
    assert_eq!(run(h, &["history", "1"]).as_array().unwrap().len(), 3);
}

#[test]
fn noninteractive_commands_keep_json_and_never_open_the_dashboard() {
    let dir = home();
    let h = dir.path();
    let _server = start(h);
    run(h, &["assign", "demo", "worker", "Terminal test"]);
    let board = run(h, &["board"]);
    assert_eq!(run(h, &[]), board);
    assert_eq!(run(h, &["board", "--json"]), board);
    assert!(failure(h, &["ui"]).contains("interactive terminal"));
}

#[test]
fn theme_selection_is_local_persistent_and_validated() {
    let dir = home();
    let h = dir.path();
    let initial = run(h, &["theme"]);
    assert_eq!(initial["theme"], "Crimson");
    let names = initial["available"].as_array().unwrap();
    assert!(names.contains(&serde_json::json!("Atelier")));
    assert!(names.contains(&serde_json::json!("Terminal")));
    assert_eq!(run(h, &["theme", "tokyo-night"])["theme"], "Tokyo Night");
    assert!(failure(h, &["theme", "unknown"]).contains("jobctl theme"));
    assert_eq!(run(h, &["theme", "--json"])["theme"], "Tokyo Night");
    let mint = run(h, &["theme", "Mint"]);
    assert_eq!(mint["theme"], "Mint");
    assert_eq!(mint["available"], initial["available"]);
    assert_eq!(run(h, &["theme", "--json"])["theme"], "Mint");
    assert!(!h.join("jobctl.db").exists());
}

const CLI_WORKERS: [&str; 8] = [
    "codex", "agy", "claude", "hermes", "amp", "pi", "omp", "copilot",
];

fn cli_fixture(h: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fixture(h);
    for backend in CLI_WORKERS {
        let fake = h.join(backend);
        std::fs::write(&fake, include_str!("fake_worker.py")).unwrap();
        std::fs::set_permissions(fake, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

fn launch(h: &Path, backend: &str, title: &str) -> String {
    let id = run(h, &["assign", "demo", "worker", title])["task_id"].to_string();
    let job = run(
        h,
        &[
            "dispatch",
            &id,
            "--backend",
            backend,
            "--model",
            "tiny",
            "--repo",
            h.join("repo").to_str().unwrap(),
        ],
    );
    assert_eq!(job["backend"], backend);
    id
}

#[test]
fn cli_workers_resume_exact_sessions_across_restarts() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let server = start(h);
    let jobs = CLI_WORKERS.map(|backend| (backend, launch(h, backend, "Ask first")));
    for (_, id) in &jobs {
        wait_phase(h, id, "blocked");
    }
    drop(server);
    let _server = start(h);
    for (backend, id) in jobs {
        let status = run(h, &["runs", &id]);
        assert_eq!(status[0]["backend"], backend);
        let expected = match backend {
            "amp" => "T-0199a213-81c0-7800-8aa1-bbab2a035a53",
            "hermes" => "20261230_120000_a1b2c3",
            _ => "0199a213-81c0-7800-8aa1-bbab2a035a53",
        };
        assert_eq!(status[0]["session"], expected);
        run(h, &["answer", &id, "blue"]);
        wait_phase(h, &id, "submitted");
        run(h, &["revise", &id, "Add tests"]);
        wait_phase(h, &id, "submitted");
        let tree = Path::new(status[0]["worktree"].as_str().unwrap());
        let prompts = std::fs::read_to_string(tree.join(".prompts")).unwrap();
        assert_eq!(prompts.lines().count(), 3);
        assert!(prompts.contains("blue") && prompts.contains("Add tests"));
        assert_eq!(
            run(h, &["history", &id])[6]["preview"],
            format!("Completed {backend}")
        );
        run(h, &["approve", &id, "Reviewed"]);
    }
    assert_eq!(
        run(h, &["recall", "demo", "private"]),
        serde_json::json!([])
    );
}

#[test]
fn copilot_broad_permissions_require_explicit_daemon_opt_in() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let server = start_with(h, &["--copilot-allow-all-tools-and-paths"]);
    let doctor = || run(h, &["doctor", "--repo", h.join("repo").to_str().unwrap()]);
    assert_eq!(doctor()["copilot_allow_all_tools_and_paths"], true);
    let id = launch(h, "copilot", "Trusted daemon");
    wait_phase(h, &id, "submitted");
    drop(server);
    let _server = start(h);
    assert_eq!(doctor()["copilot_allow_all_tools_and_paths"], false);
    run(h, &["revise", &id, "Normal permissions"]);
    wait_phase(h, &id, "submitted");
}

#[test]
fn copilot_requires_a_confirmed_session_on_resume() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start(h);
    for (message, phase) in [
        ("Conflicting resume", "failed"),
        ("Unverified resume", "failed"),
        ("Verified resume", "submitted"),
    ] {
        let id = launch(h, "copilot", "Ask first");
        wait_phase(h, &id, "blocked");
        let session = run(h, &["inspect", &id])["session"].clone();
        run(h, &["answer", &id, message]);
        wait_phase(h, &id, phase);
        assert_eq!(run(h, &["inspect", &id])["session"], session);
        assert_eq!(run(h, &["history", &id])[4]["kind"], phase);
    }
}

#[test]
fn cli_workers_require_a_complete_successful_turn() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start(h);
    for backend in ["claude", "amp", "agy", "pi", "omp", "copilot"] {
        let id = launch(h, backend, "Wrong directory");
        wait_phase(h, &id, "failed");
        assert!(
            run(h, &["history", &id])[2]["preview"]
                .as_str()
                .unwrap()
                .contains(&format!("incorrect {backend} session worktree"))
        );
    }
    for backend in CLI_WORKERS {
        for title in [
            "Malformed",
            "Incomplete",
            "Fail",
            "Wrong session",
            "Exit error",
        ] {
            let id = launch(h, backend, title);
            wait_phase(h, &id, "failed");
            let history = run(h, &["history", &id]);
            assert_eq!(history[2]["kind"], "failed");
            assert!(!history[2]["preview"].as_str().unwrap().contains("private"));
        }
    }
}

#[test]
fn pi_workers_reject_partial_and_aborted_replies() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start(h);
    for (backend, title) in [
        ("pi", "Retry pending"),
        ("pi", "Unsettled"),
        ("pi", "Aborted"),
        ("omp", "Paused"),
        ("omp", "Truncated"),
        ("omp", "Tool only"),
    ] {
        let id = launch(h, backend, title);
        wait_phase(h, &id, "failed");
        assert_eq!(run(h, &["board"])[0]["state"], "blocked");
    }
    assert_eq!(
        run(h, &["recall", "demo", "private"]),
        serde_json::json!([])
    );
}

#[test]
fn schema_upgrade_keeps_existing_opencode_sessions() {
    let dir = home();
    let h = dir.path();
    let db = rusqlite::Connection::open(h.join("jobctl.db")).unwrap();
    db.execute_batch(include_str!("../migrations/001.sql"))
        .unwrap();
    db.execute_batch(include_str!("../migrations/002.sql"))
        .unwrap();
    db.execute_batch("INSERT INTO tasks VALUES (1,'demo','lead','worker','Audit','submitted');
      INSERT INTO events(task_id,kind,sender,recipient,body) VALUES(1,'assigned','lead','worker','Audit');
      INSERT INTO runs(task_id,repo,base,branch,worktree,model,session,prompt_id,input_event,phase)
      VALUES(1,'repo','sha','branch','worktree','provider/model','ses_existing','msg_one',1,'submitted');").unwrap();
    drop(db);
    let _server = start(h);
    let jobs = run(h, &["runs"]);
    assert_eq!(jobs[0]["backend"], "opencode");
    assert_eq!(jobs[0]["session"], "ses_existing");
    assert_eq!(run(h, &["events"])[0]["kind"], "task.assigned");
    assert_eq!(jobs[0]["phase"], "submitted");
    assert_eq!(run(h, &["history", "1"])[0]["preview"], "Audit");
}

#[test]
fn lost_cli_stream_is_reported_without_replaying_the_turn() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let server = start(h);
    let id = launch(h, "codex", "Initial task");
    wait_phase(h, &id, "submitted");
    let tree = Path::new(run(h, &["runs", &id])[0]["worktree"].as_str().unwrap()).to_owned();
    drop(server);
    // Simulate the persisted state when a daemon stops after seeing the thread ID.
    let db = rusqlite::Connection::open(h.join("jobctl.db")).unwrap();
    db.execute_batch("UPDATE runs SET phase='watching'; UPDATE tasks SET state='running';")
        .unwrap();
    drop(db);
    let _server = start(h);
    wait_phase(h, &id, "failed");
    let history = run(h, &["history", &id]);
    assert!(
        history[3]["preview"]
            .as_str()
            .unwrap()
            .contains("lost the CLI stream")
    );
    assert_eq!(
        std::fs::read_to_string(tree.join(".prompts"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert_eq!(run(h, &["board"])[0]["state"], "blocked");
}

#[test]
fn schema_upgrade_preserves_cli_routes_and_constraints() {
    let dir = home();
    let h = dir.path();
    let db = rusqlite::Connection::open(h.join("jobctl.db")).unwrap();
    for migration in [
        include_str!("../migrations/001.sql"),
        include_str!("../migrations/002.sql"),
        include_str!("../migrations/003.sql"),
    ] {
        db.execute_batch(migration).unwrap();
    }
    for (id, backend) in [(1, "codex"), (2, "agy")] {
        db.execute(
            "INSERT INTO tasks VALUES (?,'demo','lead','worker','Review','blocked')",
            [id],
        )
        .unwrap();
        db.execute("INSERT INTO events(task_id,kind,sender,recipient,body) VALUES(?,'assigned','lead','worker','Review')", [id]).unwrap();
        db.execute("INSERT INTO runs(task_id,repo,base,branch,worktree,model,session,prompt_id,input_event,phase,updated_at,backend)
            VALUES(?1,'repo','sha','branch','tree-'||?1,'tiny','session-'||?1,'msg-'||?1,?1,'blocked',123,?2)",
            rusqlite::params![id, backend]).unwrap();
    }
    drop(db);
    let _server = start(h);
    for (id, backend) in [("1", "codex"), ("2", "agy")] {
        let rows = run(h, &["runs", id]);
        let row = &rows[0];
        assert_eq!(row["backend"], backend);
        assert_eq!(row["session"], format!("session-{id}"));
        assert_eq!(row["phase"], "blocked");
        assert_eq!(row["model"], "tiny");
        assert_eq!(row["updated_at"], 123);
    }
    let db = rusqlite::Connection::open(h.join("jobctl.db")).unwrap();
    assert!(db.execute("UPDATE runs SET backend='unknown'", []).is_err());
    assert!(
        db.execute("UPDATE runs SET worktree='duplicate'", [])
            .is_err()
    );
}

fn dashboard_request(h: &Path, req: Value) -> Result<Value, String> {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixStream,
    };
    let mut sock = UnixStream::connect(h.join("jobctl.sock")).unwrap();
    let data = serde_json::to_vec(&req).unwrap();
    sock.write_all(&(data.len() as u32).to_be_bytes()).unwrap();
    sock.write_all(&data).unwrap();
    let mut len = [0; 4];
    sock.read_exact(&mut len).unwrap();
    let mut buf = vec![0; u32::from_be_bytes(len) as usize];
    sock.read_exact(&mut buf).unwrap();
    serde_json::from_slice::<Result<Value, String>>(&buf).unwrap()
}

#[test]
fn board_refresh_skips_unchanged_projects_and_appends_history() {
    use serde_json::json;
    let dir = home();
    let h = dir.path();
    let _server = start(h);
    run(h, &["assign", "demo", "worker", "first"]);
    let call =
        |command: Value| dashboard_request(h, json!({"actor":"codex","command":command})).unwrap();
    let view = |since: Value| {
        call(json!({"workspace":{"tab":0,"scope":{"project":"demo"},"since":since}}))
    };
    let first = view(Value::Null);
    assert_eq!(first["rows"][0]["state"], "assigned");
    run(h, &["assign", "elsewhere", "worker", "second"]);
    let quiet = view(first["cursor"].clone());
    assert!(quiet["rows"].is_null());
    assert_eq!(quiet["groups"].as_array().unwrap().len(), 2);
    run(h, &["--as", "worker", "start", "1"]);
    let latest = view(first["cursor"].clone());
    assert_eq!(latest["rows"][0]["state"], "running");
    let tail = call(json!({"history":{"task":1,"after":1}}));
    assert_eq!(tail.as_array().unwrap().len(), 1);
    assert_eq!(tail[0]["event_id"], 3);
    assert_eq!(run(h, &["history", "1"]).as_array().unwrap().len(), 2);
}

#[test]
fn launch_is_atomic_and_routes_the_spec_to_a_worktree() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start(h);
    let repo = h.join("repo").canonicalize().unwrap();
    let base = Command::new("git")
        .current_dir(&repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap()
        .stdout;
    let send = |model: &str| {
        let req = serde_json::json!({
            "actor":"codex",
            "command":{"launch":{
                "assignment":{"project":"sample","worker":"a","title":"Check storage","spec":"Verify cache"},
                "options":{"repo":repo,"base":String::from_utf8_lossy(&base).trim(),"backend":"pi","model":model}
            }}
        });
        dashboard_request(h, req)
    };
    assert!(send("-bad").unwrap_err().contains("invalid worker model"));
    assert_eq!(run(h, &["board"]), serde_json::json!([]));
    assert_eq!(run(h, &["runs"]), serde_json::json!([]));
    assert_eq!(run(h, &["--as", "a", "inbox"]), serde_json::json!([]));
    let queued = send("tiny").unwrap();
    assert_eq!(queued["task_id"], 1);
    wait_phase(h, "1", "submitted");
    let tree = Path::new(queued["worktree"].as_str().unwrap());
    assert_ne!(tree, repo);
    assert!(tree.join(".git").is_file());
    assert!(
        std::fs::read_to_string(tree.join(".prompts"))
            .unwrap()
            .contains("Verify cache")
    );
    assert_eq!(run(h, &["runs", "1"])[0]["backend"], "pi");
    assert_eq!(run(h, &["history", "1"])[1]["kind"], "dispatched");
}

#[test]
fn dashboard_decisions_resume_only_the_reviewed_event() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start(h);
    let id = launch(h, "codex", "Ask first");
    wait_phase(h, &id, "blocked");
    let status = run(h, &["runs", &id]);
    let tree = Path::new(status[0]["worktree"].as_str().unwrap());
    let latest = || {
        run(h, &["history", &id])
            .as_array()
            .unwrap()
            .last()
            .unwrap()["event_id"]
            .as_i64()
            .unwrap()
    };
    let respond = |actor: &str, event: i64, action: &str, message: &str| {
        dashboard_request(
            h,
            serde_json::json!({
                "actor":actor, "command":{"respond":{"event":event,"action":action,"message":message}}
            }),
        )
    };
    let question = latest();
    assert!(respond("worker", question, "answer", "no").is_err());
    assert!(respond("codex", question, "approve", "no").is_err());
    assert!(respond("codex", question, "answer", " ").is_err());
    assert_eq!(run(h, &["inbox"])[0]["event_id"], question);
    respond("codex", question, "answer", "Blue").unwrap();
    wait_phase(h, &id, "submitted");
    let first = latest();
    assert_eq!(run(h, &["inbox"]).as_array().unwrap().len(), 1);
    respond("codex", first, "revise", "More tests").unwrap();
    wait_phase(h, &id, "submitted");
    let second = latest();
    assert_ne!(first, second);
    // A second dashboard is still displaying the previous submission.
    assert!(respond("codex", first, "approve", "stale").is_err());
    assert_eq!(run(h, &["inbox"])[0]["event_id"], second);
    respond("codex", second, "approve", "Looks good").unwrap();
    assert!(respond("codex", second, "approve", "duplicate").is_err());
    assert_eq!(run(h, &["inbox"]), serde_json::json!([]));
    assert_eq!(run(h, &["board"])[0]["state"], "approved");
    assert_eq!(
        run(h, &["read", &latest().to_string()])["body"],
        "Looks good"
    );
    assert_eq!(
        std::fs::read_to_string(tree.join(".prompts"))
            .unwrap()
            .lines()
            .count(),
        3
    );
}

#[test]
fn live_is_read_only_and_omits_message_bodies() {
    let dir = home();
    let h = dir.path();
    let _server = start(h);
    let call = |args: &[&str]| run(h, args);
    assert_eq!(call(&["live"]), serde_json::json!({"tasks":[],"events":[]}));
    call(&["assign", "one", "worker", "plan"]);
    call(&["--as", "worker", "start", "1"]);
    call(&["--as", "worker", "submit", "1", "private report"]);
    call(&["--as", "another", "assign", "two", "helper", "audit"]);
    let before = call(&["inbox"]);
    let snapshot = call(&["live"]);
    assert_eq!(snapshot["tasks"][0]["lead"], "another");
    assert_eq!(snapshot["tasks"][1]["state"], "submitted");
    assert_eq!(snapshot["events"][1]["kind"], "submitted");
    assert!(!snapshot.to_string().contains("private report"));
    assert_eq!(call(&["inbox"]), before);
    call(&["approve", "1", "verified"]);
    let snapshot = call(&["live"]);
    assert_eq!(snapshot["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["events"][0]["kind"], "approved");
}

#[test]
fn one_terminal_lifecycle_and_persistence() {
    let dir = home();
    let h = dir.path();
    assert_eq!(run(h, &["daemon", "status"])["status"], "stopped");
    assert_eq!(run(h, &["daemon", "stop"])["status"], "stopped");
    assert!(!h.join("jobctl.db").exists());
    assert!(failure(h, &["--no-start", "board"]).contains("daemon unavailable"));
    assert_eq!(run(h, &["assign", "demo", "a", "Auto"])["task_id"], 1);
    let first = run(h, &["daemon", "status"]);
    assert_eq!(first["status"], "running");
    assert!(first["pid"].is_number());
    assert_eq!(run(h, &["daemon", "start"]), first);
    assert_eq!(run(h, &["--no-start", "board"])[0]["title"], "Auto");
    assert_eq!(run(h, &["daemon", "stop"])["status"], "stopped");
    assert!(!h.join("jobctl.sock").exists());
    assert_eq!(run(h, &[])[0]["title"], "Auto");
    run(h, &["daemon", "stop"]);
}

#[test]
fn simultaneous_first_commands_share_one_daemon() {
    let dir = home();
    let h = dir.path();
    let children: Vec<_> = (0..8)
        .map(|_| {
            cli(h)
                .args(["assign", "demo", "a", "Once"])
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        assert!(child.wait_with_output().unwrap().status.success());
    }
    assert_eq!(run(h, &["board"]).as_array().unwrap().len(), 8);
    run(h, &["daemon", "stop"]);
}

#[test]
fn automatic_start_preserves_non_socket_files_and_private_home() {
    let dir = home();
    let h = dir.path();
    let socket = h.join("jobctl.sock");
    std::fs::write(&socket, "keep me").unwrap();
    assert!(failure(h, &["board"]).contains("non-socket"));
    assert_eq!(std::fs::read_to_string(socket).unwrap(), "keep me");
    let public = h.join("public");
    std::fs::create_dir(&public).unwrap();
    std::fs::set_permissions(&public, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    assert!(failure(&public, &["board"]).contains("private directory"));
    assert!(!public.join("jobctl.db").exists());
}

#[test]
fn stale_socket_recovers_with_explicit_home() {
    let dir = home();
    let h = dir.path();
    drop(std::os::unix::net::UnixListener::bind(h.join("jobctl.sock")).unwrap());
    let output = cli(&h.join("unused"))
        .arg("--home")
        .arg(h)
        .args(["live", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["tasks"],
        serde_json::json!([])
    );
    assert!(!h.join("unused").exists());
    run(h, &["daemon", "stop"]);
}

#[test]
fn worker_limits_are_validated_and_reported_on_auto_start() {
    let dir = home();
    let h = dir.path();
    for (flag, value) in [
        ("--max-workers", "0"),
        ("--max-workers", "129"),
        ("--max-queue", "-1"),
        ("--max-queue", "10001"),
    ] {
        let out = cli(h).args(["serve", flag, value]).output().unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(flag));
    }
    let out = cli(h)
        .env("JOBCTL_MAX_WORKERS", "2")
        .env("JOBCTL_MAX_QUEUE", "0")
        .args(["daemon", "start"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let status = run(h, &["daemon", "status"]);
    run(h, &["daemon", "stop"]);
    assert_eq!(status["max_workers"], 2);
    assert_eq!(status["max_queue"], 0);
}

#[test]
fn queue_limits_are_atomic_and_recovery_drains_in_dispatch_order() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let server = start_with(h, &["--max-workers", "1", "--max-queue", "2"]);
    let repo = h.join("repo");
    let dispatch_id = |id: &str| {
        run(
            h,
            &[
                "dispatch",
                id,
                "--repo",
                repo.to_str().unwrap(),
                "--model",
                "test/tiny",
            ],
        )
    };
    let first = dispatch(h, "1", "Wait");
    wait_phase(h, "1", "watching");
    run(h, &["assign", "demo", "second", "Later"]);
    run(h, &["assign", "demo", "third", "Wait"]);
    let earlier = dispatch_id("3");
    let later = dispatch_id("2");
    for job in [&earlier, &later] {
        assert!(!Path::new(job["worktree"].as_str().unwrap()).exists());
    }
    let status = run(h, &["daemon", "status"]);
    assert_eq!(status["active"], 1);
    assert_eq!(status["queued"], 2);
    run(h, &["assign", "demo", "x", "Retry me"]);
    assert!(failure(h, &["dispatch", "4", "--repo", "repo"]).contains("queue full"));
    assert_eq!(run(h, &["history", "4"]).as_array().unwrap().len(), 1);
    let req = serde_json::json!({"actor":"codex","command":{"launch":{
        "assignment":{"project":"demo","worker":"z","title":"No room"},
        "options":{"repo":repo,"base":later["base"],"backend":"opencode","model":"test/tiny"}
    }}});
    assert!(
        dashboard_request(h, req)
            .unwrap_err()
            .contains("queue full")
    );
    assert_eq!(run(h, &["board"]).as_array().unwrap().len(), 4);
    drop(server);
    let server = start_with(h, &["--max-workers", "1", "--max-queue", "0"]);
    assert_eq!(run(h, &["daemon", "status"])["queued"], 2);
    assert_eq!(run(h, &["runs", "3"])[0]["phase"], "queued");
    drop(server);
    std::fs::write(first.join(".finish"), "").unwrap();
    let server = start_with(h, &["--max-workers", "1", "--max-queue", "0"]);
    wait_phase(h, "3", "watching");
    assert_eq!(run(h, &["runs", "2"])[0]["phase"], "queued");
    assert_eq!(
        std::fs::read_to_string(first.join(".prompts"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    drop(server);
    let tree = Path::new(earlier["worktree"].as_str().unwrap());
    std::fs::write(tree.join(".finish"), "").unwrap();
    let _server = start_with(h, &["--max-workers", "1", "--max-queue", "0"]);
    wait_phase(h, "2", "submitted");
    wait_phase(h, "3", "submitted");
    assert_eq!(run(h, &["daemon", "status"])["active"], 0);
    dispatch_id("4");
    wait_phase(h, "4", "submitted");
}

#[test]
fn full_queue_rolls_back_resumes_and_releases_slots_after_failure() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start_with(h, &["--max-workers", "1", "--max-queue", "0"]);
    dispatch(h, "1", "Ask first");
    wait_phase(h, "1", "blocked");
    dispatch(h, "2", "Fail");
    wait_phase(h, "2", "failed");
    dispatch(h, "3", "Submit");
    wait_phase(h, "3", "submitted");
    dispatch(h, "4", "Wait");
    wait_phase(h, "4", "watching");
    let inbox = run(h, &["inbox"]);
    let req = serde_json::json!({"actor":"codex","command":{"respond":{
        "event":inbox[0]["event_id"],"action":"answer","message":"continue"
    }}});
    assert!(
        dashboard_request(h, req)
            .unwrap_err()
            .contains("queue full")
    );
    assert!(failure(h, &["revise", "3", "more"]).contains("queue full"));
    assert_eq!(run(h, &["inbox"]), inbox);
    assert_eq!(run(h, &["runs", "1"])[0]["phase"], "blocked");
    assert_eq!(run(h, &["runs", "3"])[0]["phase"], "submitted");
    // A failed CLI turn can be answered manually without consuming a slot.
    run(h, &["answer", "2", "Continue manually"]);
    run(h, &["--as", "worker-2", "submit", "2", "Done"]);
}

#[test]
fn simultaneous_dispatches_cannot_oversubscribe_slots() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start_with(h, &["--max-workers", "2", "--max-queue", "3"]);
    for id in 1..=10 {
        run(h, &["assign", "demo", &format!("worker-{id}"), "Wait"]);
    }
    let children: Vec<_> = (1..=10)
        .map(|id| {
            cli(h)
                .current_dir(h)
                .args([
                    "dispatch",
                    &id.to_string(),
                    "--repo",
                    "repo",
                    "--model",
                    "test/tiny",
                ])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut admitted = 0;
    for child in children {
        let result = child.wait_with_output().unwrap();
        if result.status.success() {
            admitted += 1;
        } else {
            assert!(String::from_utf8_lossy(&result.stderr).contains("queue full"));
        }
    }
    assert_eq!(admitted, 5);
    let rows = run(h, &["runs"]);
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 5);
    for row in rows {
        if row["phase"] == "queued" {
            assert!(!Path::new(row["worktree"].as_str().unwrap()).exists());
        } else {
            wait_phase(h, &row["task_id"].to_string(), "watching");
        }
    }
    let status = run(h, &["daemon", "status"]);
    assert_eq!(status["active"], 2);
    assert_eq!(status["queued"], 3);
    let workspace = dashboard_request(
        h,
        serde_json::json!({"actor":"codex","command":{"workspace":{"scope":{},"tab":2}}}),
    )
    .unwrap();
    assert_eq!(workspace["capacity"]["active"], 2);
    assert_eq!(workspace["capacity"]["queued"], 3);
}

#[test]
fn dashboard_stream_wakes_on_writes_and_reserves_request_capacity() {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    let dir = home();
    let h = dir.path();
    let _server = start(h);
    let subscribe = |expected: u8| {
        let mut socket = UnixStream::connect(h.join("jobctl.sock")).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let request = br#"{"actor":"codex","command":"subscribe"}"#;
        socket
            .write_all(&(request.len() as u32).to_be_bytes())
            .unwrap();
        socket.write_all(request).unwrap();
        let mut ready = [0];
        socket.read_exact(&mut ready).unwrap();
        assert_eq!(ready, [expected]);
        socket
    };
    let mut stream = subscribe(1);
    let mut signal = [0];
    let task = run(h, &["assign", "demo", "a", "Trigger update"]);
    stream.read_exact(&mut signal).unwrap();
    assert_eq!(signal, [1]);
    assert_eq!(
        run(h, &["--as", "a", "inbox"])[0]["event_id"],
        task["event_id"]
    );
    run(h, &["--as", "a", "ack", "1"]);
    stream.read_exact(&mut signal).unwrap();
    run(h, &["board"]);
    run(h, &["--as", "a", "ack", "1"]);
    stream
        .set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    assert!(matches!(
        stream.read(&mut signal).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    ));
    let _others: Vec<_> = (1..64).map(|_| subscribe(1)).collect();
    drop(subscribe(0));
    assert!(failure(h, &["inbox", "--wait", "30"]).contains("too many waiting clients"));
    assert_eq!(run(h, &["--as", "a", "start", "1"])["state"], "running");
    assert_eq!(run(h, &["daemon", "stop"])["status"], "stopped");
}

#[test]
fn lifecycle_attempts_cancel_retry_and_stats() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let server = start_with(h, &["--max-workers", "2", "--backend-limit", "codex=1"]);
    let id = launch(h, "codex", "Hold once");
    wait_phase(h, &id, "watching");
    let second = launch(h, "codex", "Complete");
    assert_eq!(run(h, &["runs", &second])[0]["phase"], "queued");
    let other = launch(h, "claude", "Independent");
    wait_phase(h, &other, "submitted");
    assert!(failure(h, &["--as", "wrong", "cancel", &id]).contains("lead"));
    let stale = serde_json::json!({"actor":"codex","command":{"control":{"task":2,"prompt":"old","retry":false}}});
    assert!(
        dashboard_request(h, stale)
            .unwrap_err()
            .contains("attempt changed")
    );
    assert_eq!(run(h, &["runs", &second])[0]["phase"], "queued");
    let prompt = run(h, &["inspect", &second])["prompt_id"].clone();
    let control = serde_json::json!({"actor":"codex","command":{"control":{"task":2,"prompt":prompt,"retry":false}}});
    dashboard_request(h, control).unwrap();
    wait_phase(h, &second, "cancelled");
    run(h, &["cancel", &id]);
    wait_phase(h, &id, "cancelled");
    assert!(failure(h, &["retry", &id]).contains("--confirm"));
    run(h, &["retry", &id, "--confirm"]);
    wait_phase(h, &id, "submitted");
    run(h, &["revise", &id, "Cover refunds"]);
    wait_phase(h, &id, "submitted");
    let inspect = run(h, &["inspect", &id]);
    assert_eq!(inspect["attempts"].as_array().unwrap().len(), 3);
    assert_eq!(inspect["attempts"][0]["outcome"], "cancelled");
    assert!(inspect["attempts"][1]["duration_ms"].is_number());
    assert_eq!(inspect["attempts"][1]["input_tokens"], 42);
    assert!(inspect["attempts"][1]["cost_usd"].is_null());
    let logs = run(h, &["logs", &id]);
    assert!(!logs.to_string().contains("private intermediate"));
    assert!(
        logs.as_array()
            .unwrap()
            .iter()
            .any(|e| e["phase"] == "watching")
    );
    drop(server);
    let _again = start(h);
    let stats = run(h, &["stats", "--project", "demo", "--by", "backend"]);
    let row = stats
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["backend"] == "codex")
        .unwrap();
    assert_eq!(row["attempts"], 4);
    assert_eq!(row["cancelled"], 2);
    assert_eq!(row["submitted"], 2);
    assert_eq!(row["input_tokens"], 84);
    run(h, &["retry", &second, "--confirm"]);
    wait_phase(h, &second, "submitted");
}

#[test]
fn lifecycle_cancel_opencode() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start_with(h, &["--stall-after", "1"]);
    let tree = dispatch(h, "1", "Wait");
    wait_phase(h, "1", "watching");
    let log = h.join("follow.jsonl");
    let mut follower = cli(h)
        .args(["--no-start", "logs", "1", "--follow"])
        .stdout(std::fs::File::create(&log).unwrap())
        .spawn()
        .unwrap();
    sleep(Duration::from_millis(1150));
    assert_eq!(run(h, &["inspect", "1"])["stalled"], true);
    run(h, &["cancel", "1"]);
    wait_phase(h, "1", "cancelled");
    assert!(tree.join(".interrupted").exists());
    for _ in 0..100 {
        if std::fs::read_to_string(&log).unwrap().contains("cancelled") {
            break;
        }
        sleep(Duration::from_millis(50));
    }
    run(h, &["daemon", "stop"]);
    assert!(follower.wait().unwrap().success());
    let text = std::fs::read_to_string(log).unwrap();
    let records = text
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(records.last().unwrap()["phase"], "cancelled");
    assert!(
        records
            .windows(2)
            .all(|w| w[0]["id"].as_i64() < w[1]["id"].as_i64())
    );
}

#[test]
fn lifecycle_request_keys_are_atomic() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _s = start(h);
    let args = ["assign", "demo", "worker", "Review", "--request-id", "one"];
    assert_eq!(run(h, &args), run(h, &args));
    assert!(
        failure(
            h,
            &[
                "assign",
                "demo",
                "worker",
                "Different",
                "--request-id",
                "one"
            ]
        )
        .contains("request")
    );
    let repo = h.join("repo");
    let args = [
        "dispatch",
        "1",
        "--repo",
        repo.to_str().unwrap(),
        "--model",
        "test/tiny",
        "--request-id",
        "two",
    ];
    let first = run(h, &args);
    wait_phase(h, "1", "submitted");
    assert_eq!(run(h, &args), first);
    assert_eq!(
        run(h, &["inspect", "1"])["attempts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn cancellation_stops_group_when_worker_exits_first() {
    use std::{io::Read, os::unix::net::UnixListener};
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start_with(h, &["--max-workers", "1"]);
    let listener = UnixListener::bind(h.join("probe.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let id = launch(h, "codex", "Hold with child");
    wait_phase(h, &id, "watching");
    let mut probe = (0..100)
        .find_map(|_| match listener.accept() {
            Ok((stream, _)) => Some(stream),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                sleep(Duration::from_millis(10));
                None
            }
            Err(e) => panic!("probe failed: {e}"),
        })
        .expect("child never connected");
    probe
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    run(h, &["cancel", &id]);
    wait_phase(h, &id, "cancelled");
    assert_eq!(
        probe.read(&mut [0]).expect("child survived cancellation"),
        0
    );
    assert_eq!(run(h, &["daemon", "status"])["active"], 0);
}

#[test]
fn lifecycle_timeout_frees_capacity() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _s = start_with(h, &["--max-workers", "1", "--timeout", "2"]);
    let first = launch(h, "codex", "Hold once");
    let second = launch(h, "codex", "Complete");
    wait_phase(h, &first, "failed");
    let tree = run(h, &["inspect", &first])["worktree"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(Path::new(&tree).join(".stopped").exists());
    wait_phase(h, &second, "submitted");
    assert_eq!(
        run(h, &["inspect", &first])["attempts"][0]["outcome"],
        "timeout"
    );
}

#[test]
fn gc_reports_orphans_and_only_removes_one_confirmed_integrated_tree() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start(h);
    let repo = h.join("repo");
    let tree = dispatch(h, "1", "review");
    wait_phase(h, "1", "submitted");
    assert!(failure(h, &["gc", "1", "--confirm"]).contains("approved"));
    run(h, &["approve", "1", "ok"]);
    assert_eq!(run(h, &["gc"])["worktrees"][0]["eligible"], false);
    for name in [".session", ".prompts"] {
        std::fs::remove_file(tree.join(name)).unwrap();
    }
    let orphan = h.join("jobctl-99-1234abcd");
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["worktree", "add", "-b", "exp/jobctl-99-1234abcd"])
            .arg(&orphan)
            .status()
            .unwrap()
            .success()
    );
    let report = run(h, &["gc", "--repo", repo.to_str().unwrap()]);
    assert_eq!(report["worktrees"][0]["eligible"], true);
    assert!(report["reclaimable_bytes"].is_number());
    assert_eq!(report["orphans"].as_array().unwrap().len(), 1);
    assert!(tree.exists());
    assert!(failure(h, &["gc", "1", "--older-than", "7", "--confirm"]).contains("retention"));
    assert!(failure(h, &["--as", "worker-1", "gc", "1", "--confirm"]).contains("lead"));
    std::fs::write(tree.join("local"), "keep").unwrap();
    assert!(failure(h, &["gc", "1", "--confirm"]).contains("clean"));
    std::fs::remove_file(tree.join("local")).unwrap();
    assert_eq!(
        run(h, &["gc", "1", "--confirm"])["worktrees"][0]["removed"],
        true
    );
    assert!(!tree.exists() && orphan.exists());
    assert_eq!(run(h, &["gc"])["worktrees"][0]["missing"], true);
    assert_eq!(run(h, &["inspect", "1"])["state"], "approved");
}

#[test]
fn review_checks_exact_commit_and_protects_local_files() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start(h);
    let tree = dispatch(h, "1", "Review");
    wait_phase(h, "1", "submitted");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&tree)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    std::fs::write(tree.join("test.txt"), "feature\n").unwrap();
    assert!(
        run(h, &["diff", "1"])["status"]
            .as_str()
            .unwrap()
            .contains("test.txt")
    );
    for file in [".session", ".prompts"] {
        std::fs::remove_file(tree.join(file)).unwrap();
    }
    git(&["add", "test.txt"]);
    git(&["commit", "-m", "feat: example"]);
    assert_eq!(
        run(
            h,
            &[
                "verify",
                "1",
                "--",
                "git",
                "ls-files",
                "--error-unmatch",
                "test.txt"
            ]
        )["passed"],
        true
    );
    assert!(failure(h, &["verify", "1", "--", "false"]).contains("check failed"));
    let diff = run(h, &["diff", "1"]);
    let sha = diff["commit"].as_str().unwrap();
    assert!(diff["patch"].as_str().unwrap().contains("+feature"));
    let integrate = ["integrate", "1", "--commit", sha, "--into", "main"];
    assert!(failure(h, &integrate).contains("approved"));
    run(h, &["approve", "1", "Accepted"]);
    assert!(
        failure(h, &["integrate", "1", "--commit", "abc", "--into", "main"]).contains("commit")
    );
    assert!(failure(h, &["integrate", "1", "--commit", sha, "--into", "wrong"]).contains("branch"));
    assert!(failure(h, &["cleanup", "1", "--confirm"]).contains("integrated"));
    assert!(failure(h, &["--as", "worker-1", "cleanup", "1", "--confirm"]).contains("lead"));
    run(h, &integrate);
    assert!(h.join("repo/test.txt").exists());
    std::fs::write(tree.join(".env"), "keep").unwrap();
    std::fs::write(h.join("repo/.git/info/exclude"), ".env\n").unwrap();
    assert!(failure(h, &["cleanup", "1", "--confirm"]).contains("clean"));
    assert_eq!(run(h, &["cleanup", "--dry-run"])[0]["eligible"], false);
    std::fs::remove_file(tree.join(".env")).unwrap();
    assert_eq!(run(h, &["cleanup", "--dry-run"])[0]["eligible"], true);
    assert!(failure(h, &["cleanup", "1", "--confirm", "--older-than", "7"]).contains("retention"));
    assert!(tree.exists());
    run(h, &["cleanup", "1", "--confirm"]);
    assert!(!tree.exists());
    assert_eq!(run(h, &["inspect", "1"])["state"], "approved");
}

#[test]
fn perf_observes_requests_and_capacity_without_payloads() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    assert!(failure(h, &["--no-start", "perf"]).contains("daemon"));
    let _server = start_with(h, &["--max-workers", "1"]);
    run(h, &["assign", "demo", "worker", "private-text"]);
    run(h, &["board"]);
    dashboard_request(
        h,
        serde_json::json!({"actor":"codex","command":{"workspace":{"scope":{},"tab":0}}}),
    )
    .unwrap();
    let tree = dispatch(h, "2", "Wait");
    wait_phase(h, "2", "watching");
    dispatch(h, "3", "Queued");
    let report = run(h, &["perf", "--json"]);
    assert_eq!(report["capacity"]["active"], 1);
    assert_eq!(report["capacity"]["queued"], 1);
    assert!(report["oldest_queue_ms"].is_number());
    assert!(report["database_bytes"].as_u64().unwrap() > 0);
    assert!(report["store"]["count"].as_u64().unwrap() > 0);
    assert_eq!(report["workspace"]["count"], 1);
    assert_eq!(report["dispatch"]["count"], 2);
    assert!(report["store"]["p95_us"].is_number());
    assert!(!report.to_string().contains("private-text"));
    assert!(!report.to_string().contains(tree.to_str().unwrap()));
    std::fs::write(tree.join(".finish"), "").unwrap();
    wait_phase(h, "3", "submitted");
    let before = run(h, &["perf"])["store"]["count"].clone();
    assert_eq!(run(h, &["stats"])[0]["attempts"], 2);
    assert_eq!(
        run(h, &["perf"])["store"]["count"],
        before,
        "stats should bypass the writer"
    );
    assert_eq!(run(h, &["perf"])["oldest_queue_ms"], Value::Null);
}

#[test]
fn doctor_reports_old_or_damaged_storage_without_migration() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let path = h.join("jobctl.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../migrations/001.sql"))
        .unwrap();
    drop(db);
    std::fs::write(h.join("repo/jobctl.toml"), "bad = [").unwrap();
    let repo = h.join("repo");
    let report = run(h, &["doctor", "--repo", repo.to_str().unwrap()]);
    assert_eq!(report["database"]["status"], "upgrade_required");
    assert_eq!(report["database"]["schema"], 1);
    assert!(report["actions"][0].as_str().unwrap().contains("backups/"));
    assert!(!h.join("backups").exists());
    assert_eq!(report["config"]["status"], "invalid");
    assert!(report["actions"].as_array().unwrap().len() >= 2);
    assert!(!h.join("jobctl.sock").exists());
    let db = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
    drop(db);
    std::fs::write(&path, b"invalid database file").unwrap();
    let report = run(h, &["doctor", "--repo", repo.to_str().unwrap()]);
    assert_eq!(report["database"]["status"], "error");
    assert_eq!(std::fs::read(path).unwrap(), b"invalid database file");
}

#[test]
fn doctor_and_profiles_use_the_daemon_path_and_preserve_session_choices() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let repo = h.join("repo");
    let path = repo.to_str().unwrap();
    let report = run(h, &["doctor", "--repo", path]);
    assert_eq!(report["daemon"]["status"], "stopped");
    assert_eq!(report["database"]["status"], "missing");
    assert!(!h.join("jobctl.db").exists());
    let server = start_with(h, &["--backend-limit", "codex=2"]);
    let report = run(h, &["doctor", "--repo", path]);
    assert_eq!(report["workers"]["codex"]["limit"], 2);
    assert_eq!(report["workers"]["codex"]["available"], true);
    assert_eq!(report["schema"], 12);
    assert_eq!(report["database"]["status"], "ok");
    assert_eq!(report["database"]["journal_mode"], "wal");
    assert!(
        report["git_version"]
            .as_str()
            .unwrap()
            .contains("git version")
    );
    assert_eq!(report["repository"]["branch"], "main");
    run(
        h,
        &[
            "profile",
            "set",
            "fast",
            "--backend",
            "codex",
            "--model",
            "tiny",
        ],
    );
    assert!(
        failure(
            h,
            &[
                "profile",
                "set",
                "bad",
                "--backend",
                "opencode",
                "--model",
                "tiny"
            ]
        )
        .contains("provider/model")
    );
    drop(server);
    let _again = start(h);
    assert_eq!(run(h, &["profile", "list"])[0]["name"], "fast");
    run(h, &["assign", "demo", "worker", "Ask first"]);
    assert!(failure(h, &["dispatch", "1", "--repo", path, "--pick"]).contains("interactive"));
    assert!(
        failure(
            h,
            &["dispatch", "1", "--repo", path, "--profile", "missing"]
        )
        .contains("profile")
    );
    assert!(
        !cli(h)
            .args(["dispatch", "1", "--profile", "fast", "--model", "other"])
            .output()
            .unwrap()
            .status
            .success()
    );
    run(h, &["dispatch", "1", "--repo", path, "--profile", "fast"]);
    wait_phase(h, "1", "blocked");
    run(h, &["profile", "remove", "fast"]);
    run(h, &["answer", "1", "Go"]);
    wait_phase(h, "1", "submitted");
    assert_eq!(run(h, &["inspect", "1"])["backend"], "codex");
    assert_eq!(run(h, &["profile", "list"]), serde_json::json!([]));
}

#[test]
fn events_replay_private_metadata_after_restart_and_follow() {
    use std::io::{BufRead, BufReader};
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let server = start(h);
    let task = launch(h, "codex", "Sensitive task");
    wait_phase(h, &task, "submitted");
    let events = run(h, &["events", "--project", "demo"]);
    let rows = events.as_array().unwrap();
    assert_eq!(rows[0]["kind"], "task.assigned");
    assert!(
        rows.windows(2)
            .all(|w| w[0]["id"].as_i64() < w[1]["id"].as_i64())
    );
    let last = rows.last().unwrap();
    assert_eq!(last["kind"], "turn.submitted");
    assert_eq!(last["input_tokens"], 42);
    assert!(last["duration_ms"].is_number());
    assert!(rows.iter().all(|e| e["version"] == 1
        && e["task_id"] == 1
        && e.get("body").is_none()
        && e.get("session").is_none()));
    assert!(!events.to_string().contains("Sensitive"));
    assert!(!events.to_string().contains("private intermediate"));
    let cursor = last["id"].to_string();
    drop(server);
    let _again = start(h);
    run(h, &["assign", "elsewhere", "other", "Hidden"]);
    assert_eq!(
        run(h, &["events", "--project", "demo", "--after", &cursor]),
        serde_json::json!([])
    );
    let mut follower = Server(
        cli(h)
            .args([
                "--no-start",
                "events",
                "--project",
                "demo",
                "--after",
                &cursor,
                "--follow",
                "--json",
            ])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    run(h, &["approve", "1", "Secret"]);
    let stdout = follower.0.stdout.take().unwrap();
    let (send, recv) = std::sync::mpsc::channel();
    std::thread::spawn(move || send.send(BufReader::new(stdout).lines().next()).ok());
    let line = recv
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["kind"],
        "task.approved"
    );
    assert!(!line.contains("Secret"));
}

#[test]
fn weekly_stats_count_decisions_wait_and_partial_prices_once() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let server = start(h);
    let task = launch(h, "codex", "Complete");
    wait_phase(h, &task, "submitted");
    run(h, &["revise", &task, "Cover refunds"]);
    wait_phase(h, &task, "submitted");
    run(h, &["approve", &task, "ok"]);
    let old = launch(h, "codex", "Earlier");
    wait_phase(h, &old, "submitted");
    drop(server);
    let db = rusqlite::Connection::open(h.join("jobctl.db")).unwrap();
    db.execute_batch("UPDATE attempts SET queued_ms=(unixepoch()-8*86400)*1000 WHERE task_id=2;
        UPDATE attempts SET started_ms=queued_ms+10,finished_ms=queued_ms+110 WHERE task_id=1;
        UPDATE attempts SET cost_usd=0.5 WHERE id=1;
        UPDATE events SET created_at='2026-01-01T00:00:00.000Z' WHERE kind='submitted';
        UPDATE events SET created_at='2026-01-01T00:00:01.500Z' WHERE kind IN ('approved','revision');").unwrap();
    drop(db);
    let _again = start(h);
    let stats = run(
        h,
        &["stats", "--week", "--by", "project", "--project", "demo"],
    );
    let row = &stats[0];
    assert_eq!(row["tasks"], 1);
    assert_eq!(row["attempts"], 2);
    assert_eq!(row["approved"], 1);
    assert_eq!(row["revisions"], 1);
    assert_eq!(row["agent_ms"], 200);
    assert_eq!(row["human_wait_ms"], 3000);
    assert_eq!(row["priced_attempts"], 1);
    assert_eq!(row["cost_usd"], 0.5);
    assert!(row["cost_per_approval_usd"].is_null());
    assert_eq!(run(h, &["stats"])[0]["tasks"], 2);
    drop(_again);
    rusqlite::Connection::open(h.join("jobctl.db"))
        .unwrap()
        .execute_batch("UPDATE attempts SET cost_usd=0.25 WHERE id=2")
        .unwrap();
    let _again = start(h);
    assert_eq!(
        run(h, &["stats", "--week"])[0]["cost_per_approval_usd"],
        0.75
    );
}

#[test]
fn toml_roles_launch_atomically_and_checks_require_opt_in() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let repo = h.join("repo");
    let root = repo.to_str().unwrap();
    let path = repo.join("jobctl.toml");
    let init = ["init", "--repo", root];
    run(h, &init);
    let template = std::fs::read_to_string(&path).unwrap();
    assert!(template.contains("[workers.builder]"));
    assert!(failure(h, &init).contains("exists"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), template);
    let server = start(h);
    let config = r#"[project]
name="example"
default_branch="main"
[workers.builder]
backend="codex"
model="tiny"
[verify]
commands=[["touch","verified"], ["test","-f","verified"]]
"#;
    let launch = [
        "run",
        "builder",
        "Complete",
        "--repo",
        root,
        "--request-id",
        "first",
    ];
    std::fs::write(&path, config.replace("main", "another")).unwrap();
    assert!(failure(h, &launch).contains("branch"));
    std::fs::write(&path, config.replace("model", "modle")).unwrap();
    assert!(failure(h, &launch).contains("modle"));
    std::fs::write(&path, config).unwrap();
    assert!(failure(h, &["run", "missing", "Complete", "--repo", root]).contains("missing"));
    assert_eq!(run(h, &["board"]), serde_json::json!([]));
    let receipt = run(h, &launch);
    assert_eq!(run(h, &launch), receipt);
    wait_phase(h, "1", "submitted");
    let task = run(h, &["inspect", "1"]);
    assert_eq!(task["worker"], "builder");
    assert_eq!(task["project"], "example");
    assert_eq!(task["backend"], "codex");
    assert_eq!(task["model"], "tiny");
    let tree = Path::new(task["worktree"].as_str().unwrap());
    assert!(!tree.join("verified").exists());
    std::fs::write(tree.join("jobctl.toml"), "bad config").unwrap();
    assert_eq!(run(h, &["verify", "1", "--configured"])["passed"], true);
    assert!(tree.join("verified").exists());
    assert!(!repo.join("verified").exists());
    std::fs::write(&path, config.replace("touch", "false")).unwrap();
    assert!(failure(h, &["verify", "1", "--configured"]).contains("check failed"));
    drop(server);
}

#[test]
fn mcp_stdio_tools_respect_actor_and_write_opt_in() {
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    let dir = home();
    let h = dir.path();
    let _daemon = start(h);
    run(h, &["assign", "demo", "peer", "Handle this"]);
    for writes in [false, true] {
        let mut cmd = cli(h);
        cmd.args(["--as", "peer", "--no-start", "mcp"]);
        if writes {
            cmd.arg("--allow-handoffs");
        }
        let mut child = Server(
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut stdin = child.0.stdin.take().unwrap();
        let out = child.0.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut rpc = |id: i64, method: &str, params: Value| {
            let mut message = json!({"jsonrpc":"2.0","method":method,"params":params});
            if id != 0 {
                message["id"] = json!(id);
            }
            writeln!(stdin, "{message}").unwrap();
            if id == 0 {
                return Value::Null;
            }
            let line = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("missing MCP response");
            let reply: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(reply["id"], id, "{reply}");
            reply
        };
        let hello = rpc(
            1,
            "initialize",
            json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
        );
        assert_eq!(hello["result"]["serverInfo"]["name"], "jobctl");
        rpc(0, "notifications/initialized", json!({}));
        let list = rpc(2, "tools/list", json!({}));
        let tools = list["result"]["tools"].as_array().unwrap();
        for name in [
            "jobctl_board",
            "jobctl_inspect",
            "jobctl_history",
            "jobctl_inbox",
            "jobctl_stats",
            "jobctl_events",
            "jobctl_read",
        ] {
            assert!(
                tools
                    .iter()
                    .any(|t| t["name"] == name && t["inputSchema"]["type"] == "object"),
                "{name}"
            );
        }
        assert_eq!(tools.iter().any(|t| t["name"] == "jobctl_start"), writes);
        let mut call = |id, name: &str, args: Value| {
            rpc(id, "tools/call", json!({"name":name,"arguments":args}))
        };
        let inbox = call(3, "jobctl_inbox", json!({}));
        assert_eq!(
            inbox["result"]["structuredContent"]["data"][0]["kind"], "assigned",
            "{inbox}"
        );
        let invalid = call(4, "jobctl_inspect", json!({"task":999}));
        assert_eq!(invalid["result"]["isError"], true);
        let bad = call(5, "jobctl_start", json!({"task":1,"actor":"codex"}));
        assert!(
            bad["error"].is_object() || bad["result"]["isError"] == true,
            "{bad}"
        );
        let start = call(6, "jobctl_start", json!({"task":1}));
        if writes {
            assert_eq!(start["result"]["isError"], false, "{start}");
            let submitted = call(7, "jobctl_submit", json!({"task":1,"summary":"Done"}));
            assert_eq!(submitted["result"]["isError"], false, "{submitted}");
            assert_eq!(run(h, &["board"])[0]["state"], "submitted");
        } else {
            assert!(start["error"].is_object() || start["result"]["isError"] == true);
            assert_eq!(run(h, &["board"])[0]["state"], "assigned");
        }
    }
}

fn repo_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn sibling(h: &Path, id: &str, file: &str) -> std::path::PathBuf {
    let tree = dispatch(h, id, "Review");
    wait_phase(h, id, "submitted");
    for path in [".session", ".prompts"] {
        std::fs::remove_file(tree.join(path)).unwrap();
    }
    std::fs::write(tree.join(file), id).unwrap();
    repo_git(&tree, &["add", file]);
    repo_git(&tree, &["commit", "-m", id]);
    tree
}

#[test]
fn parallel_integration_checks_combined_tree_and_expires_preview() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start(h);
    let repo = h.join("repo");
    std::fs::write(
        repo.join("jobctl.toml"),
        r#"[project]
name="demo"
[workers.builder]
backend="codex"
[verify]
commands=[["test","-f","one"],["test","-f","two"]]
"#,
    )
    .unwrap();
    repo_git(&repo, &["add", "jobctl.toml"]);
    repo_git(&repo, &["commit", "-m", "checks"]);
    let initial = repo_git(&repo, &["rev-parse", "HEAD"]);
    let first = sibling(h, "1", "one");
    let second = sibling(h, "2", "two");
    let trees = repo_git(&repo, &["worktree", "list", "--porcelain"]);
    let args = ["integrate-many", "1", "2", "--into", "main", "--configured"];
    assert!(failure(h, &args).contains("approved"));
    for id in ["1", "2"] {
        run(h, &["approve", id, "ok"]);
    }
    assert!(failure(h, &[&["--as", "other"][..], &args].concat()).contains("lead"));
    assert!(failure(h, &["integrate-many", "1", "1", "--into", "main"]).contains("duplicate"));
    assert!(
        failure(
            h,
            &["integrate-many", "1", "2", "--into", "main", "--", "false"]
        )
        .contains("check failed")
    );
    let preview = run(h, &args);
    let id = preview["preview_id"].as_str().unwrap();
    assert_eq!(preview["checks_passed"], 2);
    assert!(preview["patch"].as_str().unwrap().contains("two"));
    assert_eq!(
        preview["sources"][0]["commit"],
        repo_git(&first, &["rev-parse", "HEAD"])
    );
    assert_eq!(repo_git(&repo, &["worktree", "list", "--porcelain"]), trees);
    assert_eq!(repo_git(&repo, &["rev-parse", "HEAD"]), initial);
    assert!(!repo.join("one").exists());
    let apply = |id| run(h, &[&args[..], &["--confirm", id]].concat());
    assert!(
        failure(
            h,
            &[
                "integrate-many",
                "2",
                "1",
                "--into",
                "main",
                "--configured",
                "--confirm",
                id
            ]
        )
        .contains("preview")
    );
    assert!(
        failure(
            h,
            &[
                "integrate-many",
                "1",
                "2",
                "--into",
                "main",
                "--confirm",
                id
            ]
        )
        .contains("preview")
    );
    std::fs::write(second.join("two"), "changed").unwrap();
    assert!(failure(h, &args).contains("clean"));
    repo_git(&second, &["commit", "-am", "change"]);
    assert!(failure(h, &[&args[..], &["--confirm", id]].concat()).contains("preview"));
    assert_eq!(repo_git(&repo, &["rev-parse", "HEAD"]), initial);
    let before_move = run(h, &args);
    repo_git(&repo, &["commit", "--allow-empty", "-m", "move target"]);
    let moved = repo_git(&repo, &["rev-parse", "HEAD"]);
    assert!(
        failure(
            h,
            &[
                &args[..],
                &["--confirm", before_move["preview_id"].as_str().unwrap()]
            ]
            .concat()
        )
        .contains("preview")
    );
    assert!(
        failure(
            h,
            &[
                "integrate-many",
                "1",
                "2",
                "--into",
                "main",
                "--",
                "sh",
                "-c",
                "echo bad > two"
            ]
        )
        .contains("changed")
    );
    assert_eq!(repo_git(&repo, &["rev-parse", "HEAD"]), moved);
    let fresh = run(h, &args);
    let result = apply(fresh["preview_id"].as_str().unwrap());
    assert_eq!(
        result["integrated"],
        repo_git(&repo, &["rev-parse", "HEAD"])
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("two")).unwrap(),
        "changed"
    );
    assert!(repo.join("one").exists());
    assert_eq!(run(h, &["cleanup", "1", "--dry-run"])[0]["eligible"], true);
    assert_eq!(run(h, &["cleanup", "2", "--dry-run"])[0]["eligible"], true);
}

#[test]
fn parallel_integration_reports_conflicts_and_removes_preview() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start(h);
    let repo = h.join("repo");
    for id in ["1", "2"] {
        sibling(h, id, "shared.txt");
        run(h, &["approve", id, "ok"]);
    }
    let before = repo_git(&repo, &["worktree", "list", "--porcelain"]);
    let error = failure(h, &["integrate-many", "1", "2", "--into", "main"]);
    assert!(
        error.contains("conflict") && error.contains("shared.txt") && error.contains('2'),
        "{error}"
    );
    assert_eq!(
        repo_git(&repo, &["worktree", "list", "--porcelain"]),
        before
    );
    assert!(repo_git(&repo, &["status", "--porcelain"]).is_empty());
    assert!(!repo.join("shared.txt").exists());
}

#[test]
fn telemetry_observes_first_response_and_tool_completions_without_payloads() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start(h);
    let id = launch(h, "codex", "Signals");
    wait_phase(h, &id, "submitted");
    let feed = run(h, &["events"]);
    assert!(!feed.to_string().contains("private"));
    let rows = feed.as_array().unwrap();
    let signals = |kind: &str| rows.iter().filter(|row| row["kind"] == kind).count();
    assert_eq!(signals("turn.first_response"), 1);
    assert_eq!(signals("turn.tool_completed"), 2);
    let response = rows
        .iter()
        .find(|r| r["kind"] == "turn.first_response")
        .unwrap();
    assert!(response["elapsed_ms"].is_number());
    assert_eq!(run(h, &["telemetry"]), feed);
    let snapshot = run(h, &["inspect", &id]);
    assert_eq!(
        snapshot["attempts"][0]["first_response_ms"],
        response["elapsed_ms"]
    );
    let stats = run(h, &["stats", "--week"]);
    assert_eq!(stats[0]["observed_tools"], 2);
    assert!(stats[0]["avg_first_response_ms"].is_number());
    assert_eq!(stats[0]["attempts"], 1);
    let id = launch(h, "claude", "Complete");
    wait_phase(h, &id, "submitted");
    let snapshot = run(h, &["inspect", &id]);
    assert!(snapshot["attempts"][0]["first_response_ms"].is_number());
    assert!(snapshot["attempts"][0]["observed_tools"].is_null());
}

fn verification_project(h: &Path, retries: u8, script: &str) -> std::path::PathBuf {
    let repo = h.join("repo");
    let path = repo.join("jobctl.toml");
    std::fs::write(repo.join(".git/info/exclude"), ".prompts\n").unwrap();
    std::fs::write(
        &path,
        format!(
            r#"[project]
name="demo"
[workers.builder]
backend="codex"
model="tiny"
[verify]
automatic=true
max_retries={retries}
commands=[["sh","-c","{script}"],["test","-f",".prompts"]]
"#
        ),
    )
    .unwrap();
    path
}

#[test]
fn dispatch_respects_backend_limit_with_a_free_global_slot() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start_with(
        h,
        &[
            "--max-workers",
            "2",
            "--max-queue",
            "0",
            "--backend-limit",
            "codex=1",
        ],
    );
    // A free global slot cannot run a second Codex turn.
    let first = launch(h, "codex", "Hold once");
    wait_phase(h, &first, "watching");
    let second = run(h, &["assign", "demo", "second", "Complete"])["task_id"].to_string();
    assert!(
        failure(
            h,
            &["dispatch", &second, "--backend", "codex", "--repo", "repo"]
        )
        .contains("queue full")
    );
    run(h, &["cancel", &first]);
    wait_phase(h, &first, "cancelled");
}

#[test]
fn automatic_repair_preserves_budget_when_queue_is_full() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let server = start_with(h, &["--max-workers", "2", "--max-queue", "0"]);
    let path = verification_project(h, 1, "false");
    let config = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        config
            .replace("codex", "opencode")
            .replace("tiny", "test/tiny"),
    )
    .unwrap();
    std::fs::write(
        h.join("repo/.git/info/exclude"),
        ".prompts\n.session\n.waiting\n.finish\n",
    )
    .unwrap();
    let job = run(
        h,
        &[
            "run",
            "builder",
            "Wait",
            "--repo",
            h.join("repo").to_str().unwrap(),
            "--auto-verify",
        ],
    );
    dispatch(h, "2", "Wait");
    wait_phase(h, "1", "watching");
    wait_phase(h, "2", "watching");
    drop(server);
    // Both acknowledged turns recover, even though the new limit is one.
    let _server = start_with(h, &["--max-workers", "1", "--max-queue", "0"]);
    let tree = Path::new(job["worktree"].as_str().unwrap());
    std::fs::write(tree.join(".finish"), "").unwrap();
    for _ in 0..100 {
        if run(h, &["runs", "1"])[0]["phase"] != "watching" {
            break;
        }
        sleep(Duration::from_millis(50));
    }
    let row = run(h, &["inspect", "1"]);
    let status = run(h, &["daemon", "status"]);
    run(h, &["cancel", "2"]);
    wait_phase(h, "2", "cancelled");
    assert_eq!(status["active"], 1);
    assert_eq!(row["phase"], "blocked");
    assert_eq!(status["queued"], 0);
    assert_eq!(row["repairs"], 0);
    assert_eq!(row["check_status"], "failed");
    assert_eq!(row["attempts"].as_array().unwrap().len(), 1);
    assert!(run(h, &["inbox"]).to_string().contains("queue full"));
}

#[test]
fn automatic_verification_repairs_in_session_and_preserves_launch_plan() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let path = verification_project(
        h,
        1,
        "grep -q diagnostic .prompts || { echo diagnostic >&2; exit 1; }",
    );
    let root = h.join("repo");
    let args = [
        "run",
        "builder",
        "Ask first",
        "--repo",
        root.to_str().unwrap(),
        "--auto-verify",
        "--request-id",
        "verified",
    ];
    let server = start(h);
    assert!(failure(h, &args[..5]).contains("--auto-verify"));
    let receipt = run(h, &args);
    assert_eq!(receipt, run(h, &args));
    wait_phase(h, "1", "blocked");
    assert!(run(h, &["inspect", "1"])["check_status"].is_null());
    drop(server);
    std::fs::write(path, "invalid now").unwrap();
    let _server = start(h);
    run(h, &["answer", "1", "Start"]);
    wait_phase(h, "1", "submitted");
    let row = run(h, &["inspect", "1"]);
    assert_eq!(row["repairs"], 1);
    assert_eq!(row["attempts"][1]["check_status"], "failed");
    assert_eq!(row["attempts"][2]["check_status"], "passed");
    assert_eq!(row["check_commit"], row["base"]);
    assert_eq!(run(h, &["board"])[0]["check_status"], "passed");
    assert_eq!(run(h, &["board"])[0]["check_commit"], row["check_commit"]);
    let history = run(h, &["history", "1"]);
    assert_eq!(history[5]["kind"], "revision");
    assert!(
        history[5]["preview"]
            .as_str()
            .unwrap()
            .contains("diagnostic")
    );
    assert_eq!(history[6]["kind"], "submitted");
    assert!(!run(h, &["events"]).to_string().contains("diagnostic"));
    assert_eq!(run(h, &["approve", "1", "Reviewed"])["state"], "approved");
}

#[test]
fn stale_verification_blocks_single_and_batch_integration() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start(h);
    let repo = h.join("repo");
    verification_project(h, 0, "true");
    repo_git(&repo, &["add", "jobctl.toml"]);
    repo_git(&repo, &["commit", "-m", "checks"]);
    run(
        h,
        &[
            "run",
            "builder",
            "Complete",
            "--repo",
            repo.to_str().unwrap(),
            "--auto-verify",
        ],
    );
    wait_phase(h, "1", "submitted");
    let row = run(h, &["inspect", "1"]);
    let tree = Path::new(row["worktree"].as_str().unwrap());
    let checked = row["check_commit"].as_str().unwrap();
    run(h, &["approve", "1", "Reviewed"]);
    let before = run(h, &["diff", "1"]);
    std::fs::write(tree.join("later"), "changed after verification").unwrap();
    repo_git(tree, &["add", "later"]);
    repo_git(tree, &["commit", "-m", "later"]);
    let diff = run(h, &["diff", "1"]);
    let commit = diff["commit"].as_str().unwrap();
    let integrate = ["integrate", "1", "--commit", commit, "--into", "main"];
    let error = failure(h, &integrate);
    assert!(error.contains("stale"), "{error}");
    assert_eq!(before["check_commit"], checked);
    assert_eq!(before["check_stale"], false);
    assert_eq!(diff["check_commit"], checked);
    assert_eq!(diff["check_stale"], true);
    sibling(h, "2", "other");
    run(h, &["approve", "2", "Reviewed"]);
    let batch = ["integrate-many", "1", "2", "--into", "main"];
    assert!(failure(h, &batch).contains("stale"));
    assert_eq!(repo_git(&repo, &["rev-parse", "HEAD"]), checked);
    let preview = run(h, &[&batch[..], &["--allow-stale-check"]].concat());
    assert_eq!(preview["sources"][0]["check_stale"], true);
    let id = preview["preview_id"].as_str().unwrap();
    assert!(failure(h, &[&batch[..], &["--confirm", id]].concat()).contains("stale"));
    run(h, &[&integrate[..], &["--allow-stale-check"]].concat());
    assert_eq!(repo_git(&repo, &["rev-parse", "HEAD"]), commit);
}

#[test]
fn automatic_verification_caps_repairs_and_blocks_dirty_results() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start(h);
    let root = h.join("repo");
    let args = [
        "run",
        "builder",
        "Complete",
        "--repo",
        root.to_str().unwrap(),
        "--auto-verify",
    ];
    verification_project(h, 6, "false");
    assert!(failure(h, &args).contains("max_retries"));
    verification_project(h, 2, "yes noise | head -c 100000; echo end; exit 1");
    run(h, &args);
    wait_phase(h, "1", "blocked");
    let row = run(h, &["inspect", "1"]);
    assert_eq!(row["attempts"].as_array().unwrap().len(), 3);
    assert_eq!(row["repairs"], 2);
    assert_eq!(row["check_status"], "failed");
    assert!(failure(h, &["approve", "1", "oops"]).contains("blocked"));
    run(h, &["answer", "1", "Try manually"]);
    wait_phase(h, "1", "blocked");
    assert_eq!(
        run(h, &["inspect", "1"])["attempts"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    verification_project(h, 0, "touch changed");
    run(h, &args);
    wait_phase(h, "2", "blocked");
    assert!(
        run(h, &["history", "2"])[2]["preview"]
            .as_str()
            .unwrap()
            .contains("changed HEAD")
    );
}

#[test]
fn automatic_verification_can_be_cancelled() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start(h);
    verification_project(h, 2, "sleep 30");
    run(
        h,
        &[
            "run",
            "builder",
            "Complete",
            "--repo",
            h.join("repo").to_str().unwrap(),
            "--auto-verify",
        ],
    );
    for _ in 0..100 {
        if run(h, &["inspect", "1"])["check_status"] == "running" {
            break;
        }
        sleep(Duration::from_millis(50));
    }
    assert_eq!(run(h, &["board"])[0]["check_status"], "running");
    run(h, &["cancel", "1"]);
    wait_phase(h, "1", "cancelled");
    let row = run(h, &["inspect", "1"]);
    assert_eq!(row["check_status"], "interrupted");
    assert_eq!(row["repairs"], 0);
}

#[test]
fn restart_does_not_repeat_interrupted_verification() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let server = start(h);
    let path = verification_project(h, 1, "true");
    let root = h.join("repo");
    // A completed OpenCode prompt remains readable after restart.
    std::fs::write(
        &path,
        std::fs::read_to_string(&path)
            .unwrap()
            .replace("codex", "opencode")
            .replace("tiny", "test/tiny"),
    )
    .unwrap();
    std::fs::write(root.join(".git/info/exclude"), ".prompts\n.session\n").unwrap();
    run(
        h,
        &[
            "run",
            "builder",
            "Complete",
            "--repo",
            root.to_str().unwrap(),
            "--auto-verify",
        ],
    );
    wait_phase(h, "1", "submitted");
    drop(server);
    let db = rusqlite::Connection::open(h.join("jobctl.db")).unwrap();
    db.execute_batch(
        "UPDATE tasks SET state='running'; UPDATE runs SET phase='watching';
      UPDATE attempts SET check_status='running',check_commit=NULL;",
    )
    .unwrap();
    drop(db);
    let _server = start(h);
    wait_phase(h, "1", "failed");
    let row = run(h, &["inspect", "1"]);
    assert_eq!(row["check_status"], "interrupted");
    assert_eq!(row["attempts"].as_array().unwrap().len(), 1);
    assert!(
        run(h, &["history", "1"])[3]["preview"]
            .as_str()
            .unwrap()
            .contains("verification interrupted")
    );
}

fn dependency_repo(h: &Path) -> std::path::PathBuf {
    cli_fixture(h);
    let repo = h.join("repo");
    std::fs::write(
        repo.join("jobctl.toml"),
        r#"[project]
name="demo"
default_branch="main"
[workers.builder]
backend="codex"
model="tiny"
[verify]
commands=[["test","-f","one"]]
"#,
    )
    .unwrap();
    std::fs::write(repo.join(".git/info/exclude"), ".prompts\n").unwrap();
    repo_git(&repo, &["add", "jobctl.toml"]);
    repo_git(&repo, &["commit", "-m", "roles"]);
    repo
}

#[test]
fn dependencies_survive_restart_and_launch_on_reviewed_commit() {
    let dir = home();
    let h = dir.path();
    let repo = dependency_repo(h);
    let root = repo.to_str().unwrap();
    let server = start(h);
    let parent = sibling(h, "1", "one");
    let sha = repo_git(&parent, &["rev-parse", "HEAD"]);
    let args = [
        "run",
        "builder",
        "Complete",
        "--repo",
        root,
        "--after",
        "1",
        "--auto-verify",
        "--request-id",
        "child",
    ];
    let receipt = run(h, &args);
    assert_eq!(receipt["phase"], "waiting");
    assert_eq!(
        run(h, &["diff", "1"])["waiting_tasks"],
        serde_json::json!([2])
    );
    assert_eq!(run(h, &args), receipt);
    assert_eq!(run(h, &["board"])[0]["waiting_on"], "#1");
    assert_eq!(run(h, &["waiting"])[0]["task_id"], 2);
    assert_eq!(run(h, &["--as", "other", "waiting"]), serde_json::json!([]));
    assert_eq!(run(h, &["waiting", "elsewhere"]), serde_json::json!([]));
    assert_eq!(run(h, &["daemon", "status"])["queued"], 0);
    assert!(failure(h, &["advance", "2"]).contains("submitted"));
    assert!(failure(h, &["--as", "builder", "start", "2"]).contains("waiting"));
    assert!(failure(h, &["dispatch", "2", "--repo", root]).contains("waiting"));
    assert!(failure(h, &["--as", "other", "advance", "2"]).contains("lead"));
    run(h, &["daemon", "stop"]);
    drop(server);
    let _server = start(h);
    run(h, &["approve", "1", "Reviewed"]);
    assert!(failure(h, &["advance", "2"]).contains("not integrated"));
    assert_eq!(run(h, &["runs", "2"]), serde_json::json!([]));
    let result = run(h, &["integrate", "1", "--into", "main", "--commit", &sha]);
    assert_eq!(result["dependents"][0]["task_id"], 2, "{result}");
    wait_phase(h, "2", "submitted");
    let child = run(h, &["inspect", "2"]);
    assert_eq!(child["base"], sha);
    assert_eq!(child["check_status"], "passed");
    assert_eq!(child["dependencies"][0]["task_id"], 1);
    assert!(child["waiting_on"].is_null());
    assert_eq!(run(h, &["waiting"]), serde_json::json!([]));
    assert!(failure(h, &["advance", "2"]).contains("not waiting"));
}

#[test]
fn dependencies_join_multiple_branches_and_chain_without_cycles() {
    let dir = home();
    let h = dir.path();
    let repo = dependency_repo(h);
    let root = repo.to_str().unwrap();
    let _server = start(h);
    sibling(h, "1", "one");
    sibling(h, "2", "two");
    let schedule = |ids| ["run", "builder", "Complete", "--repo", root, "--after", ids];
    assert!(failure(h, &schedule("1,1")).contains("duplicate"));
    assert!(failure(h, &schedule("3")).contains("earlier"));
    assert!(failure(h, &schedule("99")).contains("earlier"));
    assert!(failure(h, &[&["--as", "other"][..], &schedule("1")].concat()).contains("same lead"));
    assert_eq!(run(h, &schedule("1,2"))["task_id"], 3);
    assert_eq!(run(h, &schedule("3"))["task_id"], 4);
    assert_eq!(
        run(h, &["inspect", "3"])["dependencies"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for id in ["1", "2"] {
        run(h, &["approve", id, "ok"]);
    }
    let batch = ["integrate-many", "1", "2", "--into", "main"];
    let preview = run(h, &batch);
    assert_eq!(preview["waiting_tasks"], serde_json::json!([3]));
    assert_eq!(run(h, &schedule("1"))["task_id"], 5);
    let stale = [
        &batch[..],
        &["--confirm", preview["preview_id"].as_str().unwrap()],
    ]
    .concat();
    assert!(failure(h, &stale).contains("preview changed"));
    run(h, &["cancel", "5"]);
    assert!(run(h, &["runs", "3"]).as_array().unwrap().is_empty());
    let merged = run(
        h,
        &[
            &batch[..],
            &["--confirm", preview["preview_id"].as_str().unwrap()],
        ]
        .concat(),
    );
    assert_eq!(merged["dependents"].as_array().unwrap().len(), 1);
    wait_phase(h, "3", "submitted");
    let row = run(h, &["inspect", "3"]);
    assert_eq!(row["base"], merged["integrated"]);
    let tree = Path::new(row["worktree"].as_str().unwrap());
    assert!(tree.join("one").exists() && tree.join("two").exists());
    assert_eq!(run(h, &["inspect", "4"])["waiting_on"], "#3");
    assert!(failure(h, &["--as", "other", "cancel", "4"]).contains("lead"));
    assert_eq!(run(h, &["cancel", "4"])["phase"], "assigned");
    assert!(failure(h, &["advance", "4"]).contains("not waiting"));
    run(h, &["--as", "builder", "start", "4"]);
}

#[test]
fn dependencies_manual_advance_checks_branch_and_preserves_wait_on_full_queue() {
    let dir = home();
    let h = dir.path();
    let repo = dependency_repo(h);
    let _server = start_with(h, &["--max-workers", "1", "--max-queue", "0"]);
    let parent = sibling(h, "1", "one");
    run(
        h,
        &[
            "run",
            "builder",
            "Complete",
            "--repo",
            repo.to_str().unwrap(),
            "--after",
            "1",
        ],
    );
    run(h, &["approve", "1", "Reviewed"]);
    let sha = repo_git(&parent, &["rev-parse", "HEAD"]);
    repo_git(&repo, &["merge", "--ff-only", &sha]);
    repo_git(&repo, &["checkout", "-b", "other"]);
    assert!(failure(h, &["advance", "2"]).contains("target branch"));
    repo_git(&repo, &["checkout", "main"]);
    let busy = dispatch(h, "3", "Wait");
    wait_phase(h, "3", "watching");
    assert!(failure(h, &["advance", "2"]).contains("queue full"));
    assert_eq!(run(h, &["inspect", "2"])["waiting_on"], "#1");
    std::fs::write(busy.join(".finish"), "").unwrap();
    wait_phase(h, "3", "submitted");
    assert_eq!(run(h, &["advance", "2"])["base"], sha);
    wait_phase(h, "2", "submitted");
}

#[test]
fn attach_streams_before_completion_and_keeps_output_ephemeral() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let server = start(h);
    let id = launch(h, "codex", "Hold once");
    wait_phase(h, &id, "watching");
    assert!(failure(h, &["--as", "another", "attach", &id]).contains("lead"));
    let mut attached = Server(
        cli(h)
            .args(["attach", &id, "--json"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = attached.0.stdout.take().unwrap();
    let (send, read) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let value: Value = serde_json::from_str(&line.unwrap()).unwrap();
            if send.send(value).is_err() {
                break;
            }
        }
    });
    let next = || read.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut row = next();
    while row["kind"] != "assistant" {
        row = next();
    }
    assert_eq!(row["text"], "private intermediate");
    assert_eq!(row["task_id"], 1);
    assert_eq!(run(h, &["runs", &id])[0]["phase"], "watching");
    let snapshot = cli(h)
        .args(["--as", "worker", "attach", &id, "--snapshot"])
        .output()
        .unwrap();
    assert!(snapshot.status.success());
    assert!(
        String::from_utf8(snapshot.stdout)
            .unwrap()
            .contains("private intermediate")
    );
    run(h, &["cancel", &id]);
    assert_eq!(next()["text"], "finished");
    reader.join().unwrap();
    assert!(attached.0.wait().unwrap().success());
    assert!(
        !run(h, &["events"])
            .to_string()
            .contains("private intermediate")
    );
    assert!(
        !run(h, &["logs", &id])
            .to_string()
            .contains("private intermediate")
    );
    drop(server);
    let _server = start(h);
    assert!(failure(h, &["attach", &id]).contains("unavailable"));
}

#[test]
fn attach_filters_tool_arguments_and_isolates_attempts() {
    let dir = home();
    let h = dir.path();
    cli_fixture(h);
    let _server = start(h);
    let id = launch(h, "codex", "Signals");
    wait_phase(h, &id, "submitted");
    let snapshot = || {
        let out = cli(h).args(["attach", &id, "--snapshot"]).output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    let data = snapshot();
    assert!(data.contains("command_execution") && data.contains("private first"));
    assert!(!data.contains("private tool") && !data.contains("Signals"));
    run(h, &["revise", &id, "More work"]);
    wait_phase(h, &id, "submitted");
    let latest = snapshot();
    assert!(!latest.contains("private first"));
    assert!(
        latest
            .lines()
            .all(|s| serde_json::from_str::<Value>(s).unwrap()["attempt"] == 2)
    );
}

#[test]
fn conflicts_distinguishes_shared_paths_and_overlapping_lines_without_writes() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let repo = h.join("repo");
    for name in ["shared file", "separate", "insert", "binary"] {
        std::fs::write(repo.join(name), "a\nb\nc\nd\ne\n").unwrap();
    }
    repo_git(&repo, &["add", "."]);
    repo_git(&repo, &["commit", "-m", "baseline"]);
    let _server = start(h);
    let one = sibling(h, "1", "solo");
    let two = sibling(h, "2", "different");
    std::fs::write(one.join("shared file"), "a\nleft\nc\nd\ne\n").unwrap();
    repo_git(&one, &["add", "shared file"]);
    repo_git(&one, &["commit", "-m", "committed edit"]);
    std::fs::write(two.join("shared file"), "a\nright\nc\nd\ne\n").unwrap();
    std::fs::write(one.join("separate"), "first\nb\nc\nd\ne\n").unwrap();
    repo_git(&one, &["add", "separate"]);
    std::fs::write(two.join("separate"), "a\nb\nc\nd\nlast\n").unwrap();
    for tree in [&one, &two] {
        std::fs::write(tree.join("new\npath"), "untracked").unwrap();
        std::fs::write(tree.join("binary"), b"\0binary").unwrap();
        std::fs::write(tree.join("insert"), "a\nb\nnew\nc\nd\ne\n").unwrap();
    }
    let status = || repo_git(&one, &["status", "--porcelain"]);
    let before = status();
    let scan = || run(h, &["conflicts", "--repo", repo.to_str().unwrap()]);
    let report = scan();
    assert_eq!(report["scanned"], 2, "{report}");
    let rows = report["shared"].as_array().unwrap();
    let entry = |path: &str| rows.iter().find(|r| r["path"] == path).unwrap();
    assert_eq!(rows.len(), 5, "{report}");
    assert_eq!(entry("shared file")["risk"], "overlap");
    assert_eq!(entry("shared file")["overlaps"][0]["line"], 2);
    assert_eq!(entry("insert")["overlaps"][0]["after"], true);
    assert_eq!(entry("separate")["risk"], "separate_lines");
    assert_eq!(entry("new\npath")["risk"], "untracked");
    assert_eq!(entry("binary")["risk"], "shared");
    assert_eq!(status(), before);
    assert!(!report.to_string().contains("right"));
    run(h, &["approve", "2", "ok"]);
    let after = scan();
    assert_eq!(after["scanned"], 1);
    assert_eq!(after["shared"], serde_json::json!([]));
}

#[test]
fn attach_opencode_previews_only_visible_assistant_content() {
    let dir = home();
    let h = dir.path();
    fixture(h);
    let _server = start(h);
    let tree = dispatch(h, "1", "Stream Wait");
    wait_phase(h, "1", "watching");
    let mut snapshot = String::new();
    for _ in 0..100 {
        let result = cli(h).args(["attach", "1", "--snapshot"]).output().unwrap();
        assert!(result.status.success());
        snapshot = String::from_utf8(result.stdout).unwrap();
        if snapshot.contains("work in progress") {
            break;
        }
        sleep(Duration::from_millis(50));
    }
    assert!(snapshot.contains("work in progress"), "{snapshot}");
    assert!(!snapshot.contains("private"));
    std::fs::write(tree.join(".finish"), "").unwrap();
    wait_phase(h, "1", "submitted");
}
