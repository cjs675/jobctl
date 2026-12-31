---
title: "Install jobctl"
description: "Install on macOS or Linux with Homebrew, a verified release archive or a source build."
---

## Install with Homebrew

On macOS or Linux, install from the [jobctl tap](https://github.com/cjs675/homebrew-tap) and open the dashboard.

```sh
brew install cjs675/tap/jobctl
jobctl
```

The formula selects the archive for your system and verifies its SHA-256 checksum. The dashboard starts the daemon in the background. Press **q** to return to your shell while workers continue, or press **Ctrl+C** twice to stop an idle daemon and exit.

### Upgrade with Homebrew

Let active worker turns finish before upgrading. Restart the daemon so it uses the new binary.

```sh
jobctl daemon stop
brew update
brew upgrade jobctl
jobctl
```

If you’re switching from v0.1, press **Ctrl+C** in the old `jobctl serve` terminal after active turns finish. Keep the same `JOBCTL_HOME` to retain task history. Check `jobctl --version` and `jobctl daemon status` to compare the installed and running versions.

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

## First run

Run `jobctl` to open the dashboard. Press **n** to launch a task or **f** to follow activity. For a guided demo with a temporary database and no model calls, try [your first handoff](/quickstart).
