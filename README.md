# jobctl

[![Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/cjs675/jobctl/actions/workflows/ci.yml)

Coordinate coding agents from one terminal. Give each worker a Git worktree, follow live activity, answer questions, and review submissions. A local SQLite database keeps the history searchable.

[Documentation](https://docs.jobctl.systems) · [First handoff](https://docs.jobctl.systems/quickstart) · [Worker backends](https://docs.jobctl.systems/workers) · [CLI reference](https://docs.jobctl.systems/cli) · [Website source](website/)

![Live view cycles through Mint, Dracula, Solarized Light and Gruvbox Dark as workers receive assignments and submit reports](docs/images/live.gif)

## Get started

Install with [Homebrew](https://github.com/cjs675/homebrew-tap) on macOS or Linux.

```sh
brew install cjs675/tap/jobctl
jobctl
```

On Linux, see [APT, DNF and pacman instructions](https://docs.jobctl.systems/install#linux-package-managers). You can also [download a release](https://github.com/cjs675/jobctl/releases/latest) or [build from source](https://docs.jobctl.systems/install#build-from-source).

Try a temporary dashboard with [Docker](https://docs.jobctl.systems/install#run-with-docker) on Linux AMD64 or ARM64. Exiting removes this container and its history.

```sh
docker run --rm --init -it ghcr.io/cjs675/jobctl:0.3.0
```

The dashboard starts the daemon in the background. Press **n** to launch a task, **f** for the live monitor, or **Enter** to review a submission. **q** returns to your shell while workers continue. Press **Ctrl+C** twice to stop an idle daemon and exit.

In v0.3.0 and later, press **Ctrl+P** for commands, **p** for projects, or **z** to focus on a task. The [dashboard](https://docs.jobctl.systems/dashboard) updates on changes. [Worker limits](https://docs.jobctl.systems/cli#worker-limits) default to four active turns and 32 waiting.

Automatic dispatch uses your installed worker CLI and can spend model credits. [Try a manual handoff](https://docs.jobctl.systems/quickstart) without a provider account.

## Website themes

The [website](website/) opens in **Gruvbox Light**, with warm ivory surfaces, dark ink and a rust accent. Each theme preview shows the background, selection, text and two accent colors. Press **t** or select the palette icon to browse ten themes. Type to filter, use **↑** and **↓** to preview, then press **Enter** to save or **Esc** to cancel. You can also tap a theme to save it. Your browser remembers the choice separately from the terminal app.

## Try v0.4 on `main`

**Before upgrading**, stop the old daemon and back up your entire jobctl home. The development build migrates the database to schema 8. Older binaries cannot reopen it. See the [upgrade notes](docs/lifecycle.md).

To explore the new commands in a separate home, run this from a source checkout with stable Rust installed. This example creates a manual assignment without launching a model.

```sh
cargo +stable build --locked
(
  JOBCTL_HOME="$(mktemp -d)" || exit 1
  export JOBCTL_HOME
  ./target/debug/jobctl assign demo reviewer "Review pagination"
  ./target/debug/jobctl telemetry --json
  ./target/debug/jobctl daemon stop
)
```

| Goal | Command |
| --- | --- |
| [Configure project roles](docs/cli.md#project-worker-roles) | `jobctl init` creates `jobctl.toml`. Review it before running `jobctl run builder "Implement pagination"`. |
| [Connect an MCP client](docs/cli.md#connect-an-mcp-client) | `jobctl --as reviewer mcp` serves seven read tools over stdio. Add `--allow-handoffs` for manual task updates. |
| [Follow local telemetry](docs/lifecycle.md#export-local-telemetry) | `jobctl events --follow --json` streams metadata without message bodies. Resume with `--after ID`. |
| [Compare worker outcomes](docs/lifecycle.md#compare-attempts) | `jobctl stats --week --by model` shows approvals, revisions, run time, decision wait and available costs. |
| [Test parallel branches together](docs/review.md#combine-parallel-branches) | `jobctl integrate-many 42 43 --into main -- cargo test` previews approved tasks in a temporary worktree. After review, insert `--confirm PREVIEW_ID` ahead of `--` to apply. |

In the dashboard, press **m** on an assignment to pick a worker model, **Enter** in Runs to inspect, cancel or retry a turn, and **D** to review changes.

[Dashboard shortcuts](https://docs.jobctl.systems/dashboard) · [Troubleshooting](https://docs.jobctl.systems/troubleshooting) · [Development](docs/development.md)
