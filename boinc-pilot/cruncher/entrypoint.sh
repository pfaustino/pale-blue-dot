#!/usr/bin/env bash
set -euo pipefail

PROJECT_URL="${PROJECT_URL:-http://boinc.local/pbd/}"
EMAIL="${CRUNCHER_EMAIL:-cruncher@palebluedot.local}"
PASSWORD="${CRUNCHER_PASSWORD:-pilot-cruncher}"
NAME="${CRUNCHER_NAME:-pbd-cruncher}"
DATA_DIR="${BOINC_DATA_DIR:-/var/lib/boinc}"

mkdir -p "${DATA_DIR}"
cd "${DATA_DIR}"

cat > cc_config.xml <<'EOF'
<cc_config>
  <log_flags>
    <task>1</task>
    <cpu_sched>1</cpu_sched>
    <sched_ops>1</sched_ops>
  </log_flags>
  <options>
    <report_results_immediately>1</report_results_immediately>
  </options>
</cc_config>
EOF

cat > global_prefs_override.xml <<'EOF'
<global_preferences>
  <run_if_user_active>1</run_if_user_active>
  <run_gpu_if_user_active>1</run_gpu_if_user_active>
  <run_on_batteries>1</run_on_batteries>
  <idle_time_to_run>0</idle_time_to_run>
  <suspend_cpu_usage>0</suspend_cpu_usage>
  <max_ncpus_pct>100</max_ncpus_pct>
</global_preferences>
EOF

PASS_HASH="$(EMAIL="${EMAIL}" PASSWORD="${PASSWORD}" python3 - <<'PY'
import hashlib, os
email = os.environ["EMAIL"].lower()
password = os.environ["PASSWORD"]
print(hashlib.md5((password + email).encode()).hexdigest())
PY
)"

echo "waiting for project ${PROJECT_URL}"
for i in $(seq 1 90); do
  if curl -fsS --max-time 5 "${PROJECT_URL}" >/dev/null; then
    break
  fi
  sleep 2
  if [[ "$i" -eq 90 ]]; then
    echo "project URL never became ready" >&2
    exit 1
  fi
done

AUTH=""
for i in $(seq 1 20); do
  curl -sS --max-time 10 "${PROJECT_URL}create_account.php?email_addr=${EMAIL}&passwd_hash=${PASS_HASH}&user_name=${NAME}" >/tmp/account.xml || true
  AUTH="$(python3 - <<'PY'
import xml.etree.ElementTree as ET
from pathlib import Path
text = Path("/tmp/account.xml").read_text(encoding="utf-8", errors="replace")
try:
    root = ET.fromstring(text)
except ET.ParseError:
    print("")
else:
    print(root.findtext("authenticator") or "")
PY
)"
  if [[ -z "${AUTH}" ]]; then
    AUTH="$(curl -sS --max-time 10 "${PROJECT_URL}lookup_account.php?email_addr=${EMAIL}&passwd_hash=${PASS_HASH}" | python3 -c 'import sys,xml.etree.ElementTree as ET
try:
    print(ET.fromstring(sys.stdin.read()).findtext("authenticator") or "")
except Exception:
    print("")
')"
  fi
  if [[ -n "${AUTH}" ]]; then
    break
  fi
  sleep 2
done
if [[ -z "${AUTH}" ]]; then
  echo "could not obtain account authenticator" >&2
  cat /tmp/account.xml >&2 || true
  exit 1
fi

# Ubuntu's boinc-client package installs the daemon as `boinc`.
boinc --dir "${DATA_DIR}" --daemon --allow_multiple_clients
sleep 3
boinccmd --project_attach "${PROJECT_URL}" "${AUTH}"
echo "attached ${NAME} to ${PROJECT_URL}"

while true; do
  if ! pgrep -x boinc >/dev/null && ! pgrep -f boinc_client >/dev/null; then
    echo "boinc client exited" >&2
    exit 1
  fi
  boinccmd --project "${PROJECT_URL}" update || true
  sleep 15
done
