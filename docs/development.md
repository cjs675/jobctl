---
title: "Development"
description: "Build jobctl, run its offline tests and preview the documentation."
---

## Build and test

Clone [cjs675/jobctl](https://github.com/cjs675/jobctl) and run the checks below from the repository root with stable Rust, Git and Python 3 on macOS or Linux. SQLite and FTS5 are bundled.

[Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml) checks code changes on pushes and pull requests to `main`. GitHub-hosted runners build, lint and test on Linux (x86_64 and ARM64) and macOS (Apple Silicon). The Linux x64 job also checks formatting. You can rerun the workflow manually from Actions.

CI builds without debug info and caches compiled dependencies for each runner. Runs with the package option enabled, including releases, skip the cache. To force a cold run, delete the repository's caches from Actions.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
cargo test --locked
python3 .github/scripts/test_terminal.py target/debug/jobctl
```

Tests use temporary Unix sockets and Git worktrees with offline Python 3 fixtures in place of all nine worker CLIs. The terminal test opens the dashboard in a pseudo-terminal and checks model picker cancellation, the command palette, shortcut help, **q** and double **Ctrl+C**. A temporary Homebrew layout and fake release feed exercise confirmed and automatic upgrades offline.

## Query performance

Rust CI runs `sqlite_query_budgets` as part of the offline suite. To see the counts locally, run this from the repository root.

```sh
cargo test --locked --bin jobctl sqlite_query_budgets -- --show-output
```

The test loads 10,000 synthetic tasks, 40,000 acknowledged messages and 20,000 worker log entries into an in-memory database. It checks the results and approximate SQLite instruction counts for the board, task history, global and project telemetry, empty inbox, dashboard snapshot and weekly, project and all-time stats. Empty projects and weeks should cost very little even with a large history. Counting instructions keeps the pass threshold independent of runner speed. This measures database work only. It excludes disk latency, socket traffic and terminal rendering.

If a request exceeds its budget, inspect its query plan and indexes first. After an intentional query or bundled SQLite change, compare counts on the same fixture and explain any budget increase in the pull request.

## Prepare a release

1. Check that the version in `Cargo.toml` and `Cargo.lock` is ready and the corresponding `vX.Y.Z` tag is unused.
2. Run [Release](https://github.com/cjs675/jobctl/actions/workflows/release.yml) on `main`. Each runner repeats the Rust checks, builds a release archive and tests a manual handoff and search using the extracted binary.
3. On Linux, the workflow uses a checksum-pinned nFPM binary to build DEB and RPM packages for both architectures and a pacman package for x86_64. Containers install the packages on Ubuntu, Fedora and Arch Linux and check the installed CLI with a temporary task.
4. Once all three runners pass, the final job creates a draft at the tested commit with three archives, five Linux packages and `SHA256SUMS`. Review the notes, commit and [downloads](/install) before publishing the draft on GitHub.

To verify packages without drafting a release, run [Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml) manually with the package option enabled. The workflow uploads artifacts for three days.

To test packaging locally, run `cargo +stable build --release --locked` followed by `python3 .github/scripts/package.py`. The archive lands in `target/dist/`. On Linux, run `bash packaging/linux.sh target/dist/jobctl-vX.Y.Z-linux-x86_64.tar.gz` with the actual archive name. With Docker available and only one build in that directory, run `bash .github/scripts/test_packages.sh` to test the installs.

## Homebrew tap sync

The [Homebrew sync workflow](https://github.com/cjs675/jobctl/actions/workflows/homebrew.yml) runs on every push to `main` and when a release is published. It updates the tap only when the current `Cargo.toml` version is also the latest published stable release; unreleased commits do not become Homebrew installs. For macOS Intel, the formula builds from that release's source because the release workflow only packages Apple Silicon.

Configure the `HOMEBREW_TAP_TOKEN` Actions secret in this repository with a fine-grained token scoped only to `cjs675/homebrew-tap` and the **Contents: read and write** permission. Formula commits then run the tap's normal Homebrew install tests.

## Publish container images

The [Container image workflow](https://github.com/cjs675/jobctl/actions/workflows/container.yml) runs when a stable release is published. Run it manually on `main` to rebuild the latest stable release. Drafts and prereleases do not trigger publication.

Each native Linux runner verifies its release DEB against `SHA256SUMS`, builds the [image](https://github.com/cjs675/jobctl/blob/main/packaging/container/Dockerfile) and tests a handoff with a named volume across containers. The runner pushes its versioned architecture tag to GHCR. Once both pass, the workflow publishes the multi-platform version tag and `latest`, verifies both manifests and runs the versioned image.

After the first upload, check package visibility and verify [the Docker instructions](/install#run-with-docker) with a signed-out client before announcing anonymous pulls.

## Test Linux package repositories

Run [Linux repositories](https://github.com/cjs675/jobctl/actions/workflows/repositories.yml) manually on `main` to test the latest stable release. The workflow checks each DEB and RPM against `SHA256SUMS`, signs the APT and DNF repositories with a disposable key, then installs jobctl in clean Ubuntu 24.04, Debian 13 and Fedora containers on x86_64. Each container checks the version and starts and stops an isolated daemon.

The test discards its signing key and repositories. For public downloads, follow the [Linux installation guide](/install#linux-package-managers).

## Documentation checks

The [Docs workflow](https://github.com/cjs675/jobctl/actions/workflows/docs.yml) validates the Mintlify build and internal links when the docs or their workflow change. You can also run it manually. To check or preview locally with Node.js 24, run these commands from the repository root.

```sh
cd docs
npx --yes mint@4.3.206 validate --no-telemetry
npx --yes mint@4.3.206 broken-links --no-telemetry
npx --yes mint@4.3.206 dev
```

Edit the sidebar in `docs/docs.json`. CI only checks the site. To publish through Mintlify, connect this repository and select `main` with the docs directory set to `/docs`.
