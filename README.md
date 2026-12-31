# jobctl
local, model-agnostic development orchestration.

A local task inbox for a lead and multiple coding agents. Each participant uses the same CLI from their own terminal or worktree. Relay stores assignments, questions, answers, reports and review decisions in SQLite. No API key, model, embedding service or external index is required.

## Try a handoff

Build with a recent stable Rust toolchain on macOS or Linux. In one terminal, run the foreground daemon from this checkout.

```sh
cargo build --locked
./target/debug/relay serve
```

In a second terminal in the same checkout, try this example. It assumes a fresh database. Use the returned task and event IDs when running against existing data.

```sh
export PATH="$PWD/target/debug:$PATH"
relay assign lighter opencode-a "Investigate wallet cache invalidation"
relay --as opencode-a inbox
relay --as opencode-a start 1
relay --as opencode-a ask 1 "Which cache should I trace?"
relay inbox
relay answer 1 "Trace the spot balance cache"
relay --as opencode-a submit 1 "Reproduced stale balances after a refresh"
relay history 1
relay read 5
relay ack 5
relay approve 1 "Reproduction confirmed"
relay recall lighter "stale balances"
relay board lighter
```

Use `assign ... --spec SPEC.md` and `submit ... --report MERGE-REPORT.md` to attach UTF-8 documents. Relay copies the text from the client's working directory into the event. Each message, including its attachment and summary, can use up to 256 KiB. Removing a worktree leaves its submitted reports available.

## Delivery and recall

- The default participant is `codex`. Whoever assigns a task becomes its lead. Each task has one worker. Choose distinct labels for concurrent workers.
- Each transition sends the other participant an event. `inbox` returns up to 50 unread events, oldest first. `read EVENT` retrieves the full message. `ack EVENT` marks it read and preserves history.
- After acknowledging pending events, use `relay inbox --wait 300` to wait up to five minutes for a message. An empty timeout returns `[]`. Waiting uses a local socket and consumes no model credits.
- `board [PROJECT]` shows the 100 latest tasks. `history TASK` lists event previews. `recall PROJECT "words"` finds up to five ranked snippets from messages containing all search terms, with event IDs for inspection. Results may include unverified or outdated claims.
- If a connection drops during a write, inspect the board or history before retrying. Assignments have no deduplication key.

```text
assign → assigned → start → running → submit → submitted → approve → approved
                              │                    │
                              ask                  revise → running
                              ↓
                            blocked → answer → running
```

## Local architecture

One foreground process owns a private Unix socket and a bounded Tokio mailbox. A dedicated store actor serializes SQLite operations. A state change and its corresponding event commit together. An FTS5 trigger indexes the event in that transaction. Waiting clients recheck their inbox after a commit. The durable event log and read receipts survive daemon restarts.

The default directory is `~/.relay`. To isolate a project or demo, set `RELAY_HOME` to the same private directory in every terminal. Relay creates missing directories with mode 700. Use a short local path to fit the OS socket path limit. Stop with Ctrl-C.

Run only with trusted local participants. Anyone with socket access can choose any participant label and read all projects. Store no credentials in messages. The database holds plaintext.

This version coordinates agents that invoke the CLI. It does not launch OpenCode, wake an idle Codex session, execute Git commands or verify work automatically. Approval records a review decision only.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Integration tests start real daemons in temporary directories and require permission to bind local Unix sockets.
