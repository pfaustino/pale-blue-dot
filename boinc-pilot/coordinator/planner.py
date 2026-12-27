"""Materialize catalog tiers on demand and keep full-catalog stats."""

from __future__ import annotations

import json
import os
import threading
from pathlib import Path
from typing import Any

from coordinator.catalog import count_remote_catalog, load_remote_catalog
from coordinator.workloads import tier_slices, units_for_tier


class CatalogPlanner:
    def __init__(self, data_dir: Path, project: dict[str, Any], store: Any):
        self.data_dir = data_dir
        self.project = project
        self.store = store
        self.offline = os.environ.get("PBD_OFFLINE") == "1"
        self._lock = threading.Lock()
        self.tier_counts: dict[str, dict[int, int | None]] = {}
        self.materialized_tier: dict[str, int] = {}
        self.expanding = False
        self.ready = self.offline
        self.error: str | None = None
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        self._init_counts()

    def _cause_ids(self) -> list[str]:
        return [cause["id"] for cause in self.project.get("causes") or [] if cause.get("id")]

    def _max_tier(self, cause_id: str) -> int:
        catalog = (self.project.get("catalogs") or {}).get(cause_id) or {}
        return int(catalog.get("maxTier") or 1)

    def _tier_spec(self, cause_id: str, tier: int) -> dict[str, Any]:
        catalog = (self.project.get("catalogs") or {}).get(cause_id) or {}
        spec = (catalog.get("tiers") or {}).get(str(tier)) or {}
        return spec if isinstance(spec, dict) else {}

    def _tier_cache(self, cause_id: str, tier: int) -> Path:
        return self.data_dir / "catalog-tiers" / f"{cause_id}-t{tier}.json"

    def _init_counts(self) -> None:
        for cause_id in self._cause_ids():
            self.tier_counts[cause_id] = {}
            for tier in range(1, self._max_tier(cause_id) + 1):
                cached = self._read_cached_slices(cause_id, tier)
                if cached is not None:
                    self.tier_counts[cause_id][tier] = len(cached)
                    continue
                spec = self._tier_spec(cause_id, tier)
                if self.offline or not spec.get("records"):
                    self.tier_counts[cause_id][tier] = len(tier_slices(self.project, cause_id, tier, self.offline))
                else:
                    self.tier_counts[cause_id][tier] = None

    def _read_cached_slices(self, cause_id: str, tier: int) -> list[dict[str, Any]] | None:
        path = self._tier_cache(cause_id, tier)
        if not path.is_file():
            return None
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            return None
        if isinstance(payload, list):
            return [item for item in payload if isinstance(item, dict)]
        return None

    def _write_cached_slices(self, cause_id: str, tier: int, slices: list[dict[str, Any]]) -> None:
        path = self._tier_cache(cause_id, tier)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(slices) + "\n", encoding="utf-8")

    def _load_tier_slices(self, cause_id: str, tier: int) -> list[dict[str, Any]]:
        cached = self._read_cached_slices(cause_id, tier)
        if cached is not None:
            return cached
        spec = self._tier_spec(cause_id, tier)
        if self.offline or not spec.get("records"):
            slices = tier_slices(self.project, cause_id, tier, self.offline)
        else:
            slices = load_remote_catalog(spec.get("records"), tier)
            self._write_cached_slices(cause_id, tier, slices)
        self.tier_counts.setdefault(cause_id, {})[tier] = len(slices)
        return slices

    def _prior_count(self, cause_id: str, tier: int) -> int:
        total = 0
        for earlier in range(1, tier):
            count = self.tier_counts.get(cause_id, {}).get(earlier)
            if count is None:
                raise RuntimeError(f"catalog count missing for {cause_id} tier {earlier}")
            total += count
        return total

    def materialize_tier(self, cause_id: str, tier: int) -> int:
        slices = self._load_tier_slices(cause_id, tier)
        units = units_for_tier(self.project, cause_id, tier, slices, self._prior_count(cause_id, tier))
        added = self.store.add_units(units)
        self.materialized_tier[cause_id] = max(self.materialized_tier.get(cause_id, 0), tier)
        return added

    def seed_startup(self) -> None:
        last = None if self.offline else 1
        for cause_id in self._cause_ids():
            end = self._max_tier(cause_id) if last is None else last
            for tier in range(1, end + 1):
                self.materialize_tier(cause_id, tier)
        self._publish_flags()
        if not self.offline:
            self.expanding = True
            self.ready = False
            self._publish_flags()
            self._thread = threading.Thread(target=self._count_remaining_tiers, name="catalog-count", daemon=True)
            self._thread.start()

    def _count_remaining_tiers(self) -> None:
        errors: list[str] = []
        for cause_id in self._cause_ids():
            for tier in range(2, self._max_tier(cause_id) + 1):
                if self._stop.is_set():
                    return
                if self.tier_counts.get(cause_id, {}).get(tier) is not None:
                    continue
                try:
                    spec = self._tier_spec(cause_id, tier)
                    if spec.get("records"):
                        self.tier_counts[cause_id][tier] = count_remote_catalog(spec.get("records"), tier)
                    else:
                        self.tier_counts[cause_id][tier] = len(
                            tier_slices(self.project, cause_id, tier, self.offline)
                        )
                except Exception as exc:  # noqa: BLE001 - keep serving materialized units
                    errors.append(f"{cause_id} tier {tier}: {exc}")
        self.error = "; ".join(errors) if errors else None
        self.expanding = bool(errors)
        self.ready = not errors and self._counts_complete()
        self._publish_flags()
        if errors:
            self._stop.wait(15)
            if not self._stop.is_set():
                self._count_remaining_tiers()

    def _counts_complete(self) -> bool:
        for cause_id in self._cause_ids():
            for tier in range(1, self._max_tier(cause_id) + 1):
                if self.tier_counts.get(cause_id, {}).get(tier) is None:
                    return False
        return True

    def catalog_total(self, cause_id: str) -> int | None:
        counts = self.tier_counts.get(cause_id) or {}
        if any(counts.get(tier) is None for tier in range(1, self._max_tier(cause_id) + 1)):
            return None
        return sum(int(counts[tier] or 0) for tier in range(1, self._max_tier(cause_id) + 1))

    def ensure_cause_work(self, cause_id: str, device_id: str) -> None:
        if self.store.device_has_leasable_unit(cause_id, device_id):
            return
        current = self.materialized_tier.get(cause_id, 1)
        if current >= self._max_tier(cause_id):
            return
        next_tier = current + 1
        try:
            self.materialize_tier(cause_id, next_tier)
            self.error = None
        except Exception as exc:  # noqa: BLE001 - leave cause unexhausted
            self.error = str(exc)
            self.expanding = True
            self.ready = False
            self._publish_flags()

    def stats_overlay(self, causes: list[dict[str, Any]]) -> list[dict[str, Any]]:
        by_id = {row["cause_id"]: dict(row) for row in causes}
        out = []
        for cause_id in self._cause_ids():
            row = by_id.get(cause_id) or {"cause_id": cause_id, "total": 0, "verified": 0}
            catalog_total = self.catalog_total(cause_id)
            row["materialized"] = row.get("total") or 0
            row["total"] = catalog_total if catalog_total is not None else row["materialized"]
            row["catalog_complete"] = catalog_total is not None
            out.append(row)
        return out

    def _publish_flags(self) -> None:
        self.store.catalog_expanding = self.expanding or not self._counts_complete()
        self.store.catalog_ready = self.ready and self._counts_complete()
        self.store.catalog_error = self.error

    def wait_ready(self, timeout: float = 180) -> bool:
        import time

        deadline = time.time() + timeout
        while time.time() < deadline:
            if self.ready and self._counts_complete():
                return True
            time.sleep(0.2)
        return self.ready and self._counts_complete()

    def close(self) -> None:
        self._stop.set()
        if self._thread is not None:
            self._thread.join(timeout=2)
