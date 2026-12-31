# jobctl

[![Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/cjs675/jobctl/actions/workflows/ci.yml)

Local, model-agnostic development orchestration. One lead can assign work to several agents, answer questions, review submissions and search their history. Agents can use the CLI directly or run in isolated Git worktrees through OpenCode, Antigravity CLI (agy), Codex CLI, Claude Code, Hermes Agent, Amp, Pi or Oh My Pi.

## Start the daemon

Build with recent stable Rust on macOS or Linux. SQLite and FTS5 are bundled. For automatic dispatch, install and sign in to the chosen worker CLI on the daemon’s PATH. The manual workflow needs no model credentials.

```sh
cargo build --locked
./target/debug/jobctl serve
```

In another terminal in this checkout, run `export PATH="$PWD/target/debug:$PATH"`. Use the task and event IDs returned by the commands below. Examples assume a fresh database.

## Terminal dashboard

With the daemon running, open `jobctl` or `jobctl ui` in a second terminal. Use `jobctl --as worker-b ui` to see another participant’s inbox. The [Ratatui](https://ratatui.rs/) dashboard refreshes every two seconds and displays Markdown reports alongside the task list. Narrow terminals stack the panes.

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
| `a` | Acknowledge the selected inbox event. Previewing it leaves it unread. |
| `r`, `q` | Refresh or quit |

One-shot commands like `jobctl board` print compact summaries in a terminal. Pipe stdout or add `--json` for structured output. Without a subcommand, redirected output defaults to the board. Runtime errors go to stderr and return a nonzero exit code.

### Launch from the Board

Press **n**, type a title and press **Enter** to review. By default, jobctl uses the current Git repository, the repository directory name as the project, OpenCode with its configured model and the worker label `opencode-worker`.

- Use Tab, Shift+Tab or ↑ / ↓ to move between fields. On Backend, use ← / → to cycle through the eight worker CLIs. The default worker label follows the backend. Enter a custom label to route its inbox separately.
- Set a repository path to target another checkout. Optionally enter a model or attach a Markdown spec. Relative paths start in the directory where you opened the dashboard. Ctrl+U clears the focused field.
- Press **d** on an existing assigned task to choose its repository, backend and model. Its original assignment and spec stay intact.
- Review the repository root and base commit. **y** queues the worktree and starts the worker, which can consume model credits. Esc returns to editing, then Esc cancels. If HEAD changes during review, review the new commit before launching.
- The Board selects the queued task. Press **3** for the worktree path and branch. The daemon records a new assignment and its queue entry together. A worker failure after queueing leaves the task blocked for review.

### Answer and review from the dashboard

Select the latest question or submission on **Board** or **Inbox** and press **Enter**. Read the worker’s report and verify any changes in its worktree before approving.

- **Answer** sends a decision to the worker. For a failed run, an answer hands the task back to the worker label for manual follow-up.
- **Request changes** opens by default on submissions. Press **Tab** to switch to **Approve**. Each action keeps a separate draft while the dialog is open.
- Type or paste a message. **Ctrl+N** inserts a line break and **Ctrl+U** clears the draft. Press **Enter** to check the message, then **y** to send. **Esc** returns to editing or cancels from the editor.
- A successful response marks just that event read. If another participant advances the task, the daemon rejects the outdated response and leaves the draft open. Check the latest event before responding again.

Answers and revision requests on active worker sessions can consume model credits. Approval records the decision without starting a turn, merging changes or removing the worktree. Restart an older daemon with the rebuilt `jobctl serve` before using these actions.

### Themes

Press **t** to preview colors on the live dashboard. Use ↑ / ↓ or Tab to browse, or type part of a theme name. A check mark shows the saved choice. Enter saves the preview and Esc cancels it.

The default is Mint. Choose **Terminal** to follow the ANSI palette in Rex or another terminal. The other presets are Tokyo Night, Catppuccin Mocha, Dracula, Nord, Gruvbox Dark, Solarized Light and GitHub Light.

You can also list or set themes without starting the daemon.

```sh
jobctl theme
jobctl theme tokyo-night
jobctl theme "GitHub Light"
jobctl theme terminal
```

The preference lives in `$JOBCTL_HOME/theme` (default `~/.jobctl/theme`). It applies to new dashboard sessions and terminal command accents. The picker updates the current session immediately. JSON output stays unchanged.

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

For example, use the task ID returned by each assignment.

```sh
jobctl assign lighter worker-d "Review wallet validation"
jobctl dispatch 4 --repo ../lighter --backend claude
jobctl assign lighter worker-e "Trace the login flow"
jobctl dispatch 5 --repo ../lighter --backend hermes
jobctl assign lighter worker-f "Check the test fixtures"
jobctl dispatch 6 --repo ../lighter --backend amp --model medium
jobctl assign lighter worker-g "Audit the cache tests"
jobctl dispatch 7 --repo ../lighter --backend pi
jobctl assign lighter worker-h "Review retry logic"
jobctl dispatch 8 --repo ../lighter --backend omp
```

Run `claude --help`, `hermes chat --help` or `amp --help` in the daemon’s environment before first use. Older Hermes builds may lack the required streaming or worktree flags. Amp modes can change the model, tools and prompt together. The mode is set when the thread is created. Amp stores thread history with its service even when the executor is local.

For Pi and Oh My Pi, install the corresponding CLI on the daemon’s PATH and configure a provider in that CLI. Tested with Pi 1.12.0 and OMP 19.9.1. jobctl checks the reported worktree and session ID, waits for Pi’s `agent_settled` or OMP’s terminal `agent_end`, and extracts text from the final assistant message. Keep the saved session available for `answer` and `revise`.

A Git worktree separates edits but does not restrict tool access. Review the worker’s permissions before dispatching. [Pi can run commands with the daemon user’s permissions](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/security.md).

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
