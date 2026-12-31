---
title: "Troubleshooting"
description: "Recover a stalled turn or disconnected client without duplicating work."
---

## Daemon unavailable

Run `jobctl daemon status` to check the daemon without starting it. Run `jobctl daemon start` to start it, or `jobctl serve` to see foreground logs. Compare `JOBCTL_HOME` across clients. All clients must use the same private directory (mode 700). Use a short path to stay within the Unix socket length limit.

After an upgrade or a change to your worker PATH, let active turns finish. Run `jobctl daemon stop`, then `jobctl` with the same home. For v0.1, press **Ctrl+C** in the original foreground terminal to stop it. Database upgrades preserve backend and session IDs. Runs created before backend selection was available keep OpenCode.

## Dispatch rejected

Check `jobctl board` and `jobctl history TASK`. Only the lead can dispatch, and only from `assigned`. For a repository error, verify the path relative to the client and run `git -C PATH rev-parse --verify HEAD`. An empty repository needs its first commit.

If the client disconnects during a write, inspect history before retrying. Assignments have no deduplication key.

## Run stopped progressing

Check `jobctl runs TASK` for the phase, worktree and session. Verify the CLI is on the daemon's PATH, signed in and able to run with its configured permissions. Inspect pending approvals and local changes before doing more work.

- **OpenCode** checks the latest 100 messages every five seconds for the prompt ID. Restarting jobctl resumes monitoring acknowledged prompts.
- **Other backends** have a one-hour timeout per turn. Only the final reply enters history. If the daemon loses a subprocess stream, it reports the failure on restart and leaves the task blocked. It never automatically resends a prompt whose outcome is uncertain.

## Failed run

Inspect the saved session and worktree first. If manual follow-up is appropriate, the lead can use `jobctl answer TASK "Continue manually from the existing worktree"`. The worker can then finish the work and use `jobctl --as LABEL submit TASK "Summary" --report REPORT.md`. An answer to a failed run does not launch another process.
