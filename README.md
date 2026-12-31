# jobctl

Local, model-agnostic development orchestration. One lead can assign work to several agents, answer questions, review submissions and search their history. Agents can use the CLI directly or run in OpenCode sessions with separate Git worktrees.

## Start the daemon

Build with recent stable Rust on macOS or Linux. SQLite and FTS5 are bundled. For automatic dispatch, put OpenCode on the daemon's PATH and configure its provider first. The manual workflow needs no model credentials.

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
| ↑ / ↓ or `k` / `j` | Select a row |
| ← / → | Browse the selected task’s event history on Board |
| `/`, Enter, Esc | Filter loaded rows, apply or clear |
| PgUp / PgDn, Home | Scroll the preview or return to its start |
| `t` | Open the theme picker |
| `a` | Acknowledge the selected inbox event. Previewing it leaves it unread. |
| `r`, `q` | Refresh or quit |

One-shot commands like `jobctl board` print compact summaries in a terminal. Pipe stdout or add `--json` for structured output. Without a subcommand, redirected output defaults to the board. Runtime errors go to stderr and return a nonzero exit code.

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

## Dispatch to OpenCode

```sh
jobctl assign lighter opencode-a "Investigate wallet cache invalidation" --spec SPEC.md
jobctl dispatch 1 --repo ../lighter
jobctl runs 1
jobctl inbox --wait 300
jobctl history 1
```

- Omit `--spec` to use the title alone. The client copies the UTF-8 specification into the assignment.
- Only the lead can dispatch an assigned task. The client resolves the repository and pins its current HEAD. Uncommitted files stay in the original checkout. The daemon provisions a sibling worktree and a unique `exp/jobctl-*` branch. Both survive review.
- Dispatch queues work immediately. It uses the default OpenCode model unless you supply `--model provider/model`. **Dispatch, answers to worker questions and revision requests can consume model credits.** Polling and local search use no inference.
- `jobctl runs` shows the branch, path, base commit, session ID and phase. A worker whose final reply begins with `BLOCKED:` sends a question. Use `jobctl answer 1 "Trace the spot balance cache"` to continue that session.
- A complete reply becomes a submission. Inspect the worktree and independently verify the changes. Use `jobctl revise 1 "Add regression coverage"` to continue the session or `jobctl approve 1 "Verified locally"` to record acceptance. Approval leaves Git unchanged.
- The daemon uses the installed `opencode api` command and OpenCode 2.7 message schema. It checks replies every five seconds, matches the originating prompt ID and stores only final text. The latest 100 messages must include the prompt. OpenCode controls permissions. Check its session for pending tool approvals if progress stops.
- Restarting the daemon resumes monitoring acknowledged prompts. A crash during preparation, uncertain delivery, failed run or repeated API error creates a failure event and blocks the task. Check the existing session before taking over manually with `answer` or assigning a replacement. Failed sessions receive no automatic retries. Stopping jobctl does not cancel an OpenCode session.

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

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Tests use temporary Unix sockets and Git worktrees with an offline Python 3 fixture in place of OpenCode. They need no external model.
