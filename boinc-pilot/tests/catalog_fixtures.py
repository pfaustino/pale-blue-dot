"""Recorded catalog HTTP responses for deterministic coordinator tests."""

from __future__ import annotations

import json
from contextlib import contextmanager
from pathlib import Path
from typing import Any, Iterator
from urllib.parse import parse_qs, urlparse

import coordinator.catalog as catalog

FIXTURE_ROOT = Path(__file__).resolve().parent / "fixtures" / "catalog"
_INDEX = json.loads((FIXTURE_ROOT / "index.json").read_text(encoding="utf-8"))


def _read_fixture(relative: str) -> bytes:
    path = FIXTURE_ROOT / relative
    if not path.is_file():
        raise RuntimeError(f"catalog fixture missing: {relative}")
    return path.read_bytes()


def lookup_catalog_fixture(url: str) -> bytes:
    parsed = urlparse(url)
    query = parse_qs(parsed.query)
    exact = (
        _INDEX.get("physionet", {}).get(url)
        or _INDEX.get("ndbc", {}).get(url)
        or _INDEX.get("nemar", {}).get(url)
    )
    if exact:
        return _read_fixture(exact)

    if parsed.netloc == "www.ebi.ac.uk" and parsed.path.endswith("/activity.json"):
        target = (query.get("target_chembl_id") or [None])[0]
        assay = (query.get("assay_chembl_id") or [None])[0]
        standard = (query.get("standard_type") or [None])[0]
        if target and standard == "IC50":
            relative = _INDEX.get("chembl_target_ic50", {}).get(target)
            if relative:
                return _read_fixture(relative)
        if assay:
            relative = _INDEX.get("chembl_assay", {}).get(assay)
            if relative:
                return _read_fixture(relative)

    if parsed.netloc == "s3.amazonaws.com" and parsed.path.rstrip("/") == "/openneuro.org":
        prefix = (query.get("prefix") or [None])[0]
        relative = _INDEX.get("openneuro_prefix", {}).get(prefix or "")
        if relative:
            return _read_fixture(relative)

    raise RuntimeError(f"no catalog fixture for {url}")


def fixture_fetch_bytes(
    url: str,
    timeout: int = 120,
    attempts: int = 5,
    budget_sec: float | None = 90,
) -> bytes:
    del timeout, attempts, budget_sec
    return lookup_catalog_fixture(url)


@contextmanager
def catalog_fixture_http() -> Iterator[None]:
    original = catalog.fetch_bytes
    catalog.clear_catalog_caches()
    catalog.fetch_bytes = fixture_fetch_bytes  # type: ignore[assignment]
    try:
        yield
    finally:
        catalog.fetch_bytes = original
        catalog.clear_catalog_caches()


def fixture_index() -> dict[str, Any]:
    return dict(_INDEX)
