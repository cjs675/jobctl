---
title: "Parallel worktrees"
description: "Send independent tasks to two workers from the same checkout."
---

Install and authenticate your chosen worker CLIs before running `jobctl`. Dispatch, answers and revisions can spend model credits. Use a trusted repository. A worktree isolates files while the worker retains the permissions of its CLI. jobctl asks workers to commit locally and avoid pushes and merges. Review their changes before integrating.

## Choose the starting commit

Run these commands in the repository you want to work on. Each dispatch pins the repository's current HEAD. Commit any changes the workers need, and keep HEAD unchanged between dispatches if they should share a base.

```sh
git status --short
git rev-parse HEAD
jobctl assign demo worker-a "Trace cache invalidation and write a report"
jobctl assign demo worker-b "Add a regression test for stale balances"
```

To include acceptance criteria, append `--spec SPEC.md` to an assignment. jobctl copies the file into the event. Editing the original later leaves that event unchanged.

## Launch the workers

Replace 1 and 2 with the task IDs above. Use backends you already have configured. Both tasks can use the same backend.

```sh
jobctl dispatch 1 --repo . --backend opencode
jobctl dispatch 2 --repo . --backend codex
jobctl runs
git worktree list
```

Use `jobctl daemon status` to check [available worker slots](/cli#worker-limits). If both slots and the waiting queue are full, an unsuccessful dispatch leaves the assignment available for retry. A queued worker starts automatically when a slot opens.

Each run gets a sibling directory and an `exp/jobctl-*` branch. Compare the base commits and inspect the worktree paths in Runs. The original checkout keeps its uncommitted changes.

## Wait for results

```sh
jobctl inbox --wait 300
jobctl history 1
jobctl runs 1
```

The inbox returns immediately if anything is unread. Otherwise it waits up to five minutes. A waiting client can notify its caller, but an idle chat still needs a new turn to inspect the inbox. Keep a terminal on the dashboard for live updates.

Dispatch is available to the lead only while a task is `assigned`. For an existing agent session, have the worker use `start` and `submit` directly instead.
