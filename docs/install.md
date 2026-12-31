---
title: "Install jobctl"
description: "Choose a Linux or macOS binary, verify it, or build from source."
---

The single-terminal workflow requires **jobctl 0.2 or later**. Check with `jobctl --version`. If the latest release is still v0.1, [build the current version from source](#build-from-source).

## Choose an archive

Download one archive and `SHA256SUMS` from the same [GitHub release](https://github.com/cjs675/jobctl/releases). Run `uname -sm` in the terminal where you plan to use jobctl.

| System | Architecture | Archive ending |
| --- | --- | --- |
| Linux | x86_64 | `linux-x86_64.tar.gz` |
| Linux | aarch64 | `linux-arm64.tar.gz` |
| macOS | Apple Silicon | `macos-arm64.tar.gz` |
| macOS | Intel | `macos-x86_64.tar.gz` |

Linux binaries are built and tested on Ubuntu 24.04 with glibc. For older distributions or a different libc, try a source build. macOS binaries lack Apple Developer ID signing and notarization. If Gatekeeper blocks a download, build from source.

### Windows

Use the Linux archive inside [WSL 2](https://learn.microsoft.com/en-us/windows/wsl/install) with Ubuntu 24.04. Run the daemon, Git and your worker CLIs in the same Linux distribution. Keep repositories and `~/.jobctl` in the [Linux filesystem](https://learn.microsoft.com/en-us/windows/wsl/filesystems), for example under `/home/yourname`. CI tests Linux directly. WSL is unverified and there is no native Windows executable.

## Verify and install

Open the download directory. Set `pkg` to your archive name without `.tar.gz`. This example uses Linux on x86_64.

```sh
pkg=jobctl-v0.2.0-linux-x86_64
awk -v file="$pkg.tar.gz" '$2 == file' SHA256SUMS | shasum -a 256 -c -
```

Continue only if the command prints your archive name followed by `OK`. The checksum detects damaged downloads. It comes from the same release as the binary.

```sh
tar -xzf "$pkg.tar.gz"
mkdir -p "$HOME/.local/bin"
install -m 0755 "$pkg/jobctl" "$HOME/.local/bin/jobctl"
export PATH="$HOME/.local/bin:$PATH"
jobctl --version
```

Add the `export` line to your shell profile if needed so new terminals can find jobctl.

## Build from source

With Git and stable Rust installed, run the following commands. SQLite and full-text search come bundled.

```sh
git clone https://github.com/cjs675/jobctl.git
cd jobctl
cargo install --locked --path .
jobctl --version
```

## Start jobctl

Run `jobctl`. It starts the daemon in the background and opens the dashboard in the same terminal. Press **q** to return to your shell, or press **Ctrl+C** twice to stop the idle daemon and exit. Use `jobctl daemon status` to check the running version or `jobctl daemon stop` to shut it down.

Upgrading from v0.1? Let active turns finish, then press **Ctrl+C** in the old `jobctl serve` terminal before opening the new dashboard.

For a guided demo with a temporary database and no model calls, try [your first handoff](/quickstart).
