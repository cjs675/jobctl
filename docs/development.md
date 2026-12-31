---
title: "Development"
description: "Build jobctl, run its offline tests and preview the documentation."
---

## Build and test

Clone [cjs675/jobctl](https://github.com/cjs675/jobctl) and run the checks below from the repository root with stable Rust, Git and Python 3 on macOS or Linux. SQLite and FTS5 are bundled.

[Rust CI](https://github.com/cjs675/jobctl/actions/workflows/ci.yml) checks code changes on pushes and pull requests to `main`. GitHub-hosted runners build, lint and test on Linux x64, Linux ARM64 and macOS ARM64. The Linux x64 job also checks formatting. You can rerun the workflow manually from Actions.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
cargo test --locked
```

Tests use temporary Unix sockets and Git worktrees with offline Python 3 fixtures in place of all eight worker CLIs. They need no external model.

## Documentation checks

The [Docs workflow](https://github.com/cjs675/jobctl/actions/workflows/docs.yml) validates the Mintlify build and internal links when the docs or their workflow change. Both workflows support manual runs. To check or preview locally with Node.js 24, run these commands from the repository root.

```sh
cd docs
npx --yes mint@4.3.206 validate --no-telemetry
npx --yes mint@4.3.206 broken-links --no-telemetry
npx --yes mint@4.3.206 dev
```

Edit the sidebar in `docs/docs.json`. Keep unpublished proposals in `docs/.mintignore`. CI only checks the site. To publish through Mintlify, connect this repository and select `main` with the docs directory set to `/docs`.
