#!/usr/bin/env bash
# Test the real package manager and the installed binary on the native runner.
set -euo pipefail
expected=$(target/release/jobctl --version)
check() {
  docker run --rm -v "$PWD/target/dist:/dist:ro" -w /dist "$1" bash -euc '
    case "$1" in
      apt) apt-get update && apt-get install -y ./jobctl_*.deb ;;
      dnf) dnf install -y ./jobctl-*.rpm ;;
      pacman) pacman -Syu --noconfirm git && pacman -U --noconfirm ./jobctl-*.pkg.tar.zst ;;
    esac
    test "$(jobctl --version)" = "$2"
    git --version
    jobctl assign demo worker "Verify installation"
    jobctl board demo | grep -q "Verify installation"
    jobctl daemon stop
  ' bash "$2" "$expected"
}
check ubuntu:24.04 apt
check fedora:latest dnf
if [[ $(uname -m) == x86_64 ]]; then
  check archlinux:base pacman
fi
