---
title: "Worker backends"
description: "Choose the worker CLI and pass a model or agent mode for a task."
---

Install the CLI and sign in before first running `jobctl`. The background daemon inherits that shell’s PATH and environment. After changing them, run `jobctl daemon stop` when idle and reopen `jobctl`. The daemon launches the worker. The label in `assign` only routes messages.

```sh
jobctl assign demo worker-a "Review the test fixtures"
jobctl dispatch 1 --repo . --backend amp --model medium
```

The v0.4 development build adds [saved profiles and a searchable model picker](/model-picker). Use `jobctl doctor` to see which executables are visible.

Use the returned task ID. Replace `amp` with any backend below and adapt or drop the model override. OpenCode is the default.

| Backend | Interface | Model selection |
| --- | --- | --- |
| `opencode` | OpenCode 2.7 session API | `--model provider/model` |
| `codex` | Codex CLI `exec` and `exec resume` with workspace-write sandbox | `--model` followed by a Codex model ID |
| `agy` | Antigravity CLI with streaming JSON, `--sandbox` and `--mode accept-edits` | `--model` followed by a name from `agy models` |
| `claude` | [Claude Code](https://code.claude.com/docs/en/cli-reference) in print mode with `acceptEdits` | `--model` followed by a Claude alias or ID |
| `hermes` | [Hermes Agent](https://github.com/NousResearch/hermes-agent/blob/main/hermes_cli/_parser.py) with `chat --query-file - --format stream-json --in DIR` | `--model` followed by a model for your configured provider |
| `amp` | [Amp](https://ampcode.com/news/streaming-json) in execute mode with a private thread and local executor | `--model` selects an **agent mode**, such as `medium`. See `amp --help` for choices. |
| `pi` | [Pi coding agent](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/json.md) in JSON mode | `--model provider/model` or a Pi model pattern |
| `omp` | [Oh My Pi](https://github.com/can1357/oh-my-pi/blob/main/docs/cli-reference.md) in JSON mode | `--model provider/model` or a configured OMP role |

Omit `--model` to use the CLI’s configured default. Each CLI manages its own credentials. jobctl never adds flags to skip permissions. In noninteractive sessions, commands requiring approval can fail. Inspect the worktree for uncommitted edits even after a successful reply.

On the development branch, jobctl waits for an active OpenCode session to become idle, then verifies the reply against the original prompt. If the experimental wait endpoint is unavailable, jobctl polls with delays from 150 ms to two seconds. Switching to polling never resends a prompt.

Run `claude --help`, `hermes chat --help` or `amp --help` in the daemon’s environment before first use. Older Hermes builds may lack the required streaming or worktree flags. Amp modes can change the model, tools and prompt together. The mode is set when the thread is created. Amp stores thread history with its service even when the executor is local.

For Pi and Oh My Pi, install the corresponding CLI on the daemon’s PATH and configure a provider in that CLI. Tested with Pi 1.12.0 and OMP 19.9.1. jobctl checks the reported worktree and session ID, waits for Pi’s `agent_settled` or OMP’s terminal `agent_end`, and extracts text from the final assistant message. Keep the saved session available for `answer` and `revise`.

A Git worktree separates edits but does not restrict tool access. Review the worker’s permissions before dispatching. [Pi can run commands with the daemon user’s permissions](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/security.md).
