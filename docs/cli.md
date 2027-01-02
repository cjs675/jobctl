---
title: "CLI reference"
description: "Look up commands by participant and distinguish task IDs from event IDs."
---

Run `jobctl COMMAND --help` for argument details. Use `--home DIR` to override `JOBCTL_HOME`, `--as LABEL` to choose a participant (default `codex`) and `--json` for structured output. Piped output already uses JSON. Errors go to stderr with a nonzero exit code.

The [worker lifecycle](/lifecycle), [profiles and picker](/model-picker) and [Git review commands](/review#review-from-jobctl) below are new in v0.4.

## Local commands

Run `jobctl` to open the dashboard. The first command that needs the daemon starts it in the background. Commands sharing a `JOBCTL_HOME` reuse that daemon. Press **q** to close the dashboard while workers continue. Press **Ctrl+C** twice within two seconds in the dashboard to stop the shared daemon and exit when idle.

Use `--no-start` in scripts that should fail if the daemon is unavailable. Help, version, themes, daemon status and stop never start a daemon. An explicit `daemon start` always requests startup.

| Command | Purpose |
| --- | --- |
| `perf [--watch]` | [View daemon performance](/lifecycle#monitor-daemon-performance) once or once a second (v0.4) |
| `doctor [--repo DIR]` | Check Git, daemon version, worker paths, SQLite integrity and project configuration. Reports suggested fixes without starting the daemon, migrating data or running configured commands (v0.4). |
| `daemon start` | Start the daemon in the background or reuse the running one |
| `daemon status` | Show daemon state, PID, version and [worker capacity](#worker-limits) |
| `daemon stop` | Stop the daemon once queued and active worker turns have finished. If any remain, the command exits with an error. |
| `serve` | Run in the foreground for debugging or a service manager |
| `ui` | Open the dashboard, also the default in a terminal |
| `update` | [Check stable releases](/install#check-for-updates). Homebrew users can add `--install` or set `--auto on` or `--auto off` (v0.4). |
| `theme [NAME]` | List or save themes, even with the daemon stopped |

## Worker limits

With **jobctl 0.3 or later**, one daemon shares its worker slots across all projects and backends in the same `JOBCTL_HOME`. The defaults allow four automatic turns at once and 32 more waiting. Manual handoffs such as `assign` and `start` use no slots.

To run at most two turns and keep up to eight waiting, let existing work finish, then run the following commands.

```sh
jobctl daemon stop
JOBCTL_MAX_WORKERS=2 JOBCTL_MAX_QUEUE=8 jobctl daemon start
jobctl daemon status
```

| Environment variable | Foreground flag | Range | Default |
| --- | --- | --- | --- |
| `JOBCTL_MAX_WORKERS` | `--max-workers` | 1–128 | 4 |
| `JOBCTL_MAX_QUEUE` | `--max-queue` | 0–10,000 | 32 |

With v0.4, use `JOBCTL_BACKEND_LIMITS=codex=2,opencode=1` or `serve --backend-limit codex=2,opencode=1` to limit specific workers to 1–128 active turns each. Global limits still apply. A saturated backend lets the next eligible worker go first. Set `JOBCTL_TIMEOUT` (1–604800 seconds, default 3600) or `--timeout` for execution including preparation, excluding queue time. `JOBCTL_STALL_AFTER` or `--stall-after` (positive seconds, default 300) flags quiet turns for inspection.

The daemon reads these settings at startup. Export them in your shell profile to apply them to future automatic starts. Connecting to a running daemon leaves its settings unchanged. A foreground daemon accepts the same settings as flags, for example `jobctl serve --max-workers 2 --max-queue 0`. Zero waiting slots means a busy daemon rejects new turns immediately.

- A slot covers worktree preparation and the worker turn. Submission, a question or failure frees it for the oldest waiting turn. Answers and revisions that resume a worker join the same queue in the order accepted.
- `jobctl runs` shows the phase. A task can be marked `running` on Board while its run is still `queued`. A new worktree appears only when preparation starts.
- A `worker queue full` error leaves assignments, history and read receipts unchanged. [Check capacity and retry](/troubleshooting#worker-queue-full). These limits do not cap total spending.
- Accepted turns survive a restart. The daemon handles interrupted work before new launches and keeps queued turns even if the new limit is smaller. It never resends a prompt with uncertain delivery.

`jobctl daemon status --json` reports `active`, `queued`, `max_workers` and `max_queue` while the daemon is running. After a restart with lower limits, these counts can temporarily exceed the new limits while previously accepted work drains.

## Task commands

The participant who assigns the task is its lead. Use a distinct worker label per concurrent assignment.

| Participant | Command |
| --- | --- |
| Lead | `assign PROJECT WORKER TITLE [--spec FILE]` |
| Lead | `dispatch TASK [--repo DIR] [--backend NAME] [--model MODEL]` |
| Worker | `start TASK` |
| Worker | `ask TASK QUESTION` |
| Lead | `answer TASK ANSWER` |
| Worker | `submit TASK SUMMARY [--report FILE]` |
| Lead | `revise TASK FEEDBACK` |
| Lead | `approve TASK DECISION` |

Quote text containing spaces. Messages including attachments have a 256 KiB limit. OpenCode prompts must also fit a 120,000-byte JSON argument. `--harness` is an alias for `--backend`.

## Worker lifecycle commands

| Command (v0.4) | Purpose |
| --- | --- |
| `profile set NAME --backend NAME [--model ID]` | Save a reusable choice in this jobctl home |
| `profile list` or `profile remove NAME` | Show or remove saved choices |
| `dispatch TASK --profile NAME` or `dispatch TASK --pick` | Use a profile or open the interactive picker. Both accept `--repo DIR`. |
| `inspect TASK` | Show routing, worktree and the last 100 attempts |
| `logs TASK [--follow]` | Read or follow phase changes |
| `cancel TASK` | Request a stop and keep files |
| `retry TASK --confirm` | Start a new attempt after a cancellation or failure |
| `events [--project NAME] [--after ID] [--follow]` | Replay task and worker metadata or follow in JSON Lines |
| `stats [--week] [--project NAME] [--by backend\|model\|project]` | Aggregate timing, outcomes and available usage |
| `diff TASK` | Preview tracked changes and list untracked paths |
| `verify TASK -- COMMAND ...` | Execute a check directly in a trusted worker checkout |
| `integrate TASK --into BRANCH --commit SHA` | Fast-forward to a reviewed commit after approval |
| `integrate-many TASK TASK ... --into BRANCH [--confirm PREVIEW_ID]` | [Preview and combine approved branches](/review#combine-parallel-branches) with optional checks |
| `cleanup [TASK] --dry-run [--older-than DAYS]` | Preview eligibility for worktree removal |
| `gc [TASK] [--older-than DAYS]` | [Preview worktree disk use](/review#retire-a-worktree). Use `--repo DIR` to include unrecognized worktrees, or `gc TASK --confirm` to remove one eligible checkout. |
| `cleanup TASK --confirm [--older-than DAYS]` | Remove one clean, approved, integrated worktree |

For automated callers, use [`--request-id ID`](/lifecycle#prevent-duplicate-requests) with `assign`, `run` or noninteractive `dispatch`.

## Monitoring and search

**New in v0.5.0.** Use [`attach TASK [--snapshot]`](/lifecycle#attach-to-a-worker) to follow one worker attempt and [`conflicts [--repo DIR] [--watch]`](/review#check-for-overlapping-edits) to compare open worktrees. Both support JSON Lines with `--json`.

| Command | Returns or changes |
| --- | --- |
| `board [PROJECT]` | Latest 100 tasks, also the default when stdout is redirected |
| `live` | Fullscreen activity for all projects. Use `live --json` or redirect stdout for one snapshot of open tasks and recent events. |
| `runs [TASK]` | Up to 100 tracked runs, including branch, path and session |
| `history TASK` | Event IDs and previews for one task |
| `inbox [--wait SECONDS]` | Up to 50 unread events, oldest first. Wait up to 86,400 seconds. An empty timeout returns `[]`. |
| `read EVENT` | Full message and any attachment |
| `ack EVENT` | Mark a received event read and keep its history |
| `recall PROJECT QUERY` | Up to five ranked snippets containing all search terms |

## Project worker roles

Run `jobctl init` in a repository to create `jobctl.toml` at its root. This preserves an existing file. Review the settings before using a checkout you did not create.

```toml
[project]
name = "store"
default_branch = "main"

[workers.builder]
backend = "codex"
# model = "your-model"

[workers.reviewer]
backend = "claude"

[verify]
commands = [["cargo", "fmt", "--check"], ["cargo", "test"]]
```

```sh
jobctl run builder "Implement pagination" --spec plan.md --request-id pagination-1
jobctl verify 1 --configured
```

Both `init` and `run` accept `--repo DIR`. The role name becomes the worker label. `run` resolves the repository HEAD, checks the optional branch guard and submits assignment and dispatch together. Omit the model to use worker defaults. Unknown settings fail validation. Daemon limits still apply across projects.

Checks only run on explicit request. Review the target repository's commands and trust the code being tested first. Each list contains an executable and its arguments. Checks run directly in the worker checkout and stop at the first failure. The worker's copy of the configuration cannot choose these commands.

### Task dependencies

**New in v0.5.0.** Use `--after` to schedule a project role behind one or more existing tasks. For example, if tasks 1 and 2 implement the API and UI, schedule the integration tests before merging either branch.

```sh
jobctl run builder "Test pagination end to end" --after 1,2
jobctl waiting
jobctl inspect 3
```

Substitute your task IDs. The prerequisites must be distinct, earlier worker runs or waiting tasks with the same lead, repository and project. Each task can name up to 64 parents. Dependencies point only to older tasks, so cycles are impossible. Add `--auto-verify` to save the [verification plan](#automatic-verification) with the role and model.

Waiting assignments appear on the board and in `jobctl waiting [PROJECT]`. They survive restarts without creating a worktree, using a queue slot or starting a paid turn. Use `jobctl inspect TASK` to see the target branch and parent states. A failed, cancelled or blocked parent holds its dependents until you resolve it and approve the result.

**Integrating a prerequisite can start paid work.** `jobctl diff` and batch previews list the waiting tasks that could start. A changed list invalidates a batch confirmation. A successful `jobctl integrate`, confirmed [batch integration](/review#combine-parallel-branches) or dashboard integration checks each directly dependent task. Approval and previews alone leave it waiting. Once all parents are approved, their branch tips and the original base must be ancestors of the current HEAD on the saved target branch. Existing parent worktrees must be clean. The worker starts from that exact HEAD under normal queue limits. Integration results include queued tasks and reasons for remaining waits.

After a manual Git merge, an earlier integration, or a full queue, run `jobctl advance 3` to check the prerequisites and dispatch if ready. Keep the parent branches until the task starts. Squash merges and rebases can break the ancestry check. A failed check leaves the assignment waiting. There is no background polling.

To withdraw a waiting launch, run `jobctl cancel 3`. This removes its prerequisites and automatic checks and returns it to an ordinary assignment. Once dispatched, the usual [worker cancellation rules](/lifecycle#cancel-or-recover) apply.

### Automatic verification

**New in v0.5.0.** Finish active work and stop the old daemon before upgrading. The first start [backs up the database](/install#automatic-pre-migration-backups) and migrates to schema 12. The v0.4.0 binary cannot open schema 12.

To check each submission from the builder above, replace the existing verification section in `jobctl.toml` with this one.

```toml
[verify]
commands = [["cargo", "fmt", "--check"], ["cargo", "test"]]
automatic = true
max_retries = 2
```

Review the commands and the code they will run. Start the task with explicit permission to execute checks and spend model credits on repairs.

```sh
jobctl run builder "Implement pagination" --auto-verify
jobctl inspect 1
```

Use the returned task ID. The flag enables checking for this task, including later worker answers and revisions. Setting `automatic = true` makes `run` refuse launches without the flag. Omit that setting to keep it optional. Ordinary dispatch and dashboard launches do not load project checks.

The daemon saves the command lists at launch. It runs them in order with its own permissions and environment after a worker submits, within the same worker slot and turn timeout. Checks require a clean checkout and stop on failure, a changed HEAD or a dirty worktree. Ignored files are excluded from the cleanliness check. A worker question goes straight to the lead.

Failed checks can start a paid revision in the same session. `max_retries` allows 0–5 automatic repairs across the entire task, default 0. The last 2 KiB each of stdout and stderr from a failed command can enter local history and the next worker prompt. Avoid commands that print secrets. When the budget runs out the task blocks for the lead. Cancellation, timeout, a missing executable or a daemon restart during checks stops the loop. Inspect the worktree before retrying.

On `main`, if a repair would exceed the queue limit, the task blocks and keeps its remaining repair budget. Use `jobctl answer` when capacity frees up.

The board shows check status. `inspect --json` includes `repairs`, `max_retries` and each attempt's `check_status` and `check_commit`. A pass applies to the recorded commit. Compare it with `jobctl diff` before approval. Passing checks leaves the task submitted for human review and never merges changes.

## Connect an MCP client

Configure a trusted client to launch `jobctl mcp` over stdio. Use an absolute executable path if the client does not inherit your shell's PATH.

```json
{
  "mcpServers": {
    "jobctl": {
      "command": "jobctl",
      "args": ["--as", "reviewer", "mcp"]
    }
  }
}
```

The server exposes seven read tools by default. Use `jobctl_board` and `jobctl_inspect` for task status, `jobctl_history`, `jobctl_read` and `jobctl_inbox` for messages, and `jobctl_stats` and `jobctl_events` for measurements. Results include JSON text and a structured `data` field.

Append `--allow-handoffs` to enable `jobctl_assign`, `jobctl_start`, `jobctl_ask`, `jobctl_submit` and `jobctl_ack` for manual work as the configured participant. The server exposes no worker launch, approval, shell or Git actions. Normal daemon auto-start applies unless you pass `--no-start`.

Participant labels route work. A connected client can read all projects, messages, paths and session metadata in the selected home. Use a separate private `--home` to isolate data. Treat worker messages as untrusted input.
