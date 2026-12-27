#!/usr/bin/env bash
# End-to-end: server + two crunchers + science-gateway submit/verify.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "${ROOT}"

if ! command -v docker >/dev/null 2>&1; then
  echo "docker is required for the live smoke test" >&2
  exit 1
fi

docker compose --profile smoke up -d --build mariadb boinc-server cruncher-a cruncher-b

echo "waiting for project HTTP..."
for i in $(seq 1 90); do
  if docker compose exec -T boinc-server curl -fsS http://127.0.0.1/pbd/ >/dev/null 2>&1; then
    # configure stamp means the hash_sweep app and submitter exist
    if docker compose exec -T boinc-server test -f /home/boincadm/projects/pbd/.pbd_configured; then
      break
    fi
  fi
  sleep 4
  if [[ "$i" -eq 90 ]]; then
    echo "server did not become ready" >&2
    docker compose logs --tail=200
    exit 1
  fi
done

# Give the clients a moment to attach.
sleep 10

docker compose --profile smoke run --rm gateway
status=$?

echo "---- server logs (tail) ----"
docker compose logs --tail=80 boinc-server cruncher-a cruncher-b || true
exit "${status}"
