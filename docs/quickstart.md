---
title: "Your first handoff"
description: "Assign, answer, approve and recall a task using two terminals and no model calls."
---

Use macOS or Linux with Git and stable Rust. SQLite and full-text search come bundled. This walkthrough uses a fresh temporary directory so the example IDs work and your regular board stays untouched.

## 1. Start the daemon

In terminal A, clone the repository or start in an existing checkout and skip the first two commands.

```sh
git clone https://github.com/cjs675/jobctl.git
cd jobctl
cargo build --locked
export JOBCTL_HOME="$(mktemp -d /tmp/jobctl.XXXXXX)"
printf 'export JOBCTL_HOME=%s\n' "$JOBCTL_HOME"
./target/debug/jobctl serve
```

Wait for `jobctl listening`. Copy the **printed export line** into terminal B in the same checkout. It points both terminals at the same private directory.

## 2. Assign and start

In terminal B, run the remaining commands. The default label `codex` becomes the lead when you assign the task. Using that label does not launch Codex.

```sh
export PATH="$PWD/target/debug:$PATH"
jobctl assign demo worker-a "Investigate the balance cache"
jobctl --as worker-a inbox
jobctl --as worker-a start 1
```

## 3. Ask for a decision

```sh
jobctl --as worker-a ask 1 "Which cache should I trace?"
jobctl board demo
jobctl answer 1 "Trace the spot balance cache"
```

The board shows task 1 as `blocked` while it waits for an answer. Answering returns it to `running`.

## 4. Review and find the result

```sh
jobctl --as worker-a submit 1 "Reproduced stale balances after refresh"
jobctl history 1
jobctl read 5
jobctl ack 5
jobctl approve 1 "Reproduction confirmed"
jobctl board demo
jobctl recall demo "stale balances"
```

The board now shows `approved`. The search still finds the submission after acknowledgement. Here `1` is the task ID and `5` is the submission event ID. Use the IDs returned by your own commands on a populated board.

Open `jobctl ui` in terminal B to inspect the timeline. Press **q** to quit. Stop the daemon with **Ctrl+C** in terminal A. Run `unset JOBCTL_HOME` in both terminals to return to the default store. The demo data stays in the temporary directory until it is removed.
