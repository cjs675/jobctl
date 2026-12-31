# jobctl

[![Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/cjs675/jobctl/actions/workflows/ci.yml)

Local, model-agnostic development orchestration. One lead can assign work to several agents, answer questions, review submissions and search their history. Agents can use the CLI directly or run in isolated Git worktrees through OpenCode, Antigravity CLI (agy), Codex CLI, Claude Code, Hermes Agent, Amp, Pi or Oh My Pi.

![The jobctl dashboard showing a worker report, event history and the animated Runs view](docs/images/dashboard.gif)

## Documentation

[Read the hosted guides](https://docs.jobctl.systems) or browse the source below.

Start with [your first handoff](docs/quickstart.md) to try the full workflow in a temporary store without model credits.

| Manage work | Reference |
| --- | --- |
| [Terminal dashboard](docs/dashboard.md) | [Worker backends and models](docs/workers.md) |
| [Parallel worktrees](docs/worktrees.md) | [CLI commands](docs/cli.md) |
| [Review and integrate](docs/review.md) | [Troubleshooting](docs/troubleshooting.md) |

## Start the daemon

Build with recent stable Rust on macOS or Linux. SQLite and FTS5 are bundled. For automatic dispatch, install and sign in to the chosen worker CLI on the daemon’s PATH. The manual workflow needs no model credentials.

```sh
cargo build --locked
./target/debug/jobctl serve
```

In another terminal in this checkout, run `export PATH="$PWD/target/debug:$PATH"`. Use the task and event IDs returned by the commands below. Examples assume a fresh database.

## Terminal dashboard

With the daemon running, open `jobctl` or `jobctl ui` in a second terminal. Use `jobctl --as worker-b ui` to see another participant’s inbox. The [Ratatui](https://ratatui.rs/) dashboard refreshes every two seconds and displays Markdown reports alongside the task list. Narrow terminals stack the panes. The ribbon speeds up when tasks are running on the Board or workers are active in Runs. Press **v** to pause motion or launch with `JOBCTL_NO_MOTION=1 jobctl ui`.

| Key | Action |
| --- | --- |
| `1` / `2` / `3`, Tab | Switch between Board, Inbox and Runs |
| `n` on Board | Create a task and launch it in a new worktree |
| `d` on Board | Dispatch the selected assignment as its lead |
| Enter on Board or Inbox | Answer a question or review a submission as the task lead |
| ↑ / ↓ or `k` / `j` | Select a row |
| ← / → | Browse the selected task’s event history on Board |
| `/`, Enter, Esc | Filter loaded rows, apply or clear |
| PgUp / PgDn, Home | Scroll the preview or return to its start |
| `t` | Open the theme picker |
| `v` | Pause or resume motion across tabs for this session |
| `a` | Acknowledge the selected inbox event. Previewing it leaves it unread. |
| `r`, `q` | Refresh or quit |

One-shot commands like `jobctl board` print compact summaries in a terminal. Pipe stdout or add `--json` for structured output. Without a subcommand, redirected output defaults to the board. Runtime errors go to stderr and return a nonzero exit code.

Review the repository and base commit before confirming a launch with **y**. Dispatch, answers and revisions can consume model credits. The [dashboard guide](docs/dashboard.md) covers the launch form, review shortcuts and themes.

## Dispatch to a worker

Assign a task to a label, then choose the executable with `--backend` (alias `--harness`). The label routes inbox messages and never selects a model or executable. OpenCode remains the default.

```sh
jobctl assign lighter worker-a "Investigate wallet cache invalidation"
jobctl dispatch 1 --repo ../lighter --backend codex

jobctl assign lighter worker-b "Review the options page for stale data"
jobctl dispatch 2 --repo ../lighter --backend agy

jobctl assign lighter worker-c "Trace startup requests" --spec SPEC.md
jobctl dispatch 3 --repo ../lighter --backend opencode

jobctl runs
jobctl inbox --wait 300
jobctl history 1
```

Omit `--spec` to send just the title. A specification is copied into the assignment. Only the lead can dispatch an assigned task. Each dispatch pins the selected repository’s HEAD and creates a sibling worktree and unique `exp/jobctl-*` branch. Uncommitted edits stay in the original checkout.

See [worker backends](docs/workers.md) for all eight integrations, permission settings and `--model` formats. Each CLI manages its own credentials. Omit `--model` to use its configured default.

### Review and recovery

- **Dispatch, answers and revisions can consume model credits.** Monitoring and local search require no inference. Check the backend, model override, branch, path, base commit, session ID and phase in `jobctl runs` or the Runs tab.
- A final reply beginning with `BLOCKED:` sends a question. Use `jobctl answer 1 "Trace the spot balance cache"` to resume that exact session. Use `jobctl revise 1 "Add regression coverage"` after a submission. Both reuse the same worktree and backend.
- Review the work and verify it independently. `jobctl approve 1 "Verified locally"` records acceptance. The worktree and branch remain available for integration.
- OpenCode runs are monitored every five seconds by prompt ID in the latest 100 messages. Restarting jobctl resumes monitoring acknowledged prompts. Check the OpenCode session for pending permissions if work stalls.
- Codex, agy, Claude Code, Hermes, Amp, Pi and Oh My Pi receive prompts on stdin. Each turn has a one-hour timeout. Only the final reply enters task history. If the daemon loses a subprocess stream, it reports a failure on restart and leaves the task blocked. Inspect the session and worktree before retrying. jobctl never automatically resends an uncertain prompt. A manual `answer` on a failed run returns control to the worker label without launching another process.
- **Upgrading** — let active CLI turns finish, stop the previous daemon and start the rebuilt `jobctl serve`. The database upgrade preserves backend and session IDs. Runs from the original OpenCode-only schema keep OpenCode.

## Manual handoff

Use this workflow instead of dispatch for any worker that can invoke the CLI.

```sh
jobctl assign lighter worker-b "Reproduce the wallet issue"
jobctl --as worker-b inbox
jobctl --as worker-b start 1
jobctl --as worker-b ask 1 "Which cache should I trace?"
jobctl answer 1 "Trace the spot balance cache"
jobctl --as worker-b submit 1 "Reproduced stale balances after refresh"
jobctl history 1
jobctl read 5
jobctl ack 5
jobctl approve 1 "Reproduction confirmed"
jobctl recall lighter "stale balances"
jobctl board lighter
```

Use `submit ... --report MERGE-REPORT.md` to include the report text. Messages can contain up to 256 KiB including attachments. OpenCode prompts must also fit a 120,000-byte JSON argument limit.

## Delivery and recall

- The default participant is `codex`. Whoever assigns a task becomes its lead. Each task has one worker. Choose distinct labels for concurrent workers.
- `inbox` returns up to 50 unread events, oldest first. `read EVENT` retrieves the full message. `ack EVENT` marks it read and preserves history.
- After acknowledging pending events, use `jobctl inbox --wait 300` to wait up to five minutes for a message. An empty timeout returns `[]`. A waiting client can react immediately. An idle Codex conversation still needs a new turn to read the inbox.
- `board [PROJECT]` shows the 100 latest tasks. `history TASK` lists event previews. `recall PROJECT "words"` finds up to five ranked snippets from messages containing all search terms. Check the cited events for outdated or unverified claims.
- If a connection drops during a write, inspect the board or history before retrying. Assignments have no deduplication key.

## Local architecture

One foreground process owns a private Unix socket and a bounded Tokio mailbox. A dedicated store actor serializes SQLite operations. A state change and its corresponding event commit together. An FTS5 trigger indexes the event in that transaction. Waiting clients recheck their inbox after a commit. The event log and read receipts survive daemon restarts.

State lives in `~/.jobctl`. To isolate a project, set `JOBCTL_HOME` to the same private directory in every terminal. jobctl creates missing directories with mode 700. Use a short local path to fit the OS socket path limit. Stop with Ctrl-C.

Use only trusted participants and repositories. Anyone with socket access can choose any participant label, read all projects and initiate local work. A worktree separates edits but offers no sandbox. The worker receives instructions to commit locally and avoid pushes or merges. Store no credentials in messages. The database holds plaintext and dispatch passes prompts to OpenCode as command arguments.

## Development

[Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml) checks code changes on pushes and pull requests to `main`. GitHub-hosted runners build, lint and test on Linux x64, Linux ARM64 and macOS ARM64. The Linux x64 job also checks formatting. You can rerun the workflow manually from Actions.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
cargo test --locked
```

Tests use temporary Unix sockets and Git worktrees with offline Python 3 fixtures in place of all eight worker CLIs. They need no external model.

### Documentation checks

The [Docs workflow](https://github.com/cjs675/jobctl/actions/workflows/docs.yml) validates the Mintlify build and internal links when the docs or their workflow change. Both workflows support manual runs. To check or preview locally with Node.js 24, run these commands from the repository root.

```sh
cd docs
npx --yes mint@4.3.206 validate --no-telemetry
npx --yes mint@4.3.206 broken-links --no-telemetry
npx --yes mint@4.3.206 dev
```

Edit the sidebar in [docs.json](docs/docs.json). Keep unpublished proposals in [the ignore list](docs/.mintignore). CI only checks the site. To publish through Mintlify, connect this repository and select `main` with the docs directory set to `/docs`.
