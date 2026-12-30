"""Expand live catalog tiers the same way the runner does at runtime."""

from __future__ import annotations

import json
import re
import threading
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any
from urllib.parse import quote

SWEEP_WINDOWS = (2, 4, 8, 16)
SWEEP_STEP_RATIOS = (0.5, 1.0)
SWEEP_THRESHOLDS = (2.0, 2.5, 3.0, 3.5)
_FETCH_CACHE: dict[str, bytes] = {}
_CHEMBL_CACHE: dict[str, list[dict[str, Any]]] = {}
_CACHE_LOCK = threading.Lock()
_COUNT_WORKERS = 4


def clear_catalog_caches() -> None:
    with _CACHE_LOCK:
        _FETCH_CACHE.clear()
        _CHEMBL_CACHE.clear()


def fetch_bytes(
    url: str,
    timeout: int = 120,
    attempts: int = 5,
    budget_sec: float | None = 90,
) -> bytes:
    """Fetch a catalog URL without letting one hung upstream outlast catalog startup.

    A single URL used to retry for timeout * attempts, which can exceed the
    300 s live-catalog wait while catalog_error is still empty. Cap the whole
    call so counting can fail, record the error, and retry.
    """
    with _CACHE_LOCK:
        cached = _FETCH_CACHE.get(url)
    if cached is not None:
        return cached
    last_error: Exception | None = None
    deadline = None if budget_sec is None else time.time() + max(1.0, float(budget_sec))
    for attempt in range(attempts):
        if deadline is not None and time.time() >= deadline:
            break
        try:
            req_timeout = float(timeout)
            if deadline is not None:
                req_timeout = max(1.0, min(req_timeout, deadline - time.time()))
            req = urllib.request.Request(url, headers={"User-Agent": "PaleBlueDotCoordinator/1"})
            with urllib.request.urlopen(req, timeout=req_timeout) as resp:
                payload = resp.read()
                with _CACHE_LOCK:
                    _FETCH_CACHE[url] = payload
                return payload
        except Exception as exc:  # noqa: BLE001 - retry flaky catalog upstreams
            last_error = exc
            if attempt == attempts - 1:
                break
            delay = 1.5 * (2 ** attempt)
            if deadline is not None:
                delay = min(delay, max(0.0, deadline - time.time()))
            if delay > 0:
                time.sleep(delay)
    raise RuntimeError(f"failed to fetch catalog {url}: {last_error}")


def fetch_text(
    url: str,
    timeout: int = 60,
    attempts: int = 5,
    budget_sec: float | None = 90,
) -> str:
    return fetch_bytes(
        url, timeout=timeout, attempts=attempts, budget_sec=budget_sec
    ).decode("utf-8", errors="replace")


def _excluded(path: str, spec: dict[str, Any] | None = None) -> bool:
    spec = spec or {}
    if spec.get("derivativesOnly"):
        return (not re.search(r"(^|/)derivatives/", path, re.I)) or bool(re.search(r"(^|/)sourcedata/", path, re.I))
    if spec.get("allowDerivatives"):
        return bool(re.search(r"(^|/)sourcedata/", path, re.I))
    return bool(re.search(r"(^|/)derivatives/", path, re.I) or re.search(r"(^|/)sourcedata/", path, re.I))


def _matches(path: str, spec: dict[str, Any]) -> bool:
    if _excluded(path, spec):
        return False
    suffix = spec.get("filterSuffix")
    if suffix and not path.lower().endswith(str(suffix).lower()):
        return False
    pattern = spec.get("filterRegex")
    if pattern and not re.search(str(pattern), path, re.I):
        return False
    return True


def _slice_record(index: int, spec: dict[str, Any], file: str, url: str) -> dict[str, Any]:
    label = str(file).split("/")[-1]
    dataset_id = spec.get("datasetId") or "dataset"
    prefix = dataset_id + "/"
    ident = file if spec.get("idPrefix") is False else dataset_id + "/" + re.sub("^" + re.escape(prefix), "", file)
    return {
        "index": index,
        "id": ident,
        "label": label,
        "file": file,
        "caseId": str(file).split("/")[0],
        "tier": spec.get("tier"),
        "url": url,
        "datasetId": dataset_id,
        "license": spec.get("license"),
        "source": spec.get("source"),
    }


def _list_records(records: Any) -> list[dict[str, Any]]:
    if not records:
        return []
    if isinstance(records, list):
        return [item for item in records if isinstance(item, dict)]
    if isinstance(records, dict):
        return [records]
    return []


def _physionet_file(line: str, spec: dict[str, Any]) -> str:
    file = str(line or "").strip()
    suffix = spec.get("recordSuffix")
    if suffix and file and not file.lower().endswith(str(suffix).lower()):
        file += str(suffix)
    return file


def _parse_physionet(text: str, spec: dict[str, Any]) -> list[dict[str, Any]]:
    files = []
    for line in str(text or "").splitlines():
        file = _physionet_file(line, spec)
        if file and _matches(file, {"filterSuffix": spec.get("filterSuffix") or spec.get("recordSuffix") or ".edf", "filterRegex": spec.get("filterRegex")}):
            files.append(file)
    base = str(spec.get("baseUrl") or "").rstrip("/")
    return [
        _slice_record(index, spec, file, f"{base}/{file.lstrip('/')}" if base else file)
        for index, file in enumerate(files)
    ]


def _openneuro_keys(spec: dict[str, Any]) -> list[str]:
    keys: list[str] = []
    token = None
    pages = 0
    max_pages = int(spec.get("maxPages") or 10000)
    while pages < max_pages:
        url = str(
            spec.get("url")
            or "https://s3.amazonaws.com/openneuro.org/?list-type=2&prefix="
            + quote(str(spec.get("prefix") or (spec.get("datasetId") or "") + "/"))
        )
        if token:
            url += ("&" if "?" in url else "?") + "continuation-token=" + quote(token)
        xml = fetch_text(url)
        keys.extend(re.findall(r"<Key>([^<]+)</Key>", xml))
        truncated = bool(re.search(r"<IsTruncated>true</IsTruncated>", xml))
        token_match = re.search(r"<NextContinuationToken>([^<]+)</NextContinuationToken>", xml)
        token = token_match.group(1) if truncated and token_match else None
        pages += 1
        if not token:
            break
    return keys


def _expand_windows(slices: list[dict[str, Any]], spec: dict[str, Any]) -> list[dict[str, Any]]:
    starts = spec.get("windowStarts")
    if not isinstance(starts, list) or not starts:
        return slices
    window_sec = int(spec.get("windowSec") or 60)
    out: list[dict[str, Any]] = []
    for slice_obj in slices:
        for window_start in starts:
            item = dict(slice_obj)
            item["id"] = f"{slice_obj.get('id')}:w{window_start}"
            item["label"] = f"{slice_obj.get('label')} · {window_start}s"
            item["windowStart"] = int(window_start)
            item["windowSec"] = window_sec
            out.append(item)
    return out


def _parse_openneuro(keys: list[str], spec: dict[str, Any]) -> list[dict[str, Any]]:
    prefix = spec.get("prefix") or ((spec.get("datasetId") or "") + "/")
    files = [key for key in keys if key.startswith(prefix) and _matches(key, spec)]
    base = str(spec.get("baseUrl") or "https://s3.amazonaws.com/openneuro.org").rstrip("/")
    slices = [_slice_record(index, spec, file, f"{base}/{file}") for index, file in enumerate(files)]
    return _expand_windows(slices, spec)


def _parse_nemar(payload: Any, spec: dict[str, Any]) -> list[dict[str, Any]]:
    rows = payload if isinstance(payload, list) else []
    files = [row for row in rows if isinstance(row, dict) and _matches(str(row.get("path") or ""), spec)]
    out = []
    for index, row in enumerate(files):
        path = str(row.get("path") or "")
        url = str(row.get("url") or row.get("bytes_url") or "")
        out.append(_slice_record(index, spec, path, url))
    return out


def _sweep_configs(spec: dict[str, Any]) -> list[dict[str, Any]]:
    windows = spec.get("windows") or SWEEP_WINDOWS
    ratios = spec.get("stepRatios") or SWEEP_STEP_RATIOS
    thresholds = spec.get("thresholds") or SWEEP_THRESHOLDS
    configs = []
    for window in windows:
        for ratio in ratios:
            for threshold in thresholds:
                configs.append(
                    {
                        "windowSec": window,
                        "stepRatio": ratio,
                        "stepSec": window * ratio,
                        "thresholdMultiplier": threshold,
                    }
                )
    return configs


def _build_sweep(base_slices: list[dict[str, Any]], spec: dict[str, Any]) -> list[dict[str, Any]]:
    slices = []
    for base in base_slices:
        for sweep in _sweep_configs(spec):
            ident = (
                f"sweep:{base.get('id')}:w{sweep['windowSec']}:s{sweep['stepSec']}:t{sweep['thresholdMultiplier']}"
            )
            item = dict(base)
            item.update(
                {
                    "index": len(slices),
                    "id": ident,
                    "label": f"{base.get('label')} · {sweep['windowSec']}s/{sweep['stepSec']}s/×{sweep['thresholdMultiplier']}",
                    "sweepConfig": sweep,
                    "tier": spec.get("tier") or 8,
                }
            )
            slices.append(item)
    return slices


def _ligand_passes(row: dict[str, Any]) -> bool:
    if row.get("standard_relation") and row.get("standard_relation") != "=":
        return False
    if row.get("pchembl_value") is None or row.get("data_validity_comment"):
        return False
    smiles = str(row.get("canonical_smiles") or "")
    return bool(row.get("molecule_chembl_id") and smiles and "." not in smiles)


def _chembl_url(spec: dict[str, Any], offset: int, limit: int) -> str:
    params = []
    if spec.get("targetChemblId"):
        params.append("target_chembl_id=" + quote(str(spec["targetChemblId"])))
    if spec.get("assayChemblId"):
        params.append("assay_chembl_id=" + quote(str(spec["assayChemblId"])))
    if spec.get("standardType"):
        params.append("standard_type=" + quote(str(spec["standardType"])))
    params.append(f"limit={limit}")
    params.append(f"offset={offset}")
    return "https://www.ebi.ac.uk/chembl/api/data/activity.json?" + "&".join(params)


def _collect_chembl(spec: dict[str, Any]) -> list[dict[str, Any]]:
    cache_key = "|".join(
        [
            str(spec.get("targetChemblId") or ""),
            str(spec.get("assayChemblId") or ""),
            str(spec.get("standardType") or ""),
        ]
    )
    with _CACHE_LOCK:
        cached_activities = _CHEMBL_CACHE.get(cache_key)
    if cached_activities is not None:
        return cached_activities
    limit = int(spec.get("pageSize") or 1000)
    activities: list[dict[str, Any]] = []
    offset = 0
    total = None
    while total is None or offset < total:
        payload = json.loads(fetch_text(_chembl_url(spec, offset, limit)))
        page = payload.get("activities") or []
        total = int((payload.get("page_meta") or {}).get("total_count") or len(page))
        activities.extend(item for item in page if isinstance(item, dict))
        if not page:
            break
        offset += limit
    with _CACHE_LOCK:
        _CHEMBL_CACHE[cache_key] = activities
    return activities


def _unique_ligands(activities: list[dict[str, Any]]) -> list[dict[str, Any]]:
    seen: set[str] = set()
    ligands = []
    for row in activities:
        mol = str(row.get("molecule_chembl_id") or "")
        if not _ligand_passes(row) or mol in seen:
            continue
        seen.add(mol)
        ligands.append(row)
    ligands.sort(key=lambda row: str(row.get("molecule_chembl_id") or ""))
    return ligands


def _activity_score(row: dict[str, Any]) -> float | None:
    try:
        value = float(row.get("standard_value"))
    except (TypeError, ValueError):
        return None
    kind = str(row.get("standard_type") or "")
    units = str(row.get("standard_units") or "")
    if re.search(r"inhibition", kind, re.I):
        return value
    if re.search(r"^mic$", kind, re.I):
        ug = value / 1000.0 if re.search(r"nm", units, re.I) else value
        return 100.0 if ug <= 32 else 0.0
    return value


def _unique_assay_molecules(activities: list[dict[str, Any]]) -> list[dict[str, Any]]:
    by_mol: dict[str, dict[str, Any]] = {}
    for row in activities:
        score = _activity_score(row)
        mol = str(row.get("molecule_chembl_id") or "")
        smiles = str(row.get("canonical_smiles") or "")
        if not mol or not smiles or score is None:
            continue
        by_mol.setdefault(mol, {"id": mol, "smiles": smiles, "vals": []})
        by_mol[mol]["vals"].append(score)
    return [by_mol[key] for key in sorted(by_mol)]


def _batch_slices(count_items: int, spec: dict[str, Any], extra_for) -> list[dict[str, Any]]:
    size = int(spec.get("batchSize") or 32)
    total = (count_items + size - 1) // size if count_items else 0
    slices = []
    for index in range(total):
        start = index * size
        n = min(size, count_items - start)
        extra = extra_for(start, n)
        item = {
            "index": index,
            "id": extra.get("id"),
            "label": extra.get("label"),
            "tier": spec.get("tier"),
            "datasetId": spec.get("datasetId"),
            "license": spec.get("license"),
            "source": spec.get("source"),
        }
        item.update(extra)
        slices.append(item)
    return slices


def _chembl_total(spec: dict[str, Any]) -> int:
    payload = json.loads(fetch_text(_chembl_url(spec, 0, 1)))
    return int((payload.get("page_meta") or {}).get("total_count") or len(payload.get("activities") or []))


def _load_chembl_ligand_batches(spec: dict[str, Any]) -> list[dict[str, Any]]:
    total = _chembl_total(spec)
    pdb_id = spec.get("pdbId") or "1M17"
    target = spec.get("targetChemblId") or "CHEMBL203"
    return _batch_slices(
        total,
        spec,
        lambda start, count: {
            "id": f"{pdb_id}-acts-{start}",
            "label": f"{target} activities {start + 1}–{start + count}",
            "ligandIndex": start,
            "ligandStart": start,
            "ligandCount": count,
            "activityStart": start,
            "activityCount": count,
            "pdbId": pdb_id,
            "ligandResidue": spec.get("ligandResidue"),
            "targetChemblId": target,
            "url": spec.get("pdbUrl") or f"https://files.rcsb.org/download/{pdb_id}.pdb",
        },
    )


def _load_chembl_assay_batches(spec: dict[str, Any]) -> list[dict[str, Any]]:
    total = _chembl_total(spec)
    assay = spec.get("assayChemblId") or "assay"
    return _batch_slices(
        total,
        spec,
        lambda start, count: {
            "id": f"{assay}-acts-{start}-{start + count}",
            "label": f"{assay} activities {start}–{start + count}",
            "start": start,
            "end": start + count,
            "size": count,
            "activityStart": start,
            "activityCount": count,
            "assayChemblId": assay,
            "radius": spec.get("radius") or 2,
        },
    )


def _parse_ndbc_index(html: str, spec: dict[str, Any]) -> list[dict[str, Any]]:
    year = str(spec.get("year") or "2023")
    names = re.findall(r'href="([^"]+)"', html or "", flags=re.I)
    files = []
    for name in names:
        file = name.split("/")[-1]
        if re.fullmatch(rf"[0-9A-Za-z]+h{year}\.txt\.gz", file, flags=re.I):
            files.append(file)
    unique = sorted(set(files))
    base = str(spec.get("baseUrl") or "https://www.ndbc.noaa.gov/data/historical/stdmet").rstrip("/")
    out = []
    for index, file in enumerate(unique):
        station = re.sub(rf"h{year}\.txt\.gz$", "", file, flags=re.I)
        out.append(
            {
                "index": index,
                "id": station,
                "label": f"NOAA buoy {station}",
                "station": station,
                "year": int(year),
                "file": file,
                "url": f"{base}/{file}",
                "tier": spec.get("tier"),
                "datasetId": spec.get("datasetId") or "ndbc",
                "license": spec.get("license") or "US Government work, public domain",
                "source": spec.get("source") or "NOAA NDBC",
            }
        )
    return out


def _parse_static_slices(spec: dict[str, Any]) -> list[dict[str, Any]]:
    rows = spec.get("slices") if isinstance(spec.get("slices"), list) else []
    out = []
    for index, row in enumerate(rows):
        if not isinstance(row, dict):
            continue
        item = {
            "index": index,
            "tier": spec.get("tier") or row.get("tier"),
            "datasetId": spec.get("datasetId") or row.get("datasetId"),
            "license": spec.get("license") or row.get("license"),
            "source": spec.get("source") or row.get("source"),
        }
        item.update(row)
        out.append(item)
    return out


def _json_array_count(spec: dict[str, Any]) -> int | None:
    expected = spec.get("expectedCount")
    return int(expected) if expected else None


def _load_json_array_batches(spec: dict[str, Any]) -> list[dict[str, Any]]:
    raw = fetch_bytes(str(spec.get("url")))
    if spec.get("zipEntry"):
        import io
        import zipfile

        with zipfile.ZipFile(io.BytesIO(raw)) as archive:
            names = [name for name in archive.namelist() if name.endswith(str(spec["zipEntry"])) or name == spec["zipEntry"]]
            if not names:
                raise RuntimeError("JARVIS zip is missing " + str(spec["zipEntry"]))
            text = archive.read(names[0]).decode("utf-8", errors="replace")
    else:
        text = raw.decode("utf-8", errors="replace")
    payload = json.loads(text.replace("NaN", "null"))
    rows = payload if isinstance(payload, list) else []
    prefix = spec.get("idPrefix") or "batch"
    label_prefix = spec.get("labelPrefix") or "batch"
    size = int(spec.get("batchSize") or 2000)
    return _batch_slices(
        len(rows),
        spec,
        lambda start, count: {
            "id": f"{prefix}-{start}-{start + count}",
            "label": f"{label_prefix} #{(start // size) + 1}",
            "start": start,
            "end": start + count,
            "size": count,
            "pass": spec.get("pass") or "screen",
            "snapshot": spec.get("snapshot"),
            "url": spec.get("url"),
            "zipEntry": spec.get("zipEntry"),
        },
    )


def records_are_sweep(records: Any) -> bool:
    specs = _list_records(records)
    return len(specs) == 1 and specs[0].get("kind") == "parameter-sweep"


def load_sweep_base(records: Any, tier: int) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    specs = _list_records(records)
    if len(specs) != 1 or specs[0].get("kind") != "parameter-sweep":
        raise RuntimeError("catalog records are not a parameter sweep")
    spec = dict(specs[0])
    spec["tier"] = tier
    base: list[dict[str, Any]] = []
    for source in spec.get("sources") or []:
        base.extend(load_remote_catalog(source, tier))
    return spec, base


def sweep_slice_at(
    base_slices: list[dict[str, Any]],
    spec: dict[str, Any],
    index: int,
    total: int,
) -> dict[str, Any]:
    configs = _sweep_configs(spec)
    if not configs or not base_slices:
        raise RuntimeError("parameter sweep has no base slices or configs")
    base = base_slices[index // len(configs)]
    sweep = configs[index % len(configs)]
    ident = (
        f"sweep:{base.get('id')}:w{sweep['windowSec']}:s{sweep['stepSec']}:t{sweep['thresholdMultiplier']}"
    )
    item = dict(base)
    item.update(
        {
            "index": index,
            "id": ident,
            "label": f"{base.get('label')} · {sweep['windowSec']}s/{sweep['stepSec']}s/×{sweep['thresholdMultiplier']}",
            "sweepConfig": sweep,
            "tier": spec.get("tier") or 8,
        }
    )
    item["total"] = total
    item["progress"] = f"Slice {index + 1} of {total} · {item.get('label')}"
    return item


def sweep_chunk(
    base_slices: list[dict[str, Any]],
    spec: dict[str, Any],
    start: int,
    count: int,
) -> list[dict[str, Any]]:
    total = len(base_slices) * len(_sweep_configs(spec))
    end = min(total, start + count)
    return [sweep_slice_at(base_slices, spec, index, total) for index in range(start, end)]


def _count_record_spec(spec: dict[str, Any], tier: int) -> int:
    kind = spec.get("kind")
    if kind == "parameter-sweep":
        base = 0
        for source in spec.get("sources") or []:
            base += count_remote_catalog(source, tier)
        return base * len(_sweep_configs(spec))
    if kind == "json-array-batches" and spec.get("expectedCount"):
        size = int(spec.get("batchSize") or 2000)
        return (int(spec["expectedCount"]) + size - 1) // size
    if kind == "chembl-ligand-batches" or kind == "chembl-assay-batches":
        size = int(spec.get("batchSize") or 32)
        count = _chembl_total(spec)
        return (count + size - 1) // size if count else 0
    return len(load_remote_catalog(spec, tier))


def count_remote_catalog(records: Any, tier: int) -> int:
    specs = _list_records(records)
    if len(specs) <= 1:
        return sum(_count_record_spec(spec, tier) for spec in specs)
    workers = min(_COUNT_WORKERS, len(specs))
    with ThreadPoolExecutor(max_workers=workers) as pool:
        return sum(pool.map(lambda spec: _count_record_spec(spec, tier), specs))


def load_remote_catalog(records: Any, tier: int) -> list[dict[str, Any]]:
    slices: list[dict[str, Any]] = []
    for spec in _list_records(records):
        tier_spec = dict(spec)
        tier_spec["tier"] = tier
        kind = spec.get("kind")
        if kind == "physionet-records":
            slices.extend(_parse_physionet(fetch_text(str(spec.get("url"))), tier_spec))
        elif kind == "openneuro-s3":
            slices.extend(_parse_openneuro(_openneuro_keys(spec), tier_spec))
        elif kind == "nemar-manifest":
            slices.extend(_parse_nemar(json.loads(fetch_text(str(spec.get("url")))), tier_spec))
        elif kind == "chembl-ligand-batches":
            slices.extend(_load_chembl_ligand_batches(tier_spec))
        elif kind == "chembl-assay-batches":
            slices.extend(_load_chembl_assay_batches(tier_spec))
        elif kind == "ndbc-stdmet-index":
            slices.extend(_parse_ndbc_index(fetch_text(str(spec.get("url"))), tier_spec))
        elif kind == "json-array-batches":
            slices.extend(_load_json_array_batches(tier_spec))
        elif kind == "static-slices":
            slices.extend(_parse_static_slices(tier_spec))
        elif kind == "parameter-sweep":
            base: list[dict[str, Any]] = []
            for source in spec.get("sources") or []:
                base.extend(load_remote_catalog(source, tier))
            slices.extend(_build_sweep(base, tier_spec))
        else:
            raise RuntimeError(f"unknown catalog kind {kind}")
    total = len(slices)
    out = []
    for index, slice_obj in enumerate(slices):
        item = dict(slice_obj)
        item["index"] = index
        item["total"] = total
        item["progress"] = f"Slice {index + 1} of {total} · {item.get('label')}"
        out.append(item)
    return out


def cache_path(data_dir: Path) -> Path:
    return data_dir / "expanded-catalog.json"


def load_cached_catalogs(data_dir: Path) -> dict[str, Any] | None:
    path = cache_path(data_dir)
    if not path.is_file():
        return None
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None
    return payload if isinstance(payload, dict) else None


def save_cached_catalogs(data_dir: Path, catalogs: dict[str, Any]) -> None:
    cache_path(data_dir).write_text(json.dumps(catalogs) + "\n", encoding="utf-8")


def apply_cached_catalogs(project: dict[str, Any], cached: dict[str, Any]) -> dict[str, Any]:
    catalogs = project.get("catalogs") or {}
    for cause_id, cached_catalog in cached.items():
        if cause_id not in catalogs or not isinstance(cached_catalog, dict):
            continue
        live_catalog = catalogs[cause_id]
        live_tiers = live_catalog.get("tiers") or {}
        for tier, spec in (cached_catalog.get("tiers") or {}).items():
            if not isinstance(spec, dict):
                continue
            current = live_tiers.get(str(tier)) or live_tiers.get(tier) or {}
            if not isinstance(current, dict):
                current = {}
            slices = [item for item in (spec.get("slices") or []) if isinstance(item, dict)]
            if slices:
                current["slices"] = slices
            live_tiers[str(tier)] = current
        live_catalog["tiers"] = live_tiers
        catalogs[cause_id] = live_catalog
    project["catalogs"] = catalogs
    return project


def expand_live_catalogs(project: dict[str, Any]) -> dict[str, Any]:
    """Fill record-backed live tiers. A failed tier keeps any previously cached slices."""
    catalogs = project.get("catalogs") or {}
    errors: list[str] = []
    for cause_id, catalog in catalogs.items():
        if not isinstance(catalog, dict):
            continue
        max_tier = int(catalog.get("maxTier") or 1)
        tiers = catalog.get("tiers") or {}
        for tier in range(1, max_tier + 1):
            spec = tiers.get(str(tier)) or tiers.get(tier)
            if not isinstance(spec, dict):
                continue
            records = spec.get("records")
            if not records:
                tiers[str(tier)] = spec
                continue
            previous = [item for item in (spec.get("slices") or []) if isinstance(item, dict)]
            try:
                spec["slices"] = load_remote_catalog(records, tier)
            except Exception as exc:  # noqa: BLE001 - keep prior units if an upstream is down
                errors.append(f"{cause_id} tier {tier}: {exc}")
                spec["slices"] = previous
            tiers[str(tier)] = spec
        catalog["tiers"] = tiers
        catalogs[cause_id] = catalog
    project["catalogs"] = catalogs
    if errors:
        project["catalog_expand_errors"] = errors
    else:
        project.pop("catalog_expand_errors", None)
    return project
