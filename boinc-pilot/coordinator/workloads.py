"""Build and describe the runtime Universal Loader bundle runners download."""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import time
import urllib.request
import zipfile
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
REPO_ROOT = Path(__file__).resolve().parents[2]
BUNDLE_NAME = "pale-blue-dot-workloads.zip"
# Causes that every published pilot bundle already contains. A coordinator that
# cannot pack locally still has to start from that release while a new cause is
# waiting to be republished.
BASELINE_CAUSE_IDS = (
    "lung-cancer",
    "parkinsons",
    "alzheimers",
    "epilepsy",
    "climate-oceans",
    "antimicrobial-resistance",
    "clean-energy",
)
CAUSE_IDS = BASELINE_CAUSE_IDS + ("neglected-diseases",)
COMPUTE_REVISION = {
    "lung-cancer": 1,
    "parkinsons": 1,
    "alzheimers": 1,
    "epilepsy": 1,
    "climate-oceans": 1,
    "antimicrobial-resistance": 1,
    "clean-energy": 1,
    "neglected-diseases": 1,
}
CAUSE_COMPUTE_FILES = {
    "lung-cancer": ("shaders/lung-cancer-docking.wgsl", "workloads/lung-cancer.js"),
    "parkinsons": ("shaders/parkinsons-gait.wgsl", "workloads/parkinsons.js"),
    "alzheimers": ("shaders/alzheimers-spectral.wgsl", "workloads/alzheimers.js"),
    "epilepsy": ("shaders/epilepsy-line-length.wgsl", "lib/line-length.js"),
    "climate-oceans": ("shaders/climate-oceans.wgsl", "workloads/climate-oceans.js"),
    "antimicrobial-resistance": ("shaders/amr-kmer.wgsl", "workloads/antimicrobial-resistance.js"),
    "clean-energy": ("shaders/clean-energy-battery.wgsl", "workloads/clean-energy.js"),
    "neglected-diseases": (
        "workloads/neglected-diseases.js",
        "docking/engine.json",
        "docking/job.json",
        "docking/5U04_receptor.pdbqt",
    ),
}


def _normalize_newlines(data: bytes) -> bytes:
    return data.replace(b"\r\n", b"\n")


def compute_fingerprints_from_zip(bundle_path: Path | str) -> dict[str, str]:
    """Hash the files that determine each cause's verified result.

    Newlines are normalized so the published live bundle and a freshly packed
    bundle with the same computation produce the same fingerprint.
    """
    path = Path(bundle_path)
    fingerprints: dict[str, str] = {}
    with zipfile.ZipFile(path) as archive:
        names = set(archive.namelist())
        project = {}
        if "project.json" in names:
            try:
                project = json.loads(archive.read("project.json").decode("utf-8"))
            except (UnicodeDecodeError, json.JSONDecodeError):
                project = {}
        packed = project.get("computeFingerprints") if isinstance(project, dict) else None
        revisions = project.get("computeRevisions") if isinstance(project, dict) else None
        for cause_id in CAUSE_IDS:
            if isinstance(packed, dict) and packed.get(cause_id):
                fingerprints[cause_id] = str(packed[cause_id])
                continue
            digest = hashlib.sha256()
            digest.update(cause_id.encode("utf-8"))
            digest.update(b"\n")
            revision = COMPUTE_REVISION.get(cause_id, 1)
            if isinstance(revisions, dict) and revisions.get(cause_id):
                revision = int(revisions[cause_id])
            digest.update(str(revision).encode("utf-8"))
            for name in CAUSE_COMPUTE_FILES.get(cause_id, ()):
                digest.update(b"\n")
                digest.update(name.encode("utf-8"))
                digest.update(b"\n")
                digest.update(_normalize_newlines(archive.read(name) if name in names else b""))
            fingerprints[cause_id] = digest.hexdigest()
    return fingerprints
DEFAULT_RELEASE_MANIFEST_URL = (
    "https://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/boinc-manifest.json"
)
DEFAULT_RELEASE_BUNDLE_URL = (
    "https://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/pale-blue-dot-workloads.zip"
)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _pack_js_candidates() -> list[Path]:
    env_path = os.environ.get("PBD_PACK_JS")
    candidates = []
    if env_path:
        candidates.append(Path(env_path))
    candidates.extend(
        [
            REPO_ROOT / "boinc-server" / "pack.js",
            Path("/app/boinc-server/pack.js"),
            ROOT / "boinc-server" / "pack.js",
        ]
    )
    return candidates


def find_pack_js() -> Path | None:
    for candidate in _pack_js_candidates():
        if candidate.is_file():
            return candidate
    return None


def _node_bin() -> str | None:
    return shutil.which("node") or shutil.which("nodejs")


STAGING_DIRNAME = ".bundle-staging"


def release_manifest_url() -> str:
    return os.environ.get("PBD_RELEASE_MANIFEST_URL") or DEFAULT_RELEASE_MANIFEST_URL


def release_bundle_url() -> str:
    return os.environ.get("PBD_RELEASE_BUNDLE_URL") or DEFAULT_RELEASE_BUNDLE_URL


def refresh_from_release_enabled() -> bool:
    """Poll the published release when this process cannot pack locally, or when tests point at a mock release."""
    if os.environ.get("PBD_RELEASE_MANIFEST_URL") or os.environ.get("PBD_RELEASE_BUNDLE_URL"):
        return True
    if os.environ.get("PBD_BUNDLE_REFRESH") == "1":
        return True
    return find_pack_js() is None or _node_bin() is None


def _download_bytes(url: str, attempts: int | None = None) -> bytes:
    if attempts is None:
        attempts = max(1, int(os.environ.get("PBD_DOWNLOAD_ATTEMPTS") or "5"))
    last_error: Exception | None = None
    for attempt in range(attempts):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "PaleBlueDotCoordinator/1"})
            with urllib.request.urlopen(req, timeout=60) as resp:
                return resp.read()
        except Exception as exc:  # noqa: BLE001 - retry transient GitHub/CDN failures
            last_error = exc
            if attempt == attempts - 1:
                break
            time.sleep(1.5 * (2 ** attempt))
    raise RuntimeError(f"failed to download {url}: {last_error}")


def _download(url: str, dest: Path, attempts: int = 5) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(_download_bytes(url, attempts=attempts))


def _manifest_sha(manifest: dict[str, Any]) -> str:
    return str(manifest.get("sha256") or manifest.get("workload_sha256") or "").strip().lower()


def _validate_project(project: dict[str, Any]) -> None:
    cause_ids = [
        cause.get("id")
        for cause in project.get("causes") or []
        if isinstance(cause, dict) and cause.get("id")
    ]
    missing = [cause_id for cause_id in BASELINE_CAUSE_IDS if cause_id not in cause_ids]
    if missing:
        raise RuntimeError(f"workload bundle missing causes: {', '.join(missing)}")


def fetch_release_manifest(manifest_url: str | None = None) -> dict[str, Any]:
    manifest_url = manifest_url or release_manifest_url()
    manifest = json.loads(_download_bytes(manifest_url).decode("utf-8"))
    if not isinstance(manifest, dict):
        raise RuntimeError("release manifest is not an object")
    sha = _manifest_sha(manifest)
    if not sha:
        raise RuntimeError("release manifest is missing bundle SHA-256")
    manifest["sha256"] = sha
    manifest["workload_sha256"] = sha
    return manifest


def fetch_release_bundle(
    staging_dir: Path,
    manifest_url: str | None = None,
    bundle_url: str | None = None,
) -> dict[str, Any]:
    """Download a published release into staging and accept it only when the pair is consistent."""
    staging_dir.mkdir(parents=True, exist_ok=True)
    manifest_url = manifest_url or release_manifest_url()
    bundle_url = bundle_url or release_bundle_url()
    manifest = json.loads(_download_bytes(manifest_url).decode("utf-8"))
    if not isinstance(manifest, dict):
        raise RuntimeError("release manifest is not an object")
    zip_bytes = _download_bytes(bundle_url)
    digest = sha256_bytes(zip_bytes)
    expected = _manifest_sha(manifest)
    if not expected or expected != digest:
        raise RuntimeError("downloaded Universal Loader bundle SHA-256 mismatch")
    confirm = json.loads(_download_bytes(manifest_url).decode("utf-8"))
    if not isinstance(confirm, dict) or _manifest_sha(confirm) != digest:
        raise RuntimeError("release manifest changed during download")
    bundle_path = staging_dir / BUNDLE_NAME
    manifest_path = staging_dir / "boinc-manifest.json"
    bundle_path.write_bytes(zip_bytes)
    manifest["sha256"] = digest
    manifest["workload_sha256"] = digest
    write_json(manifest_path, manifest)
    project = read_project_from_zip(bundle_path)
    _validate_project(project)
    return {
        "bundle_path": bundle_path,
        "manifest": manifest,
        "sha256": digest,
        "project": project,
    }


def install_packed_bundle(packed: dict[str, Any], dest_dir: Path) -> dict[str, Any]:
    dest_dir.mkdir(parents=True, exist_ok=True)
    src_bundle = Path(packed["bundle_path"])
    src_manifest = src_bundle.parent / "boinc-manifest.json"
    dest_bundle = dest_dir / BUNDLE_NAME
    dest_manifest = dest_dir / "boinc-manifest.json"
    tmp_bundle = dest_dir / f".{BUNDLE_NAME}.tmp"
    tmp_manifest = dest_dir / ".boinc-manifest.json.tmp"
    tmp_bundle.write_bytes(src_bundle.read_bytes())
    tmp_manifest.write_text(src_manifest.read_text(encoding="utf-8"), encoding="utf-8")
    tmp_bundle.replace(dest_bundle)
    tmp_manifest.replace(dest_manifest)
    digest = packed["sha256"]
    (dest_dir / f"{BUNDLE_NAME}.sha256").write_text(digest + "\n", encoding="utf-8")
    cached = _cached_bundle(dest_dir)
    if cached is None:
        raise RuntimeError("installed workload bundle failed validation")
    return cached


def _download_release_bundle(
    out_dir: Path,
    manifest_url: str | None = None,
    bundle_url: str | None = None,
) -> dict[str, Any]:
    staging = out_dir / STAGING_DIRNAME
    packed = fetch_release_bundle(staging, manifest_url=manifest_url, bundle_url=bundle_url)
    return install_packed_bundle(packed, out_dir)


def _cached_bundle(out_dir: Path) -> dict[str, Any] | None:
    manifest_path = out_dir / "boinc-manifest.json"
    bundle_path = out_dir / BUNDLE_NAME
    if not manifest_path.is_file() or not bundle_path.is_file():
        return None
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        digest = sha256_file(bundle_path)
        expected = manifest.get("sha256") or manifest.get("workload_sha256")
        if expected and expected != digest:
            return None
        manifest["sha256"] = digest
        project = read_project_from_zip(bundle_path)
        _validate_project(project)
        return {
            "bundle_path": bundle_path,
            "manifest": manifest,
            "sha256": digest,
            "project": project,
        }
    except (OSError, json.JSONDecodeError, RuntimeError, zipfile.BadZipFile):
        return None


def pack_universal_loader(
    out_dir: Path,
    force_release: bool = False,
    manifest_url: str | None = None,
    bundle_url: str | None = None,
) -> dict[str, Any]:
    """Pack the Universal Loader bundle, or download the published release bundle."""
    out_dir.mkdir(parents=True, exist_ok=True)
    pack_js = find_pack_js()
    node = _node_bin()
    if force_release or pack_js is None or node is None:
        last_error: Exception | None = None
        for attempt in range(4):
            try:
                return _download_release_bundle(
                    out_dir, manifest_url=manifest_url, bundle_url=bundle_url
                )
            except Exception as exc:  # noqa: BLE001 - mid-republish SHA mismatch or transient CDN error
                last_error = exc
                cached = _cached_bundle(out_dir)
                if cached is not None and attempt == 3:
                    return cached
                time.sleep(1.5 * (2 ** attempt))
        cached = _cached_bundle(out_dir)
        if cached is not None:
            return cached
        raise RuntimeError(f"unable to download the published workload bundle: {last_error}")
    env = os.environ.copy()
    subprocess.run(
        [node, str(pack_js), str(out_dir)],
        check=True,
        env=env,
        cwd=str(pack_js.parent),
    )
    manifest_path = out_dir / "boinc-manifest.json"
    bundle_path = out_dir / BUNDLE_NAME
    if not manifest_path.is_file() or not bundle_path.is_file():
        raise RuntimeError("Universal Loader packer did not write the manifest and bundle")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    digest = sha256_file(bundle_path)
    if manifest.get("sha256") != digest:
        raise RuntimeError("packed Universal Loader bundle SHA-256 mismatch")
    return {
        "bundle_path": bundle_path,
        "manifest": manifest,
        "sha256": digest,
        "project": read_project_from_zip(bundle_path),
    }


def read_project_from_zip(bundle_path: Path) -> dict[str, Any]:
    with zipfile.ZipFile(bundle_path) as archive:
        raw = archive.read("project.json")
    project = json.loads(raw.decode("utf-8"))
    if not isinstance(project, dict) or not project.get("causes"):
        raise RuntimeError("workload bundle is missing project.json causes")
    return project


def _tier_slices(spec: dict[str, Any], offline: bool) -> list[dict[str, Any]]:
    if offline:
        slices = spec.get("offlineSlices") or []
    else:
        slices = spec.get("slices") or []
    return [item for item in slices if isinstance(item, dict)]


def _record_backed(spec: dict[str, Any]) -> bool:
    return bool(spec.get("records"))


def cause_seed_offset(project: dict[str, Any], cause_id: str) -> int:
    for cause in project.get("causes") or []:
        if cause.get("id") == cause_id:
            return int(cause.get("seedOffset") or 0)
    return 0


def tier_slices(project: dict[str, Any], cause_id: str, tier: int, offline: bool) -> list[dict[str, Any]]:
    catalog = (project.get("catalogs") or {}).get(cause_id) or {}
    spec = (catalog.get("tiers") or {}).get(str(tier)) or (catalog.get("tiers") or {}).get(tier) or {}
    if not isinstance(spec, dict):
        return []
    return _tier_slices(spec, offline)


def _cause_meta(project: dict[str, Any], cause_id: str) -> dict[str, Any]:
    for cause in project.get("causes") or []:
        if isinstance(cause, dict) and cause.get("id") == cause_id:
            return cause
    return {}


def _tier_spec(project: dict[str, Any], cause_id: str, tier: int) -> dict[str, Any]:
    catalog = (project.get("catalogs") or {}).get(cause_id) or {}
    spec = (catalog.get("tiers") or {}).get(str(tier)) or (catalog.get("tiers") or {}).get(tier) or {}
    return spec if isinstance(spec, dict) else {}


def _dataset_id_label(dataset_id: Any) -> str:
    ident = str(dataset_id or "")
    if not ident:
        return ""
    if ident == "chbmit":
        return "PhysioNet CHB-MIT"
    if ident == "siena":
        return "PhysioNet Siena Scalp EEG"
    if ident.startswith("ds"):
        return "OpenNeuro " + ident
    if ident.startswith("nm"):
        return "NEMAR " + ident
    return ""


def record_tier(unit: dict[str, Any] | None) -> int:
    payload = unit or {}
    slice_obj = payload.get("slice") if isinstance(payload.get("slice"), dict) else payload
    if not isinstance(slice_obj, dict):
        slice_obj = {}
    for candidate in (slice_obj.get("tier"), payload.get("tier")):
        try:
            if candidate is not None and str(candidate) != "":
                return int(candidate)
        except (TypeError, ValueError):
            pass
    unit_id = str(payload.get("unitId") or payload.get("work_unit_id") or "")
    if "-t" in unit_id:
        rest = unit_id.rsplit("-t", 1)[-1]
        head = rest.split("-", 1)[0]
        if head.isdigit():
            return int(head)
    return 1


def unit_labels(project: dict[str, Any], cause_id: str, unit: dict[str, Any] | None) -> dict[str, Any]:
    payload = unit or {}
    slice_obj = payload.get("slice") if isinstance(payload.get("slice"), dict) else {}
    tier = record_tier(payload)
    spec = _tier_spec(project, cause_id, tier)
    mission = spec.get("mission") if isinstance(spec.get("mission"), dict) else {}
    cause = _cause_meta(project, cause_id)
    dataset = (
        str(slice_obj.get("source") or "").strip()
        or str(mission.get("dataset") or "").strip()
        or _dataset_id_label(slice_obj.get("datasetId"))
        or str(payload.get("dataset") or "").strip()
        or str(cause.get("dataset") or "").strip()
    )
    license_name = (
        str(slice_obj.get("license") or "").strip()
        or str(mission.get("license") or "").strip()
        or str(payload.get("license") or "").strip()
        or str(cause.get("license") or "").strip()
    )
    study_title = (
        str(mission.get("studyTitle") or "").strip()
        or str(payload.get("studyTitle") or "").strip()
        or str(cause.get("studyTitle") or "").strip()
    )
    return {
        "dataset": dataset,
        "license": license_name,
        "studyTitle": study_title,
        "tier": tier,
    }


def enrich_payload(project: dict[str, Any], cause_id: str, payload: dict[str, Any] | None) -> dict[str, Any]:
    next_payload = dict(payload or {})
    labels = unit_labels(project, cause_id, next_payload)
    next_payload["dataset"] = labels["dataset"]
    next_payload["license"] = labels["license"]
    next_payload["studyTitle"] = labels["studyTitle"]
    if next_payload.get("tier") in (None, ""):
        next_payload["tier"] = labels["tier"]
    return next_payload


def enrich_lease(project: dict[str, Any], leased: dict[str, Any]) -> dict[str, Any]:
    next_lease = dict(leased)
    cause_id = str(next_lease.get("cause_id") or "")
    payload = next_lease.get("payload") if isinstance(next_lease.get("payload"), dict) else {}
    enriched = enrich_payload(project, cause_id, payload)
    next_lease["payload"] = enriched
    next_lease["dataset"] = enriched.get("dataset")
    next_lease["license"] = enriched.get("license")
    next_lease["studyTitle"] = enriched.get("studyTitle")
    return next_lease


def units_for_tier(
    project: dict[str, Any],
    cause_id: str,
    tier: int,
    slices: list[dict[str, Any]],
    prior_count: int,
    start_index: int = 0,
) -> list[dict]:
    seed_offset = cause_seed_offset(project, cause_id)
    units = []
    for offset, slice_obj in enumerate(slices):
        slice_index = start_index + offset
        unit_index = prior_count + slice_index + 1
        slice_id = str(slice_obj.get("id") or f"slice-{slice_index}")
        payload = enrich_payload(
            project,
            cause_id,
            {
                "cause_id": cause_id,
                "tier": tier,
                "slice_index": slice_index,
                "slice_id": slice_id,
                "seed": 1000 + unit_index * 17 + seed_offset,
                "slice": slice_obj,
            },
        )
        units.append(
            {
                "work_unit_id": f"{cause_id}-t{tier}-{slice_index:04d}",
                "cause_id": cause_id,
                "payload": payload,
            }
        )
    return units


def seed_units_from_project(
    project: dict[str, Any],
    offline: bool | None = None,
    expand_remote: bool = False,
    max_tier: int | None = 1,
) -> list[dict]:
    """Turn catalog slices into work units. By default only tier 1 is materialized."""
    if offline is None:
        offline = os.environ.get("PBD_OFFLINE") == "1"
    if expand_remote and not offline:
        from coordinator.catalog import expand_live_catalogs

        project = expand_live_catalogs(project)
        max_tier = None
    catalogs = project.get("catalogs") or {}
    causes = project.get("causes") or []
    units: list[dict] = []
    for cause in causes:
        cause_id = cause.get("id")
        if not cause_id:
            continue
        catalog = catalogs.get(cause_id) or {}
        last_tier = int(catalog.get("maxTier") or 1)
        if max_tier is not None:
            last_tier = min(last_tier, max_tier)
        prior = 0
        for tier in range(1, last_tier + 1):
            slices = tier_slices(project, cause_id, tier, offline)
            units.extend(units_for_tier(project, cause_id, tier, slices, prior))
            prior += len(slices)
    if not units:
        raise RuntimeError("packed catalogs produced no work units")
    present = [cause.get("id") for cause in causes if isinstance(cause, dict) and cause.get("id")]
    required = list(BASELINE_CAUSE_IDS) + [cause_id for cause_id in present if cause_id in CAUSE_IDS]
    missing = []
    for cause_id in required:
        if cause_id not in missing and not any(u["cause_id"] == cause_id for u in units):
            missing.append(cause_id)
    if missing:
        raise RuntimeError(f"packed catalogs missing work units for: {', '.join(missing)}")
    return units


def seed_units() -> list[dict]:
    """Compatibility helper used by tests that pack into a temp directory."""
    packed_dir = Path(os.environ.get("PBD_PACKED_DIR") or "")
    if packed_dir and (packed_dir / BUNDLE_NAME).is_file():
        project = read_project_from_zip(packed_dir / BUNDLE_NAME)
        return seed_units_from_project(project)
    raise RuntimeError("seed_units requires a packed Universal Loader bundle")


def manifest_dict(base_url: str, zip_sha256: str, packed_manifest: dict[str, Any] | None = None) -> dict:
    base = base_url.rstrip("/")
    packed = dict(packed_manifest or {})
    bundle_url = f"{base}/workloads/{BUNDLE_NAME}"
    packed.update(
        {
            "name": packed.get("name") or packed.get("project") or "pale-blue-dot",
            "project": packed.get("project") or "pale-blue-dot",
            "protocol": "pbd-boinc-coordinator/1",
            "bundle": BUNDLE_NAME,
            "sha256": zip_sha256,
            "url": bundle_url,
            "downloadPath": f"/workloads/{BUNDLE_NAME}",
            "workload_url": bundle_url,
            "workload_sha256": zip_sha256,
            "checksum_url": f"{base}/workloads/{BUNDLE_NAME}.sha256",
            "coordinatorUrl": base,
            "coordinator": {"url": base},
            "endpoints": {
                "health": f"{base}/health",
                "manifest": f"{base}/boinc-manifest.json",
                "register": f"{base}/api/boinc/register",
                "lease": f"{base}/api/boinc/lease",
                "renew": f"{base}/api/boinc/renew",
                "submit": f"{base}/api/boinc/submit",
                "stats": f"{base}/api/boinc/stats",
                "unit": f"{base}/api/boinc/unit",
            },
        }
    )
    return packed


def write_json(path: Path, payload: dict) -> None:
    path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
