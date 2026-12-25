#!/usr/bin/env bash
# One-time project setup. This is server stand-up, not the science-gateway path.
set -euo pipefail

PROJECT_ROOT="${PROJECT_ROOT:-/home/boincadm/projects/pbd}"
BOINC_SRC="${BOINC_SRC:-/opt/boinc}"
DB_HOST="${DB_HOST:-mariadb}"
DB_USER="${DB_USER:-boinc}"
DB_PASSWD="${DB_PASSWD:-boinc-pilot-db}"
DB_NAME="${DB_NAME:-pbd}"
URL_BASE="${URL_BASE:-http://boinc.local}"
SUBMIT_EMAIL="${SUBMIT_EMAIL:-submitter@palebluedot.local}"
SUBMIT_PASS="${SUBMIT_PASS:-pilot-submitter}"
SUBMIT_NAME="${SUBMIT_NAME:-pbd-submitter}"

APP_DIR="${PROJECT_ROOT}/apps/hash_sweep/1.00/x86_64-pc-linux-gnu"
install -d -o boincadm -g boincadm "${APP_DIR}"

WRAPPER_BIN=""
for candidate in \
  "${BOINC_SRC}/samples/wrapper/wrapper" \
  "${BOINC_SRC}/samples/wrapper/wrapper__x86_64-pc-linux-gnu" \
  "${BOINC_SRC}/samples/wrapper/wrapper.exe"
do
  if [[ -x "${candidate}" ]]; then
    WRAPPER_BIN="${candidate}"
    break
  fi
done
if [[ -z "${WRAPPER_BIN}" ]]; then
  echo "BOINC wrapper binary was not built" >&2
  find "${BOINC_SRC}/samples/wrapper" -maxdepth 2 -type f | head
  exit 1
fi

install -m 0755 -o boincadm -g boincadm "${WRAPPER_BIN}" "${APP_DIR}/wrapper"
install -m 0755 -o boincadm -g boincadm /opt/pbd/experiment/hash_sweep.py "${APP_DIR}/hash_sweep.py"
install -m 0644 -o boincadm -g boincadm /opt/pbd/experiment/version.xml "${APP_DIR}/version.xml"
install -m 0644 -o boincadm -g boincadm /opt/pbd/experiment/hash_sweep_in "${PROJECT_ROOT}/templates/hash_sweep_in"
install -m 0644 -o boincadm -g boincadm /opt/pbd/experiment/hash_sweep_out "${PROJECT_ROOT}/templates/hash_sweep_out"
install -m 0644 -o boincadm -g boincadm /opt/pbd/experiment/job.xml "${PROJECT_ROOT}/templates/job.xml"

python3 - <<'PY'
from pathlib import Path
import os
import xml.etree.ElementTree as ET

root = Path(os.environ.get("PROJECT_ROOT", "/home/boincadm/projects/pbd"))
project_xml = root / "project.xml"
tree = ET.parse(project_xml)
doc = tree.getroot()
names = [app.findtext("name") for app in doc.findall("app")]
if "hash_sweep" not in names:
    app = ET.SubElement(doc, "app")
    ET.SubElement(app, "name").text = "hash_sweep"
    ET.SubElement(app, "user_friendly_name").text = "Pale Blue Dot hash sweep"
    tree.write(project_xml, encoding="ISO-8859-1", xml_declaration=True)

config_path = root / "config.xml"
text = config_path.read_text(encoding="utf-8")
daemon = """
    <daemon>
      <cmd>sample_bitwise_validator -d 3 --app hash_sweep</cmd>
    </daemon>
    <daemon>
      <cmd>sample_assimilator -d 3 --app hash_sweep</cmd>
    </daemon>
"""
if "sample_bitwise_validator -d 3 --app hash_sweep" not in text:
    text = text.replace("</daemons>", daemon + "  </daemons>")
    config_path.write_text(text, encoding="utf-8")
PY

# Local pilot: stopforumspam.com is often unreachable from a lab VM, and
# BOINC's create_account RPC blocks on that HTTP check. Turn it off here.
PROJECT_INC="${PROJECT_ROOT}/html/project/project.inc"
if grep -q 'define("USE_STOPFORUMSPAM", true);' "${PROJECT_INC}"; then
  sed -i 's/define("USE_STOPFORUMSPAM", true);/define("USE_STOPFORUMSPAM", false);/' "${PROJECT_INC}"
fi

sudo -u boincadm -H bash -lc "cd '${PROJECT_ROOT}' && bin/xadd && bin/update_versions --noconfirm"

# Create the submitter through the public account RPC, then grant submit rights.
PASS_HASH="$(python3 - <<PY
import hashlib
email = "${SUBMIT_EMAIL}".lower()
password = "${SUBMIT_PASS}"
print(hashlib.md5((password + email).encode()).hexdigest())
PY
)"

# Apache may not be up yet; talk to PHP via the CLI is not an RPC.
# Create the account in the database the same way create_account.php would,
# then grant privileges with BOINC's own tool.
sudo -u boincadm -H bash -lc "cd '${PROJECT_ROOT}' && bin/start" || true

# Use mysql to see whether the user exists after we create it through PHP later.
# For first boot Apache is not running, so insert via BOINC's create_account
# after a temporary apache start.
apache2ctl start
sleep 1
curl -sS "http://127.0.0.1/pbd/create_account.php?email_addr=${SUBMIT_EMAIL}&passwd_hash=${PASS_HASH}&user_name=${SUBMIT_NAME}" >/tmp/create_account.xml \
  || curl -sS "${URL_BASE}/pbd/create_account.php?email_addr=${SUBMIT_EMAIL}&passwd_hash=${PASS_HASH}&user_name=${SUBMIT_NAME}" >/tmp/create_account.xml \
  || true

USER_ID="$(mysql -h "${DB_HOST}" -u "${DB_USER}" -p"${DB_PASSWD}" -N -e "SELECT id FROM user WHERE email_addr='${SUBMIT_EMAIL}'" "${DB_NAME}")"
if [[ -z "${USER_ID}" ]]; then
  echo "submitter account was not created" >&2
  cat /tmp/create_account.xml >&2 || true
  exit 1
fi

sudo -u boincadm -H bash -lc "cd '${PROJECT_ROOT}' && tools/manage_privileges grant '${USER_ID}' all || bin/manage_privileges grant '${USER_ID}' all || true"

# manage_privileges grants manage_all, which includes submit. If the tool lives
# only in the source tree, call that copy.
if [[ -x "${BOINC_SRC}/tools/manage_privileges" ]]; then
  sudo -u boincadm -H bash -lc "cd '${PROJECT_ROOT}' && '${BOINC_SRC}/tools/manage_privileges' grant '${USER_ID}' all" || true
fi

# Ensure submit_all is set even if manage_privileges only flipped manage_all.
mysql -h "${DB_HOST}" -u "${DB_USER}" -p"${DB_PASSWD}" "${DB_NAME}" <<SQL
INSERT INTO user_submit (user_id, quota, logical_start_time, submit_all, manage_all, max_jobs_in_progress)
VALUES (${USER_ID}, 0, 0, 1, 1, 0)
ON DUPLICATE KEY UPDATE submit_all=1, manage_all=1;
SQL

sudo -u boincadm -H bash -lc "cd '${PROJECT_ROOT}' && bin/stop" || true
apache2ctl stop || true

touch "${PROJECT_ROOT}/.pbd_configured"
chown boincadm:boincadm "${PROJECT_ROOT}/.pbd_configured"
echo "project configured; submitter user id ${USER_ID}"
