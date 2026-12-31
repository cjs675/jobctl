# <img src="website/public/mark.svg" alt="" width="40" height="40" align="absmiddle"> jobctl

**Run coding agents in parallel from one terminal.** Give each agent a Git worktree, follow progress live, and decide what to merge.

## Table of contents

1. [Why jobctl?](#why-jobctl)
2. [Get started](#get-started)
3. [Features](#features)
4. [How it works](#how-it-works)
5. [Where it works](#where-it-works)
6. [Architecture](#architecture)
7. [Releases and upgrades](#releases-and-upgrades)

## Why jobctl?

One agent is fixing a cache bug. Another is writing a regression test. Which one needs your input, and which one is ready for review?

The board shows both at a glance. Each task keeps its branch, conversation and review history together, so you can pick up where you left off without searching terminal scrollback.

[![The jobctl live monitor tracks assignments, questions and worker reports across four terminal themes](docs/images/live.gif)](https://docs.jobctl.systems/dashboard)

## Get started

Install with Homebrew on macOS or Linux, then open the dashboard.

```sh
brew install cjs675/tap/jobctl
jobctl
```

Press <kbd>n</kbd> for a new task, <kbd>f</kbd> for live activity, or <kbd>q</kbd> to close the dashboard while workers continue.

[Try a manual handoff](https://docs.jobctl.systems/quickstart) without a provider account. Automatic dispatch uses your installed, authenticated worker CLI and can spend model credits.

## Features

- **Mix agents.** Choose from [nine backends](https://docs.jobctl.systems/workers), including Codex, Claude Code, OpenCode and GitHub Copilot. jobctl can [wake when OpenCode finishes](docs/workers.md).
- **Separate edits.** Each dispatched task gets its own branch and [Git worktree](https://docs.jobctl.systems/worktrees).
- **One inbox.** Answer questions and review submissions across projects in the [dashboard](https://docs.jobctl.systems/dashboard). The board loads new history incrementally.
- **Searchable history.** Find past decisions with `jobctl recall`, even after a restart.

## How it works

1. **Assign** the cache fix and the regression test to separate workers. Dispatch both from the same commit.
2. **Answer** a question from the test writer. “Check that the balance updates after a refresh.” The worker resumes in the same session.
3. **Review** each report and diff. Request changes or [approve the work](https://docs.jobctl.systems/review). You decide which commits to merge and when.

## Where it works

| Environment | Platform support | Install |
| :--- | :--- | :--- |
| macOS | Apple Silicon, Intel | Homebrew or [release archive](https://github.com/cjs675/jobctl/releases/latest) |
| Linux | x86_64, ARM64 | Homebrew, [APT, DNF or pacman](https://docs.jobctl.systems/install#linux-package-managers) |
| Docker | Linux AMD64, ARM64 | [`ghcr.io/cjs675/jobctl:0.4.0`](https://docs.jobctl.systems/install#run-with-docker) |
| Windows | WSL 2 (unverified) | [Linux setup](https://docs.jobctl.systems/install#windows) inside WSL |

Prebuilt Linux binaries require glibc 2.39 or newer. The pacman package is x86_64 only. For older systems, [build from source](https://docs.jobctl.systems/install#build-from-source).

## Architecture

```text
CLI ───────┐                              ┌── SQLite + FTS5
           ├── Unix socket ── Rust daemon ┤
Dashboard ─┘                              └── Worker CLIs + Git
```

The [Ratatui dashboard](src/ui.rs) and CLI share a local [Tokio daemon](src/daemon.rs). The [store](src/store.rs) updates task state, history and full-text search in one transaction. Data lives in `~/.jobctl` by default.

jobctl keeps unread deliveries, per-worker counts and project timelines indexed. [CI checks query performance](docs/development.md#query-performance) against 10,000 tasks and 60,000 timeline entries.

## Releases and upgrades

### v0.5.0 on `main` (unreleased)

- [Follow live worker output](docs/lifecycle.md#attach-to-a-worker) with `jobctl attach 1`. Add `--snapshot` to read recent output once.
- Run `jobctl conflicts --watch` from the dispatch repository to [spot overlapping edits](docs/review.md#check-for-overlapping-edits) before review.
- Run `jobctl run builder "Implement pagination" --auto-verify` with a trusted [project verification plan](docs/cli.md#automatic-verification). Checks run before review. Set `verify.max_retries` to allow paid repairs in the same session. The default is zero.
- Schedule [dependent tasks](docs/cli.md#task-dependencies) with `jobctl run builder "Test pagination" --after 1,2`. Check `jobctl waiting` to see what still needs approval and integration.
- **Upgrade note** — Finish active work and stop the daemon before trying `main`. It [backs up the database](docs/install.md#automatic-pre-migration-backups) and migrates to schema 12. Released v0.4.0 uses schema 10 and cannot open the upgraded database.
- After a restart with lower [worker limits](docs/cli.md#worker-limits), the daemon monitors all active turns immediately. You can cancel any of them while queued work waits for capacity.
- Copilot must confirm its session ID before jobctl accepts a resumed reply. The daemon now leaves [Copilot permissions](docs/workers.md#copilot-permissions) at their configured defaults unless you explicitly grant all tools and paths. **v0.4.0 grants both automatically.**

### Stable release

- Press **U** or run `jobctl update` to [check for stable releases](docs/install.md#check-for-updates). Homebrew users can install now or opt into updates on idle shutdown.
- `jobctl doctor` checks Git, workers, project settings and database health.
- `jobctl perf --watch` shows queue pressure, resource use and recent latency. Stats run on a separate SQLite reader with indexes for weekly and project reports.
- `jobctl gc` [previews reclaimable worktree space](docs/review.md#retire-a-worktree). Removal requires a task ID and confirmation.

[**v0.4.0**](https://github.com/cjs675/jobctl/releases/latest) is the stable release. It adds [TOML project roles](docs/cli.md#project-worker-roles), [MCP support](docs/cli.md#connect-an-mcp-client), [telemetry and worker stats](docs/lifecycle.md), [integration checks across approved branches](docs/review.md#combine-parallel-branches), and [in-app updates](docs/install.md#check-for-updates).

> [!WARNING]
> Upgrading an existing home to v0.4: finish active work and stop the daemon. The first start automatically snapshots the database to `backups/` in that home (private `0700`/`0600`, WAL included, verified before use), blocks the migration if the snapshot fails, then migrates to schema 10. Older versions cannot reopen the migrated database — restore a snapshot manually to go back (see [Install](docs/install.md)).

---

[↑ Back to contents](#table-of-contents) · [Documentation](https://docs.jobctl.systems) · [CLI reference](https://docs.jobctl.systems/cli) · [Development](docs/development.md) · [GPL-3.0](LICENSE)

[![Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/cjs675/jobctl/actions/workflows/ci.yml)
