# Railway / local image for the Phase 1 coordinator.
# Railway rejects Dockerfile VOLUME; persist state with a Railway volume at /data.
# Build from the repository root:
#   docker build -f boinc-pilot/Dockerfile .
# or from boinc-pilot/ (Railway root directory):
#   docker build -t pbd-coordinator ./boinc-pilot
# Stock BOINC remains in server/ for the Phase 0.5 harness.

FROM python:3.12-slim

ENV PYTHONDONTWRITEBYTECODE=1 \
    PYTHONUNBUFFERED=1 \
    PBD_DATA_DIR=/data \
    PORT=8080

RUN apt-get update \
    && apt-get install -y --no-install-recommends nodejs \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY . /tmp/src
RUN python3 - <<'PY'
from pathlib import Path
import shutil

src = Path("/tmp/src")
app = Path("/app")

def copytree(name: str, dest: Path) -> None:
    source = src / name
    if source.is_dir():
        shutil.copytree(source, dest, dirs_exist_ok=True)

if (src / "coordinator" / "app.py").is_file():
    copytree("coordinator", app / "coordinator")
    copytree("experiment", app / "experiment")
    if (src / "healthcheck.py").is_file():
        shutil.copy(src / "healthcheck.py", app / "healthcheck.py")
elif (src / "boinc-pilot" / "coordinator" / "app.py").is_file():
    copytree("boinc-pilot/coordinator", app / "coordinator")
    copytree("boinc-pilot/experiment", app / "experiment")
    copytree("boinc-server", app / "boinc-server")
    copytree("runner/fixtures", app / "runner" / "fixtures")
    shutil.copy(src / "boinc-pilot" / "healthcheck.py", app / "healthcheck.py")
else:
    raise SystemExit("Docker context is missing the coordinator sources")
PY

RUN mkdir -p /data
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD ["python3", "/app/healthcheck.py"]

CMD ["python3", "-m", "coordinator"]
