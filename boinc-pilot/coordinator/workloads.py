"""Build and describe the runtime workload bundle runners download."""

from __future__ import annotations

import hashlib
import json
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EXPERIMENT = ROOT / "experiment"

CAUSES = (
    {
        "cause_id": "lung-cancer",
        "title": "Lung cancer",
        "units": 4,
    },
    {
        "cause_id": "alzheimers",
        "title": "Alzheimer's",
        "units": 4,
    },
    {
        "cause_id": "ocean-modeling",
        "title": "Ocean modeling",
        "units": 4,
    },
)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def build_workload_zip(dest: Path) -> str:
    dest.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(dest, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        archive.write(EXPERIMENT / "hash_sweep.py", arcname="hash_sweep.py")
        archive.write(EXPERIMENT / "sample-input.txt", arcname="sample-input.txt")
        archive.writestr(
            "README.txt",
            "Pale Blue Dot Phase 1 workload bundle.\n"
            "Run hash_sweep.py against the leased payload and return the SHA-256 "
            "of the output file bytes.\n",
        )
    return sha256_file(dest)


def seed_units() -> list[dict]:
    units: list[dict] = []
    for cause in CAUSES:
        for index in range(cause["units"]):
            start = index * 250
            payload = {
                "seed": f"pale-blue-dot:{cause['cause_id']}:{index}",
                "start": start,
                "count": 250,
            }
            units.append(
                {
                    "work_unit_id": f"{cause['cause_id']}-{index:03d}",
                    "cause_id": cause["cause_id"],
                    "payload": payload,
                }
            )
    return units


def manifest_dict(base_url: str, zip_sha256: str) -> dict:
    base = base_url.rstrip("/")
    return {
        "name": "pale-blue-dot",
        "protocol": "pbd-boinc-coordinator/1",
        "workload_url": f"{base}/workloads/pale-blue-dot-workloads.zip",
        "workload_sha256": zip_sha256,
        "checksum_url": f"{base}/workloads/pale-blue-dot-workloads.zip.sha256",
        "causes": [
            {"cause_id": cause["cause_id"], "title": cause["title"]} for cause in CAUSES
        ],
        "endpoints": {
            "health": f"{base}/health",
            "register": f"{base}/api/boinc/register",
            "lease": f"{base}/api/boinc/lease",
            "submit": f"{base}/api/boinc/submit",
            "stats": f"{base}/api/boinc/stats",
        },
    }


def write_json(path: Path, payload: dict) -> None:
    path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
