#!/usr/bin/env bash
# Local demonstration of the host-enforced flags Phase 1 must apply.
# This is not the BOINC docker_wrapper. It is the policy the verdict requires.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE="${PBD_HASH_IMAGE:-pbd-hash-sweep:pilot}"
WORKDIR="$(mktemp -d)"
trap 'rm -rf "$WORKDIR"' EXIT

if [[ $# -lt 1 ]]; then
  echo "usage: $0 INPUT_FILE [OUTPUT_FILE]" >&2
  exit 2
fi

cp "$1" "$WORKDIR/in"
# World-writable so a user-namespace mapped container root can write the result.
chmod 777 "$WORKDIR"
chmod 644 "$WORKDIR/in"

DOCKER=(docker)
if ! docker info >/dev/null 2>&1; then
  DOCKER=(sudo docker)
fi

"${DOCKER[@]}" build -t "$IMAGE" -f "$ROOT/container/Dockerfile" "$ROOT/container"
"${DOCKER[@]}" run --rm \
  --network=none \
  --memory=256m \
  --cpus=1 \
  --pids-limit=64 \
  --read-only \
  --tmpfs /tmp:rw,noexec,nosuid,size=16m \
  --cap-drop=ALL \
  --security-opt=no-new-privileges \
  --mount "type=bind,src=${WORKDIR},dst=/scratch" \
  "$IMAGE"

if [[ $# -ge 2 ]]; then
  cp "$WORKDIR/out" "$2"
else
  cat "$WORKDIR/out"
fi
