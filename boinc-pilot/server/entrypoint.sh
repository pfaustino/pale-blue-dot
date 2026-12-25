#!/usr/bin/env bash
set -euo pipefail

PROJECT="${PROJECT:-pbd}"
PROJECT_ROOT="${PROJECT_ROOT:-/home/boincadm/projects/pbd}"
URL_BASE="${URL_BASE:-http://boinc.local}"
DB_HOST="${DB_HOST:-mariadb}"
DB_USER="${DB_USER:-boinc}"
DB_PASSWD="${DB_PASSWD:-boinc-pilot-db}"
DB_NAME="${DB_NAME:-pbd}"
BOINC_SRC="${BOINC_SRC:-/opt/boinc}"

mkdir -p /home/boincadm/projects
chown -R boincadm:boincadm /home/boincadm/projects
chmod 711 /home/boincadm

apply_pilot_patches() {
  local root="$1"
  local inc="${root}/html/inc/util_basic.inc"
  local proj="${root}/html/project/project.inc"
  # PHP 8: libxml_disable_entity_loader(true) makes the next
  # simplexml_load_file() fail, which breaks remote job submission.
  if [[ -f "${inc}" ]] && grep -q 'libxml_disable_entity_loader(true)' "${inc}"; then
    sed -i 's/@libxml_disable_entity_loader(true);/\/\/ libxml_disable_entity_loader disabled for PHP 8 file loads/' "${inc}"
  fi
  if [[ -f "${proj}" ]] && grep -q 'define("USE_STOPFORUMSPAM", true);' "${proj}"; then
    sed -i 's/define("USE_STOPFORUMSPAM", true);/define("USE_STOPFORUMSPAM", false);/' "${proj}"
  fi
}

echo "waiting for MariaDB at ${DB_HOST}..."
for i in $(seq 1 60); do
  if mysqladmin ping -h "${DB_HOST}" -u "${DB_USER}" -p"${DB_PASSWD}" --silent; then
    break
  fi
  sleep 2
  if [[ "$i" -eq 60 ]]; then
    echo "MariaDB did not become ready" >&2
    exit 1
  fi
done

if [[ ! -f "${PROJECT_ROOT}/config.xml" ]]; then
  echo "creating BOINC project ${PROJECT}"
  sudo -u boincadm -H bash -lc "
    cd '${BOINC_SRC}/tools'
    ./make_project --no_query --delete_prev_inst --drop_db_first \
      --project_root '${PROJECT_ROOT}' \
      --url_base '${URL_BASE}' \
      --db_host '${DB_HOST}' \
      --db_user '${DB_USER}' \
      --db_passwd '${DB_PASSWD}' \
      --db_name '${DB_NAME}' \
      --user_name boincadm \
      '${PROJECT}' 'Pale Blue Dot BOINC pilot'
  "
fi

CONF_SRC="${PROJECT_ROOT}/${PROJECT}.httpd.conf"
if [[ -f "${CONF_SRC}" ]]; then
  cp "${CONF_SRC}" /etc/apache2/sites-enabled/pbd.conf
fi

if [[ ! -f "${PROJECT_ROOT}/.pbd_configured" ]]; then
  /opt/pbd/configure_project.sh
fi

apply_pilot_patches "${PROJECT_ROOT}"

# Keep job templates in sync with the harness files baked into the image.
if [[ -f /opt/pbd/experiment/hash_sweep_in ]]; then
  install -m 0644 -o boincadm -g boincadm /opt/pbd/experiment/hash_sweep_in "${PROJECT_ROOT}/templates/hash_sweep_in"
  install -m 0644 -o boincadm -g boincadm /opt/pbd/experiment/hash_sweep_out "${PROJECT_ROOT}/templates/hash_sweep_out"
  install -m 0644 -o boincadm -g boincadm /opt/pbd/experiment/job.xml "${PROJECT_ROOT}/templates/job.xml"
fi

# Apache needs to traverse the project owner's home directory.
chmod 711 /home/boincadm
chown -R boincadm:boincadm "${PROJECT_ROOT}"

apache2ctl start

sudo -u boincadm -H bash -lc "cd '${PROJECT_ROOT}' && bin/start"

echo "BOINC project is up at ${URL_BASE}/${PROJECT}/"
# Keep the container in the foreground and surface daemon logs.
shopt -s nullglob
tail -F "${PROJECT_ROOT}"/log_*/scheduler.log \
        "${PROJECT_ROOT}"/log_*/sample_bitwise_validator.log \
        /var/log/apache2/error.log
