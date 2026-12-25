#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

python3 -m py_compile \
  "${ROOT}/experiment/hash_sweep.py" \
  "${ROOT}/experiment/container/hash_sweep.py" \
  "${ROOT}/gateway/hash_job.py" \
  "${ROOT}/gateway/boinc_rpc.py" \
  "${ROOT}/gateway/submit_and_verify.py" \
  "${ROOT}/tests/test_hash_job.py" \
  "${ROOT}/tests/test_gateway_rpc.py" \
  "${ROOT}/tests/mock_boinc_server.py"

bash -n "${ROOT}/server/entrypoint.sh"
bash -n "${ROOT}/server/configure_project.sh"
bash -n "${ROOT}/cruncher/entrypoint.sh"
bash -n "${ROOT}/experiment/container/sandbox-run.sh"
bash -n "${ROOT}/scripts/lint.sh"
bash -n "${ROOT}/scripts/smoke.sh"
bash -n "${ROOT}/scripts/test.sh"

if command -v docker >/dev/null 2>&1; then
  docker compose -f "${ROOT}/docker-compose.yml" --profile smoke config >/dev/null
fi

echo "lint ok"
