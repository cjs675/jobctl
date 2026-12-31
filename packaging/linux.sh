#!/usr/bin/env bash
# Convert one verified jobctl release archive without installing anything.
set -euo pipefail

if [[ $# != 1 || ! ${1##*/} =~ ^jobctl-v([0-9]+\.[0-9]+\.[0-9]+)-linux-(x86_64|arm64)\.tar\.gz$ ]]; then
  echo "Usage: bash packaging/linux.sh path/to/jobctl-vX.Y.Z-linux-{x86_64,arm64}.tar.gz" >&2
  exit 1
fi
export JOBCTL_VERSION=${BASH_REMATCH[1]} JOBCTL_ARCH=${BASH_REMATCH[2]}
config="$(cd "$(dirname "$0")" && pwd)/nfpm.yaml"
out=$(cd "$(dirname "$1")" && pwd)
name=${1##*/}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tar -xOf "$1" "${name%.tar.gz}/jobctl" > "$tmp/jobctl"
tar -xOf "$1" "${name%.tar.gz}/LICENSE" > "$tmp/LICENSE"

# nFPM runs on the build host. The archive determines the target architecture.
if [[ -z ${NFPM:-} ]]; then
  case "$(uname -sm)" in
    'Linux x86_64') host=x86_64; sha=494554fc9105c0bcea5c5e8e6cb9b4ac155ff5b22f27501c9e9e8d8803ca1c15 ;;
    'Linux aarch64') host=arm64; sha=c8fbda66464c76d0dff238ac6edbca5d818c14b333a10611f7dd9a492b7cefde ;;
    *) echo "Set NFPM to the absolute path of a local nfpm executable." >&2; exit 1 ;;
  esac
  url="https://github.com/goreleaser/nfpm/releases/download/v2.49.2/nfpm_2.49.2_Linux_${host}.tar.gz"
  curl -fsSL --retry 3 "$url" -o "$tmp/nfpm.tar.gz"
  echo "$sha  $tmp/nfpm.tar.gz" | sha256sum -c -
  tar -xzf "$tmp/nfpm.tar.gz" -C "$tmp" nfpm
  NFPM=$tmp/nfpm
fi

formats=(deb rpm)
if [[ $JOBCTL_ARCH == x86_64 ]]; then
  formats+=(archlinux)
fi
(
  cd "$tmp"
  for format in "${formats[@]}"; do
    "$NFPM" package --config "$config" --packager "$format" --target "$out/"
  done
)
