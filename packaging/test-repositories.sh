#!/usr/bin/env bash
# Exercise both signature checks in clean distributions before publication.
set -euo pipefail
repo=$(realpath "$1")
version=${2:?Expected jobctl version}
for image in ubuntu:24.04 debian:trixie fedora:latest; do
  docker run --rm -v "$repo:/repo:ro" "$image" bash -euc '
    if command -v apt-get >/dev/null; then
      echo "deb [signed-by=/repo/jobctl.asc] file:/repo/apt ./" > /etc/apt/sources.list.d/jobctl.list
      apt-get update --error-on=any
      DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends jobctl
    else
      install -Dm644 /repo/jobctl.asc /etc/pki/rpm-gpg/jobctl.asc
      sed "s|^baseurl=.*|baseurl=file:///repo/rpm/$(uname -m)/|" /repo/jobctl.repo > /etc/yum.repos.d/jobctl.repo
      dnf install -y jobctl
    fi
    test "$(jobctl --version)" = "jobctl $1"
    jobctl board --json | grep -Fx "[]"
    jobctl daemon stop
  ' bash "$version"
done
