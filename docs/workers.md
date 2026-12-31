---
title: "Worker backends"
description: "Choose the worker CLI and pass a model or agent mode for a task."
---

Install the CLI and sign in before first running `jobctl`. The background daemon inherits that shell’s PATH and environment. After changing them, run `jobctl daemon stop` when idle and reopen `jobctl`. The daemon launches the worker. The label in `assign` only routes messages.

```sh
jobctl assign demo worker-a "Review the test fixtures"
jobctl dispatch 1 --repo . --backend amp --model medium
```

v0.4 adds [saved profiles and a searchable model picker](/model-picker). Use `jobctl doctor` to see which executables are visible.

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
| `copilot` | [GitHub Copilot CLI](https://docs.github.com/en/copilot/how-tos/copilot-cli/automate-copilot-cli/run-cli-programmatically) in non-interactive JSON mode | `--model` followed by a Copilot model ID, or `auto` |

Omit `--model` to use the CLI’s configured default. Each CLI manages its own credentials. Commands requiring approval can fail in noninteractive sessions. Review [Copilot permissions](#copilot-permissions) before dispatching. Inspect the worktree for uncommitted edits even after a successful reply.

For OpenCode, jobctl waits for an active session to become idle, then verifies the reply against the original prompt. If the experimental wait endpoint is unavailable, jobctl polls with delays from 150 ms to two seconds. Switching to polling never resends a prompt.

Run `claude --help`, `hermes chat --help` or `amp --help` in the daemon’s environment before first use. Older Hermes builds may lack the required streaming or worktree flags. Amp modes can change the model, tools and prompt together. The mode is set when the thread is created. Amp stores thread history with its service even when the executor is local.

For Pi and Oh My Pi, install the corresponding CLI on the daemon’s PATH and configure a provider in that CLI. Tested with Pi 1.12.0 and OMP 19.9.1. jobctl checks the reported worktree and session ID, waits for Pi’s `agent_settled` or OMP’s terminal `agent_end`, and extracts text from the final assistant message. Keep the saved session available for `answer` and `revise`.

For GitHub Copilot, install [Copilot CLI](https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli) (`brew install copilot-cli`) on the daemon’s PATH and sign in with `copilot login` — an active Copilot plan is required, and organization policy must allow the CLI. Tested with Copilot CLI 1.0.129. jobctl pipes the prompt to Copilot’s non-interactive JSON mode, checks the reported worktree and session ID, and takes the reply from the final assistant message once the run reports success. Follow-up turns resume the saved session with `--resume`. Authentication can also come from the daemon’s environment (`COPILOT_GITHUB_TOKEN`, `GH_TOKEN` or `GITHUB_TOKEN`, as Copilot CLI supports).

A Git worktree separates edits but does not restrict tool access. Review the worker’s permissions before dispatching. [Pi can run commands with the daemon user’s permissions](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/security.md).

## Copilot permissions

**Released v0.4.0** passes `--allow-all-tools` and `--allow-all-paths` on every Copilot turn. This allows access outside the task worktree.

**Unreleased on `main`**, jobctl uses Copilot’s configured permissions by default. A resumed turn must report the saved session ID in the resume event or the result. A missing or conflicting ID fails the turn. Inspect the worktree and session before retrying.

To grant broad access for trusted work, stop the idle daemon and run `jobctl serve --copilot-allow-all-tools-and-paths` in a dedicated terminal. This applies to **every Copilot turn** handled by that daemon, including retries and follow-ups across projects. Check the setting with `jobctl doctor` in another terminal. To remove the grants, stop the idle daemon and restart normally. Automatic starts omit both flags.
