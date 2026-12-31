---
title: "Your first handoff"
description: "Assign, answer, approve and recall a task in one terminal without model calls."
---

[Install jobctl](/install) and follow these steps in one terminal. The default label `codex` becomes the lead. Using that label does not launch Codex.

## 1. Create an isolated workspace

Start a subshell so your usual settings return automatically when you exit. A fresh database keeps the example IDs predictable.

```sh
sh
export JOBCTL_HOME="$(mktemp -d /tmp/jobctl.XXXXXX)"
```

## 2. Assign and start

The first assignment starts the daemon in the background. Run each command at the same prompt.

```sh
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

Run `jobctl` to inspect the timeline. Press **q** to return to the prompt, then stop the demo daemon and exit the subshell.

```sh
jobctl daemon stop
exit
```

The demo data stays in the temporary directory until it is removed.
