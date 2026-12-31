---
title: "Install jobctl"
description: "Install on macOS or Linux with Homebrew, APT, DNF, pacman, a release archive or a source build."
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

## Linux package managers

Use a local package to let APT, DNF or pacman track the installed files and dependencies. This installs `/usr/bin/jobctl`. It does not add a software repository or enable automatic jobctl updates.

Check your architecture and glibc version first.

```sh
uname -m
getconf GNU_LIBC_VERSION
```

The prebuilt Linux binaries require **glibc 2.39 or newer**. On older systems or musl, [build from source](#build-from-source).

| Package manager | x86_64 | aarch64 |
| --- | --- | --- |
| Debian / Ubuntu (APT) | `amd64.deb` | `arm64.deb` |
| Fedora (DNF) | `x86_64.rpm` | `aarch64.rpm` |
| Arch Linux (pacman) | `x86_64.pkg.tar.zst` | — |

### Get a package

**For v0.2.0**, GitHub provides Linux archives only. To turn one into a local package, download the matching [Linux archive and SHA256SUMS](https://github.com/cjs675/jobctl/releases/tag/v0.2.0) into a fresh directory. Open that directory and run the commands below with Bash, Git, curl and tar installed. The [packaging script](https://github.com/cjs675/jobctl/blob/main/packaging/linux.sh) downloads and verifies nFPM, then writes packages beside the archive. Run it as your regular user.

```bash
version=0.2.0
arch=$(uname -m)
if [ "$arch" = aarch64 ]; then arch=arm64; fi
archive="jobctl-v$version-linux-$arch.tar.gz"
awk -v file="$archive" '$2 == file' SHA256SUMS | sha256sum -c - &&
  git clone --depth 1 https://github.com/cjs675/jobctl.git jobctl-src &&
  bash jobctl-src/packaging/linux.sh "$archive"
```

**For [releases](https://github.com/cjs675/jobctl/releases) with native packages**, skip the conversion. Download one package and `SHA256SUMS` from the same release into a fresh directory. Open that directory and run the following commands. Replace `X.Y.Z` with the release number without the leading `v`.

```sh
version=X.Y.Z
sha256sum --check --ignore-missing SHA256SUMS
```

Continue only if the downloaded file prints `OK`. In the same terminal, run the install command for your distribution.

### Install with APT

```sh
sudo apt install "./jobctl_${version}-1_$(dpkg --print-architecture).deb"
```

### Install with DNF

```sh
sudo dnf install "./jobctl-${version}-1.$(uname -m).rpm"
```

### Install with pacman

```sh
sudo pacman -U "./jobctl-${version}-1-x86_64.pkg.tar.zst"
```

### Verify, upgrade or remove

Run `command -v jobctl` and `jobctl --version` as your regular user. If you see an older version, check whether a previous Cargo or Homebrew install appears earlier on your `PATH`.

To upgrade, let workers finish, run `jobctl daemon stop`, then repeat the install with the newer package. To uninstall, stop the daemon and run `sudo apt remove jobctl`, `sudo dnf remove jobctl` or `sudo pacman -R jobctl`. Your task history stays in `JOBCTL_HOME` (default `~/.jobctl`).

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
