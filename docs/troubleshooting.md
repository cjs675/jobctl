---
title: "Troubleshooting"
description: "Recover a stalled turn or disconnected client without duplicating work."
---

## Daemon unavailable

Run `jobctl daemon status` to check the daemon without starting it. Run `jobctl daemon start` to start it, or `jobctl serve` to see foreground logs. Compare `JOBCTL_HOME` across clients. All clients must use the same private directory (mode 700). Use a short path to stay within the Unix socket length limit.

After an upgrade or a change to your worker PATH, let active turns finish. Run `jobctl daemon stop`, then `jobctl` with the same home. For v0.1, press **Ctrl+C** in the original foreground terminal to stop it. Database upgrades preserve backend and session IDs. Runs created before backend selection was available keep OpenCode.

## Dispatch rejected

Check `jobctl board` and `jobctl history TASK`. Only the lead can dispatch, and only from `assigned`. For a repository error, verify the path relative to the client and run `git -C PATH rev-parse --verify HEAD`. An empty repository needs its first commit.

If the client disconnects during a write, inspect history before retrying. With v0.4, use a separate [request ID](/lifecycle#prevent-duplicate-requests) for each assignment and dispatch.

## Worker queue full

Check `jobctl daemon status` and `jobctl runs`. A turn already marked `queued` will start on its own. If the daemon explicitly rejected your request, retry it after a worker submits, blocks or fails. A rejected dashboard launch creates no task. A rejected answer or revision leaves its original event available for review.

On `main`, a failed check can leave a task blocked with `Worker queue full` if its [automatic repair](/cli#automatic-verification) would exceed the queue limit. The repair budget stays intact. When capacity frees up, answer the question on Board or Inbox, or run `jobctl answer 42 "Fix the failed check and resubmit"` with the actual task ID. This starts another paid turn.

To change the [worker limits](/cli#worker-limits), wait for queued and active turns to finish, then restart the daemon with the new settings. If a worker is stuck, inspect its worktree and session before taking action.

## Too many waiting clients

Each dashboard, live monitor or v0.4 log follower holds a subscription. These connections and `inbox --wait` share 64 slots so other clients can still send work or check status. Close an unused dashboard or cancel an inbox wait, then reconnect. For a one-time snapshot use `jobctl inbox` or `jobctl live --json`.

## Run stopped progressing

On v0.4, run `jobctl doctor` and `jobctl inspect TASK` first. Check [worker limits](/cli#worker-limits) if your backend is queued while other slots are free. All backends have a configurable timeout. See [cancel or recover](/lifecycle#cancel-or-recover) before retrying.

Check `jobctl runs TASK` for the phase, worktree and session. Verify the CLI is on the daemon's PATH, signed in and able to run with its configured permissions. Inspect pending approvals and local changes before doing more work.

- **OpenCode** checks the latest 100 messages every five seconds for the prompt ID. Restarting jobctl resumes monitoring acknowledged prompts.
- **Other backends** have a one-hour timeout per turn. Only the final reply enters history. If the daemon loses a subprocess stream, it reports the failure on restart and leaves the task blocked. It never automatically resends a prompt whose outcome is uncertain.

## Failed run

Inspect the saved session and worktree first. If manual follow-up is appropriate, the lead can use `jobctl answer TASK "Continue manually from the existing worktree"`. The worker can then finish the work and use `jobctl --as LABEL submit TASK "Summary" --report REPORT.md`. An answer to a failed run does not launch another process.
