#!/usr/bin/env bash
# Check the installed CLI and a persistent single-daemon handoff.
set -euo pipefail
image=$1
version=$2
test "$(docker run --rm "$image" --version)" = "jobctl $version"
volume=$(docker volume create)
name="jobctl-test-$$"
cleanup() {
  docker rm -f "$name" >/dev/null 2>&1 || true
  docker volume rm "$volume" >/dev/null
}
trap cleanup EXIT

docker run -d --name "$name" --init -v "$volume:/data" "$image" serve
docker exec "$name" sh -ec 'test "$(id -u)" != 0 && git --version && test -w /work'
cli() { docker exec "$name" jobctl --no-start "$@"; }
for _ in {1..30}; do
  if cli daemon status | grep -q running; then break; fi
  sleep 0.2
done
cli assign demo worker "Check persistence"
cli --as worker start 1
cli --as worker submit 1 "Container verified"
cli approve 1 "Reviewed"
cli daemon stop
test "$(timeout 15 docker wait "$name")" = 0
docker run --rm --init -v "$volume:/data" "$image" board demo | grep -q approved
