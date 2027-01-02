---
title: "Install jobctl"
description: "Install with Homebrew, APT, DNF or pacman, run the container image, or use a release archive or source build."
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

### Check for updates

`jobctl update` (v0.4) uses `curl` to check GitHub for the latest stable release without starting the daemon or changing your installation. Use `--json` for scripts. A newer development build stays on its current version.

On a Homebrew installation from `cjs675/tap`, run `jobctl update --install` to refresh Homebrew, check the formula version and upgrade jobctl. A pinned formula or a tap that hasn't caught up with GitHub blocks installation. The daemon refuses to stop if work is queued or running. The upgrade closes dashboards sharing this home. Reopen jobctl when it finishes.

The Homebrew binary is shared across homes. Finish work in all homes before a schema upgrade. Other installation methods can check for updates and follow the relevant instructions on this page.

### Automatic pre-migration backups

When a newer binary first opens an older database, it writes a standalone snapshot to `$JOBCTL_HOME/backups/jobctl-v<schema>-<timestamp>-<random>.db` before running any migration. The snapshot uses SQLite's backup API, so committed changes still in the WAL are included. The `backups/` directory is `0700`, the snapshot is `0600`, and jobctl verifies its schema version and `quick_check` before publishing it. If the backup fails — for example, no free space or a `backups/` symlink — startup stops and the schema is left unchanged.

Snapshots are kept indefinitely; delete old ones manually. To restore one, stop the daemon, move the current database aside, and copy the snapshot back:

```sh
jobctl daemon stop
mv ~/.jobctl/jobctl.db ~/.jobctl/jobctl.db.migrated
mv ~/.jobctl/jobctl.db-wal ~/.jobctl/jobctl.db.migrated-wal 2>/dev/null || true
mv ~/.jobctl/jobctl.db-shm ~/.jobctl/jobctl.db.migrated-shm 2>/dev/null || true
cp ~/.jobctl/backups/jobctl-v8-<timestamp>-<random>.db ~/.jobctl/jobctl.db
jobctl doctor   # confirm the old schema, then start with a matching binary
```

**Automatic updates are off by default.** Run `jobctl update --auto on` or enable them in the [dashboard](/dashboard#update-jobctl). When you press **Ctrl+C** twice to stop an idle daemon and exit, jobctl checks for a newer stable release and installs it through Homebrew. If a new daemon starts during the check, the upgrade waits for another shutdown. There is no background timer. Pressing **q** or running `jobctl daemon stop` skips the check.

The preference is saved in `$JOBCTL_HOME/auto-update`. Run `jobctl update --auto off` to disable it. Changing the setting requires no network connection.

## Run with Docker

The [GitHub Container Registry image](https://github.com/users/cjs675/packages/container/package/jobctl) includes jobctl and Git for Linux on AMD64 and ARM64. Docker selects the architecture. Pin a release for repeatable installs or use `latest` for the current stable release.

```sh
image=ghcr.io/cjs675/jobctl:0.5.0
docker pull "$image"
docker run --rm "$image" --version
docker run --rm --init -it "$image"
```

The last command opens a temporary dashboard. Press **q** to exit. Exiting removes this container, including its tasks and daemon.

### Keep tasks between sessions

Run the daemon in the foreground of a detached container. A named volume stores its private `JOBCTL_HOME` at `/data/jobctl`. Run all clients inside the same container.

```sh
docker run -d --name jobctl --init -v jobctl-data:/data "$image" serve
docker exec jobctl jobctl assign demo worker-a "Investigate the balance cache"
docker exec -it jobctl jobctl
```

Here **q** exits only the dashboard. Reopen it with `docker exec -it jobctl jobctl`. When idle, stop the daemon with `docker exec jobctl jobctl daemon stop`. Run `docker start jobctl` to resume. To upgrade, back up the volume, remove the stopped container with `docker rm jobctl` and repeat the detached launch with the new image and the same volume.

The image runs as a non-root user. For [automatic dispatch](/worktrees), install the [worker CLIs](/workers) in a derived image. Supply credentials at runtime and authenticate before starting the daemon. Mount a dedicated, writable parent directory at `/work` so Git can create sibling worktrees alongside the checkout. Keep that mount path consistent on restart. A manual handoff needs no provider credentials.

## Linux package managers

We test installs on Ubuntu 24.04, Debian 13, Fedora and Arch Linux. APT, DNF or pacman installs `/usr/bin/jobctl` and tracks dependencies. Installing a local package does not add a software repository or enable automatic jobctl updates.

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

Starting with v0.3.0, download the package for your system and `SHA256SUMS` from the same [GitHub release](https://github.com/cjs675/jobctl/releases/latest) into a fresh directory. Open that directory and set `version` to the release number without the leading `v`.

```sh
version=0.5.0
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
| macOS | Intel (v0.5.0) | `macos-x86_64.tar.gz` |

The release workflow on `main` builds macOS archives for Apple Silicon only. For newer versions on Intel Macs, see [Build from source](#build-from-source).

Linux binaries are built and tested on Ubuntu 24.04 with glibc. For older distributions or a different libc, try a source build. macOS binaries lack Apple Developer ID signing and notarization. If Gatekeeper blocks a download, build from source.

### Windows

Use the Linux archive inside [WSL 2](https://learn.microsoft.com/en-us/windows/wsl/install) with Ubuntu 24.04. Run the daemon, Git and your worker CLIs in the same Linux distribution. Keep repositories and `~/.jobctl` in the [Linux filesystem](https://learn.microsoft.com/en-us/windows/wsl/filesystems), for example under `/home/yourname`. CI tests Linux directly. WSL is unverified and there is no native Windows executable.

## Verify and install

Open the download directory. Set `pkg` to your archive name without `.tar.gz`. This example uses Linux on x86_64.

```sh
pkg=jobctl-v0.5.0-linux-x86_64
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
