---
title: "Development"
description: "Build jobctl, run its offline tests and preview the documentation."
---

## Build and test

Clone [cjs675/jobctl](https://github.com/cjs675/jobctl) and run the checks below from the repository root with stable Rust, Git and Python 3 on macOS or Linux. SQLite and FTS5 are bundled.

[Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml) checks code changes on pushes and pull requests to `main`. GitHub-hosted runners build, lint and test on Linux and macOS on both x86_64 and ARM64. The Linux x64 job also checks formatting. You can rerun the workflow manually from Actions.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
cargo test --locked
python3 .github/scripts/test_terminal.py target/debug/jobctl
```

Tests use temporary Unix sockets and Git worktrees with offline Python 3 fixtures in place of all eight worker CLIs. The terminal test opens the dashboard in a pseudo-terminal and checks the command palette, shortcut help, **q** and double **Ctrl+C**. These tests need no external model.

## Prepare a release

1. Check that the version in `Cargo.toml` and `Cargo.lock` is ready and the corresponding `vX.Y.Z` tag is unused.
2. Run [Release](https://github.com/cjs675/jobctl/actions/workflows/release.yml) on `main`. Each runner repeats the Rust checks, builds a release archive and tests a manual handoff and search using the extracted binary.
3. On Linux, the workflow uses a checksum-pinned nFPM binary to build DEB and RPM packages for both architectures and a pacman package for x86_64. Containers install the packages on Ubuntu, Fedora and Arch Linux and check the installed CLI with a temporary task.
4. Once all four runners pass, the final job creates a draft at the tested commit with four archives, five packages and `SHA256SUMS`. Review the notes, commit and [downloads](/install) before publishing the draft on GitHub.

To verify packages without drafting a release, run [Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml) manually with the package option enabled. The workflow uploads artifacts for three days.

To test packaging locally, run `cargo +stable build --release --locked` followed by `python3 .github/scripts/package.py`. The archive lands in `target/dist/`. On Linux, run `bash packaging/linux.sh target/dist/jobctl-vX.Y.Z-linux-x86_64.tar.gz` with the actual archive name. With Docker available and only one build in that directory, run `bash .github/scripts/test_packages.sh` to test the installs.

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

Edit the sidebar in `docs/docs.json`. Keep unpublished proposals in `docs/.mintignore`. CI only checks the site. To publish through Mintlify, connect this repository and select `main` with the docs directory set to `/docs`.
