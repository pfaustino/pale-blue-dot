"""Expand live catalog tiers the same way the runner does at runtime."""

from __future__ import annotations

import json
import re
import time
import urllib.request
from pathlib import Path
from typing import Any
from urllib.parse import quote

SWEEP_WINDOWS = (2, 4, 8, 16)
SWEEP_STEP_RATIOS = (0.5, 1.0)
SWEEP_THRESHOLDS = (2.0, 2.5, 3.0, 3.5)


def fetch_text(url: str, timeout: int = 60, attempts: int = 5) -> str:
    last_error: Exception | None = None
    for attempt in range(attempts):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "PaleBlueDotCoordinator/1"})
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                return resp.read().decode("utf-8", errors="replace")
        except Exception as exc:  # noqa: BLE001 - retry flaky catalog upstreams
            last_error = exc
            if attempt == attempts - 1:
                break
            time.sleep(1.5 * (2 ** attempt))
    raise RuntimeError(f"failed to fetch catalog {url}: {last_error}")


def _excluded(path: str) -> bool:
    return bool(re.search(r"(^|/)derivatives/", path, re.I) or re.search(r"(^|/)sourcedata/", path, re.I))


def _matches(path: str, spec: dict[str, Any]) -> bool:
    if _excluded(path):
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


def _parse_physionet(text: str, spec: dict[str, Any]) -> list[dict[str, Any]]:
    files = [
        line.strip()
        for line in str(text or "").splitlines()
        if line.strip() and _matches(line.strip(), {"filterSuffix": spec.get("filterSuffix") or ".edf"})
    ]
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


def _parse_openneuro(keys: list[str], spec: dict[str, Any]) -> list[dict[str, Any]]:
    prefix = spec.get("prefix") or ((spec.get("datasetId") or "") + "/")
    files = [key for key in keys if key.startswith(prefix) and _matches(key, spec)]
    base = str(spec.get("baseUrl") or "https://s3.amazonaws.com/openneuro.org").rstrip("/")
    return [_slice_record(index, spec, file, f"{base}/{file}") for index, file in enumerate(files)]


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


def count_remote_catalog(records: Any, tier: int) -> int:
    total = 0
    for spec in _list_records(records):
        kind = spec.get("kind")
        if kind == "parameter-sweep":
            base = 0
            for source in spec.get("sources") or []:
                base += count_remote_catalog(source, tier)
            total += base * len(_sweep_configs(spec))
        else:
            total += len(load_remote_catalog(spec, tier))
    return total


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
