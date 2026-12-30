"""Materialize catalog tiers on demand and keep full-catalog stats."""

from __future__ import annotations

import json
import os
import threading
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path
from typing import Any

from coordinator.catalog import (
    _sweep_configs,
    count_remote_catalog,
    load_remote_catalog,
    load_sweep_base,
    records_are_sweep,
    sweep_chunk,
)
from coordinator.workloads import tier_slices, units_for_tier

DEFAULT_CHUNK_SIZE = 256
DEFAULT_COUNT_WORKERS = 6


class CatalogPlanner:
    def __init__(
        self,
        data_dir: Path,
        project: dict[str, Any],
        store: Any,
        bundle_sha256: str = "",
    ):
        self.data_dir = data_dir
        self.project = project
        self.store = store
        self.bundle_sha256 = bundle_sha256
        self.offline = os.environ.get("PBD_OFFLINE") == "1"
        self.chunk_size = max(1, int(os.environ.get("PBD_MATERIALIZE_CHUNK") or DEFAULT_CHUNK_SIZE))
        self._lock = threading.RLock()
        self.tier_counts: dict[str, dict[int, int | None]] = {}
        self.materialized_count: dict[str, dict[int, int]] = {}
        self.expanding = False
        self.ready = self.offline
        self.error: str | None = None
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        self._generation = 0
        self._init_counts()
        self._recover_progress()

    def _cause_ids(self) -> list[str]:
        return [cause["id"] for cause in self.project.get("causes") or [] if cause.get("id")]

    def _max_tier(self, cause_id: str) -> int:
        catalog = (self.project.get("catalogs") or {}).get(cause_id) or {}
        return int(catalog.get("maxTier") or 1)

    def _tier_spec(self, cause_id: str, tier: int) -> dict[str, Any]:
        catalog = (self.project.get("catalogs") or {}).get(cause_id) or {}
        spec = (catalog.get("tiers") or {}).get(str(tier)) or {}
        return spec if isinstance(spec, dict) else {}

    def _cache_root(self) -> Path:
        if self.bundle_sha256:
            return self.data_dir / "catalog-tiers" / self.bundle_sha256
        return self.data_dir / "catalog-tiers"

    def _tier_cache(self, cause_id: str, tier: int) -> Path:
        return self._cache_root() / f"{cause_id}-t{tier}.json"

    def _base_cache(self, cause_id: str, tier: int) -> Path:
        return self._cache_root() / f"{cause_id}-t{tier}-base.json"

    def _init_counts(self) -> None:
        for cause_id in self._cause_ids():
            self.tier_counts[cause_id] = {}
            for tier in range(1, self._max_tier(cause_id) + 1):
                spec = self._tier_spec(cause_id, tier)
                if not self.offline and records_are_sweep(spec.get("records")):
                    cached_base = self._read_json_list(self._base_cache(cause_id, tier))
                    if cached_base is not None:
                        self.tier_counts[cause_id][tier] = len(cached_base) * len(
                            _sweep_configs(spec.get("records") or {})
                        )
                        continue
                    self.tier_counts[cause_id][tier] = None
                    continue
                cached = self._read_json_list(self._tier_cache(cause_id, tier))
                if cached is not None:
                    self.tier_counts[cause_id][tier] = len(cached)
                    continue
                if self.offline or not spec.get("records"):
                    self.tier_counts[cause_id][tier] = len(tier_slices(self.project, cause_id, tier, self.offline))
                else:
                    self.tier_counts[cause_id][tier] = None

    def _recover_progress(self) -> None:
        stored = self.store.materialized_counts()
        for cause_id in self._cause_ids():
            self.materialized_count[cause_id] = {}
            for tier, count in (stored.get(cause_id) or {}).items():
                self.materialized_count[cause_id][int(tier)] = int(count)

    def _read_json_list(self, path: Path) -> list[dict[str, Any]] | None:
        if not path.is_file():
            return None
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            return None
        if isinstance(payload, list):
            return [item for item in payload if isinstance(item, dict)]
        return None

    def _write_json_list(self, path: Path, rows: list[dict[str, Any]]) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(rows) + "\n", encoding="utf-8")

    def _load_plain_slices(self, cause_id: str, tier: int) -> list[dict[str, Any]]:
        cached = self._read_json_list(self._tier_cache(cause_id, tier))
        if cached is not None:
            return cached
        spec = self._tier_spec(cause_id, tier)
        if self.offline or not spec.get("records"):
            slices = tier_slices(self.project, cause_id, tier, self.offline)
        else:
            slices = load_remote_catalog(spec.get("records"), tier)
            self._write_json_list(self._tier_cache(cause_id, tier), slices)
        self.tier_counts.setdefault(cause_id, {})[tier] = len(slices)
        return slices

    def _load_sweep_base(self, cause_id: str, tier: int) -> tuple[dict[str, Any], list[dict[str, Any]]]:
        spec = self._tier_spec(cause_id, tier)
        cached = self._read_json_list(self._base_cache(cause_id, tier))
        if cached is not None:
            sweep_spec = dict(spec.get("records") or {})
            sweep_spec["tier"] = tier
            return sweep_spec, cached
        sweep_spec, base = load_sweep_base(spec.get("records"), tier)
        self._write_json_list(self._base_cache(cause_id, tier), base)
        self.tier_counts.setdefault(cause_id, {})[tier] = len(base) * len(_sweep_configs(sweep_spec))
        return sweep_spec, base

    def _tier_size(self, cause_id: str, tier: int) -> int:
        count = self.tier_counts.get(cause_id, {}).get(tier)
        if count is not None:
            return int(count)
        spec = self._tier_spec(cause_id, tier)
        if not self.offline and records_are_sweep(spec.get("records")):
            sweep_spec, base = self._load_sweep_base(cause_id, tier)
            size = len(base) * len(_sweep_configs(sweep_spec))
        else:
            size = len(self._load_plain_slices(cause_id, tier))
        self.tier_counts.setdefault(cause_id, {})[tier] = size
        return size

    def _prior_count(self, cause_id: str, tier: int) -> int:
        total = 0
        for earlier in range(1, tier):
            total += self._tier_size(cause_id, earlier)
        return total

    def _materialized(self, cause_id: str, tier: int) -> int:
        return int(self.materialized_count.get(cause_id, {}).get(tier, 0))

    def _tier_complete(self, cause_id: str, tier: int) -> bool:
        size = self.tier_counts.get(cause_id, {}).get(tier)
        if size is None:
            return False
        return self._materialized(cause_id, tier) >= int(size)

    def _assert_store_bundle(self) -> None:
        store_sha = getattr(self.store, "bundle_sha256", "") or ""
        if self.bundle_sha256 and store_sha and store_sha != self.bundle_sha256:
            raise RuntimeError(
                f"planner bundle {self.bundle_sha256} does not match store bundle {store_sha}"
            )

    def materialize_chunk(self, cause_id: str, tier: int) -> int:
        self._assert_store_bundle()
        start = self._materialized(cause_id, tier)
        size = self._tier_size(cause_id, tier)
        if start >= size:
            return 0
        spec = self._tier_spec(cause_id, tier)
        if not self.offline and records_are_sweep(spec.get("records")):
            sweep_spec, base = self._load_sweep_base(cause_id, tier)
            slices = sweep_chunk(base, sweep_spec, start, self.chunk_size)
        else:
            slices = self._load_plain_slices(cause_id, tier)[start : start + self.chunk_size]
        units = units_for_tier(
            self.project,
            cause_id,
            tier,
            slices,
            self._prior_count(cause_id, tier),
            start_index=start,
        )
        added = self.store.add_units(units)
        self.materialized_count.setdefault(cause_id, {})[tier] = start + len(slices)
        return added

    def materialize_tier(self, cause_id: str, tier: int) -> int:
        added = 0
        while not self._tier_complete(cause_id, tier):
            added += self.materialize_chunk(cause_id, tier)
        return added

    def seed_startup(self) -> None:
        with self._lock:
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
            generation = self._generation
            stop = self._stop
            self._thread = threading.Thread(
                target=self._count_remaining_tiers,
                args=(generation, stop),
                name="catalog-count",
                daemon=True,
            )
            self._thread.start()

    def _generation_active(self, generation: int, stop: threading.Event) -> bool:
        with self._lock:
            return generation == self._generation and not stop.is_set()

    def _pending_count_tiers(self) -> list[tuple[str, int]]:
        pending: list[tuple[str, int]] = []
        cause_ids = self._cause_ids()
        if "epilepsy" in cause_ids:
            cause_ids = ["epilepsy"] + [cause_id for cause_id in cause_ids if cause_id != "epilepsy"]
        for cause_id in cause_ids:
            for tier in range(2, self._max_tier(cause_id) + 1):
                if self.tier_counts.get(cause_id, {}).get(tier) is None:
                    pending.append((cause_id, tier))
        return pending

    def _count_one_tier(self, cause_id: str, tier: int) -> int:
        spec = self._tier_spec(cause_id, tier)
        if spec.get("records"):
            return count_remote_catalog(spec.get("records"), tier)
        return len(tier_slices(self.project, cause_id, tier, self.offline))

    def _count_remaining_tiers(self, generation: int, stop: threading.Event) -> None:
        errors: list[str] = []
        pending = self._pending_count_tiers()
        if pending:
            workers = min(
                DEFAULT_COUNT_WORKERS,
                max(1, int(os.environ.get("PBD_CATALOG_COUNT_WORKERS") or DEFAULT_COUNT_WORKERS)),
                len(pending),
            )
            with ThreadPoolExecutor(max_workers=workers) as pool:
                futures = {
                    pool.submit(self._count_one_tier, cause_id, tier): (cause_id, tier)
                    for cause_id, tier in pending
                }
                for future in as_completed(futures):
                    cause_id, tier = futures[future]
                    if not self._generation_active(generation, stop):
                        return
                    try:
                        count = future.result()
                    except Exception as exc:  # noqa: BLE001 - keep serving materialized units
                        if not self._generation_active(generation, stop):
                            return
                        errors.append(f"{cause_id} tier {tier}: {exc}")
                        continue
                    if not self._generation_active(generation, stop):
                        return
                    with self._lock:
                        if generation != self._generation or stop.is_set():
                            return
                        self.tier_counts[cause_id][tier] = count
                        self.error = "; ".join(errors) if errors else None
                        self.expanding = True
                        self.ready = False
                        self._publish_flags()
        with self._lock:
            if generation != self._generation or stop.is_set():
                return
            self.error = "; ".join(errors) if errors else None
            self.expanding = bool(errors) or not self._counts_complete()
            self.ready = not errors and self._counts_complete()
            self._publish_flags()
        if errors or not self._counts_complete():
            stop.wait(15)
            if self._generation_active(generation, stop):
                self._count_remaining_tiers(generation, stop)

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

    def _next_incomplete_tier(self, cause_id: str) -> int | None:
        for tier in range(1, self._max_tier(cause_id) + 1):
            if not self._tier_complete(cause_id, tier):
                return tier
        return None

    def ensure_cause_work(self, cause_id: str, device_id: str) -> None:
        with self._lock:
            if self.store.device_has_leasable_unit(cause_id, device_id):
                return
            tier = self._next_incomplete_tier(cause_id)
            if tier is None:
                return
            try:
                self.materialize_chunk(cause_id, tier)
                self._mark_recovered()
            except Exception as exc:  # noqa: BLE001 - leave cause unexhausted
                self.error = str(exc)
                self.expanding = True
                self.ready = False
                self._publish_flags()

    def _mark_recovered(self) -> None:
        if self._counts_complete():
            self.error = None
            self.expanding = False
            self.ready = True
        self._publish_flags()

    def stats_overlay(self, causes: list[dict[str, Any]]) -> list[dict[str, Any]]:
        with self._lock:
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
        self._retire_counting_thread()

    def _retire_counting_thread(self) -> None:
        self._generation += 1
        self._stop.set()
        thread = self._thread
        self._thread = None
        if thread is not None and thread.is_alive():
            thread.join(timeout=2)

    def reload_project(self, project: dict[str, Any], bundle_sha256: str) -> None:
        self._retire_counting_thread()
        with self._lock:
            self.project = project
            self.bundle_sha256 = bundle_sha256
            self.tier_counts = {}
            self.materialized_count = {}
            self.expanding = False
            self.ready = self.offline
            self.error = None
            self._stop = threading.Event()
            self._init_counts()
            self._recover_progress()
            self.seed_startup()
