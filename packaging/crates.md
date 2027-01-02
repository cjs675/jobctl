# jobctl

Run coding agents in parallel Git worktrees from one terminal. Follow progress, answer questions and review each agent's changes before merging.

## Install

Use stable Rust, a C compiler and Git on macOS or Linux. Cargo builds the CLI and bundled SQLite from source.

```sh
cargo install --locked jobctl
jobctl
```

The dashboard starts a local daemon. Press **n** to create a task, **f** to follow activity and **q** to close the dashboard while workers continue. Press **t** to choose a theme. Crimson is the default for new installations.

Try a [manual handoff](https://docs.jobctl.systems/quickstart) without a model account. Automatic dispatch uses an installed, authenticated [worker CLI](https://docs.jobctl.systems/workers) and can incur model charges.

## Upgrade

Finish active work and run `jobctl daemon stop` before upgrading. Check the [upgrade notes](https://github.com/cjs675/jobctl#releases-and-upgrades), then repeat the install command. If you have several installations, use `command -v jobctl` to check which binary your shell runs.

[Documentation](https://docs.jobctl.systems) · [Source and issues](https://github.com/cjs675/jobctl) · [GPL-3.0-only](https://github.com/cjs675/jobctl/blob/main/LICENSE)
