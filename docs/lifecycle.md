---
title: "Manage worker turns"
description: "Find a quiet worker, stop a turn, recover safely and measure the work."
---

<Note>
  These features are new in v0.4. Before upgrading an existing home, finish active work and stop the old daemon. The first start automatically snapshots the database to `backups/` in that home, then migrates SQLite to schema 10; a failed snapshot blocks the migration. Older binaries cannot open that database. See [automatic pre-migration backups](/install#automatic-pre-migration-backups) to restore a snapshot.
</Note>

## Monitor daemon performance

Run `jobctl perf` for a snapshot or `jobctl perf --watch` for one sample per second. Use `--json` for JSON Lines or `--no-start` to observe an existing daemon only. Press **Ctrl+C** to exit the watcher.

The report shows worker slots, queue depth, oldest queued age and logical SQLite file size. CPU and resident memory come from the local `ps` command for the daemon process alone. Unavailable measurements are null. Each latency window holds the latest 128 requests of its kind since daemon startup. Median and 95th-percentile microseconds cover request handling inside the store, excluding socket and mailbox wait, Git worktree setup, model runs and terminal drawing. Dispatch measures admission and workspace measures dashboard snapshots. Performance requests do not add samples.

## Find out what happened

```sh
jobctl doctor --repo .
jobctl inspect 42
jobctl logs 42 --follow
```

Replace 42 with your task ID. `doctor` checks Git, the client, daemon and executable paths without starting the daemon or sending a prompt. While the daemon is running, `--json` also shows the database version, capacity, timeout and backend limits. When stopped, executable discovery uses your shell's PATH. A discovered CLI may still need login or configuration.

`inspect` shows the current route, worktree, session and newest 100 attempts in chronological order. A task can have multiple attempts. Each dispatch, automatic answer, revision or retry starts a new one. A queued attempt has no start time yet.

In **Runs**, press **Enter** for a snapshot and **r** to refresh. A quiet turn has had no observed activity for the configured interval. CLI events and changes to the OpenCode message list are activity signals. A long tool call can look quiet. This signal alone never stops the worker.

`logs` shows up to 1,000 phase transitions from the start of the task. Add `--follow` to drain history and wait for updates, including future attempts. With `--json` or a pipe each line is a JSON object. **Ctrl+C** stops the follower. Logs omit prompts, reports and tool output. Read the final event with `history` and `read` for failure details.

## Attach to a worker

**Unreleased on `main`.** Once preparation starts, the task lead or worker can run `jobctl attach 1` to see recent output and follow that attempt until it ends. Press **Ctrl+C** to detach while work continues. Run the command again for a retry or revision.

Use `jobctl attach 1 --snapshot --json` for a one-time read. Piped output also uses JSON Lines. Each record includes `task_id`, `attempt`, `seq`, `kind`, `text` and `truncated`. Gaps in sequence numbers indicate missed records.

The daemon keeps the latest 32 records per attempt in memory, capped at 2,048 bytes of text each. Older completed attempts can be evicted. Restarting the daemon clears these buffers. Use `jobctl history 1` for saved events.

Workers report phases and replies. Intermediate assistant text and tool activity depend on the backend. The feed omits raw tool arguments and reasoning fields. Assistant text can still contain sensitive information. Participant labels are local conventions, not authentication.

## Export local telemetry

```sh
jobctl events --project demo --after 0 --json
jobctl events --project demo --after 123 --follow --json
```

`jobctl telemetry` is an alias for `jobctl events`. A snapshot returns up to 1,000 rows in an array. Follow mode drains every page and streams one JSON object per line when piped or run with `--json`. Save the last processed `id` and use it as the exclusive cursor for that home and filter. Stop with **Ctrl+C**. Reconnect after daemon restarts.

Version 1 records include Unix milliseconds, project, task ID and kind. `task.*` tracks messages and decisions. `turn.*` tracks worker phases by attempt, backend and model. Sum only terminal turn rows for measured timing, usage and cost. Missing measurements are null. The stream excludes titles, message bodies, paths and session IDs. Project and model labels remain visible. Nothing is sent off this machine by jobctl.

### Worker signals

`turn.first_response` marks the first observed assistant text event from Codex, Claude, Amp, Hermes or Agy. Its `elapsed_ms` measures time since the attempt started preparing, including worktree setup. Some CLIs only send complete messages. This timing can differ from provider token latency.

`turn.tool_completed` counts observed Codex command, MCP call and web search completions. The stream records timing without tool names, arguments or output. `inspect` and `stats` summarize the observations. Missing signals remain null, including for unsupported workers and older attempts.

## Cancel or recover

```sh
jobctl cancel 42
jobctl inspect 42
jobctl history 42
```

Only the lead can cancel or retry. A queued turn is cancelled immediately. Active turns first report `cancelling`. jobctl asks the local process group to terminate, waits up to one second for its leader, then forces termination if the leader is still running. For an OpenCode prompt it requests a session interrupt. External jobs, detached processes and remote inference may continue. Check the session and worktree before repeating work.

Cancellation blocks the task and keeps its worktree if one was created. A timeout has phase `failed` and attempt outcome `timeout`. After cancellation or failure, choose one path.

- **Retry automatically.** Run `jobctl retry 42 --confirm` to replay the same input using the saved backend, model, branch and session when available. This creates a new attempt and can duplicate changes or charges. On Runs, open the snapshot and press **R** then **y** to retry, or **x** then **y** to cancel a running turn. A changed attempt invalidates the confirmation.
- **Continue manually.** Run `jobctl answer 42 "Finish manually in the existing worktree"` and have the worker submit a report. This path starts no process. An answer to an ordinary worker question still resumes its session automatically.

A restart resumes monitoring acknowledged OpenCode turns. A lost CLI stream or uncertain delivery requires manual inspection. jobctl never automatically replays those prompts.

## Prevent duplicate requests

```sh
jobctl assign demo reviewer "Review the cache" --request-id cache-17
jobctl dispatch 42 --repo . --profile fast --request-id cache-17-run
```

Use separate IDs for assignment and dispatch. Retrying the identical request as the same participant returns the original receipt, even after a restart. The resolved repository, commit, backend and model are part of dispatch identity. Changed input with the same key is rejected. Use `inspect` for current state. Keys and their resolved requests and receipts persist in the local database, including any attached specification.

## Compare attempts

Stats use a separate read-only SQLite connection. Each report sees a consistent snapshot while workers continue writing. Up to eight reports can wait behind the active query. If the reader is busy, retry shortly. These reports are excluded from the writer latency window in `jobctl perf`.

```sh
jobctl stats
jobctl stats --project demo --by model --json
jobctl stats --week --by project
```

Stats aggregate automatic attempts by backend, project or backend and requested model. Empty model names mean CLI defaults. A submission counts a worker response, even if the lead later asks for revisions. Timeouts are included in failures. Queue and execution averages use measured intervals in milliseconds. Timestamps ending in `_ms` on attempts and log entries are Unix milliseconds.

Use `--week` for a rolling seven days by queue time. Undated attempts are excluded. Each group counts distinct tasks, attempts, approvals and revision requests. Decisions are attributed to the selected turns even if made later. `agent_ms` sums measured run durations, so concurrent turns can exceed wall time. `human_wait_ms` sums completed waits from questions and submissions to the next answer, revision or approval. Open waits are excluded. `cost_per_approval_usd` divides the group’s spend by approvals only when all attempts are priced and at least one was approved.

Token and USD totals include only fields supplied by supported worker result events. Check `metered_attempts` and `priced_attempts` before comparing totals. Missing measurements remain null. Older databases contribute their last run snapshot without invented timing or cost. No telemetry service or separate database is required.

After a submission, [review the changes and clean up the worktree](/review).
