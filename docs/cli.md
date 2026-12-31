---
title: "CLI reference"
description: "Look up commands by participant and distinguish task IDs from event IDs."
---

Run `jobctl COMMAND --help` for argument details. Use `--home DIR` to override `JOBCTL_HOME`, `--as LABEL` to choose a participant (default `codex`) and `--json` for structured output. Piped output already uses JSON. Errors go to stderr with a nonzero exit code.

## Local commands

| Command | Purpose |
| --- | --- |
| `serve` | Run the foreground daemon |
| `ui` | Open the dashboard, also the default in a terminal |
| `theme [NAME]` | List or save themes, even with the daemon stopped |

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

## Monitoring and search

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
