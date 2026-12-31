# jobctl

[![Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/cjs675/jobctl/actions/workflows/ci.yml)

Coordinate coding agents from one terminal. Give each worker a Git worktree, follow live activity, answer questions, and review submissions. A local SQLite database keeps the history searchable.

[Website](https://jobctl.systems) · [Documentation](https://docs.jobctl.systems) · [First handoff](https://docs.jobctl.systems/quickstart) · [Worker backends](https://docs.jobctl.systems/workers) · [CLI reference](https://docs.jobctl.systems/cli)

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

On `main` (v0.4 development), press **m** on an assignment to pick a worker model, **Enter** in Runs to inspect, cancel or retry a turn, and **D** to review changes. See [worker lifecycle and upgrade notes](docs/lifecycle.md) before trying the new database schema.

The development build also supports [project worker roles and MCP clients](docs/cli.md#project-worker-roles), [local telemetry and weekly stats](docs/lifecycle.md#export-local-telemetry), and [combined previews for parallel branches](docs/review.md#combine-parallel-branches).

Automatic dispatch uses your installed worker CLI and can spend model credits. [Try a manual handoff](https://docs.jobctl.systems/quickstart) without a provider account.

[Dashboard shortcuts](https://docs.jobctl.systems/dashboard) · [Troubleshooting](https://docs.jobctl.systems/troubleshooting) · [Development](docs/development.md)
