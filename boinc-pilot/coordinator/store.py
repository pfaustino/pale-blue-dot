"""Durable coordinator state: SQLite for leases, JSONL for the verified ledger."""

from __future__ import annotations

import gzip
import hashlib
import json
import shutil
import sqlite3
import threading
import time
from pathlib import Path
from typing import Any

from coordinator.workloads import record_tier, seed_units_from_project


class CoordinatorError(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status
        self.message = message


class Store:
    def __init__(
        self,
        data_dir: Path,
        lease_ttl_sec: int = 120,
        units: list[dict[str, Any]] | None = None,
        project: dict[str, Any] | None = None,
    ):
        self.data_dir = data_dir
        self.lease_ttl_sec = lease_ttl_sec
        self.data_dir.mkdir(parents=True, exist_ok=True)
        self.db_path = self.data_dir / "coordinator.sqlite"
        self.ledger_path = self.data_dir / "verified.jsonl"
        self._lock = threading.Lock()
        self._stats_cache: dict[str, Any] | None = None
        self._stats_cache_at = 0.0
        self._lease_metrics: dict[str, Any] = {
            "live_leases": 0,
            "active_leases_per_device_avg": 0.0,
            "active_leases_per_device_max": 0,
            "devices_with_leases": 0,
            "updated_at": 0.0,
        }
        self._conn = sqlite3.connect(self.db_path, check_same_thread=False, timeout=5)
        self._configure_connection()
        self._init_schema()
        if units is None:
            units = seed_units_from_project(project) if project is not None else []
        self.catalog_expanding = False
        self.catalog_ready = True
        self.catalog_error = None
        self._carried_verified: dict[tuple[str, str, str], str] = {}
        self._load_carried_verified()
        self._previous_fingerprints: dict[str, str] = {}
        self._next_fingerprints: dict[str, str] = {}
        self._load_fingerprints()
        if units:
            self._seed_if_empty(units)

    def device_has_leasable_unit(self, cause_id: str, device_id: str) -> bool:
        now = time.time()
        with self._lock:
            self._expire_leases(now)
            self._conn.commit()
            if self._active_lease_row_locked(device_id) is not None:
                return True
            row = self._find_lease_unit_locked(cause_id, device_id)
        return row is not None

    def materialized_counts(self) -> dict[str, dict[int, int]]:
        with self._lock:
            rows = self._conn.execute(
                """
                SELECT cause_id, CAST(json_extract(payload_json, '$.tier') AS INTEGER) AS tier, COUNT(*) AS n
                FROM work_units
                WHERE archived = 0
                GROUP BY cause_id, tier
                """
            ).fetchall()
        counts: dict[str, dict[int, int]] = {}
        for row in rows:
            tier = int(row["tier"] or 0)
            if tier <= 0:
                continue
            cause_counts = counts.setdefault(row["cause_id"], {})
            cause_counts[tier] = int(row["n"])
        return counts

    def add_units(self, units: list[dict[str, Any]]) -> int:
        with self._lock:
            before = self._conn.execute("SELECT COUNT(*) FROM work_units").fetchone()[0]
            self._seed_if_empty(units)
            after = self._conn.execute("SELECT COUNT(*) FROM work_units").fetchone()[0]
        return after - before

    def _invalidate_stats_cache(self) -> None:
        self._stats_cache = None
        self._stats_cache_at = 0.0

    def _configure_connection(self) -> None:
        self._conn.row_factory = sqlite3.Row
        self._conn.execute("PRAGMA journal_mode=WAL")
        self._conn.execute("PRAGMA foreign_keys=ON")
        self._conn.execute("PRAGMA busy_timeout=5000")
        self._conn.execute("PRAGMA synchronous=NORMAL")

    def close(self) -> None:
        with self._lock:
            self._conn.close()

    def backup_sqlite(self, dest: Path) -> None:
        dest.parent.mkdir(parents=True, exist_ok=True)
        with self._lock:
            self._conn.commit()
            snapshot = sqlite3.connect(dest)
            try:
                self._conn.backup(snapshot)
            finally:
                snapshot.close()

    def restore_sqlite(self, source: Path) -> None:
        with self._lock:
            self._conn.close()
            shutil.copy2(source, self.db_path)
            for suffix in ("-wal", "-shm"):
                extra = Path(str(self.db_path) + suffix)
                if extra.exists():
                    extra.unlink()
            self._conn = sqlite3.connect(self.db_path, check_same_thread=False, timeout=5)
            self._configure_connection()
            self._migrate_schema()
            self._conn.commit()
            self.bundle_sha256 = self._meta_get("bundle_sha256")
            try:
                self.generation = int(self._meta_get("generation") or "0")
            except ValueError:
                self.generation = 0
            self._load_carried_verified()
            self._load_fingerprints()

    def _init_schema(self) -> None:
        self._conn.executescript(
            """
            CREATE TABLE IF NOT EXISTS volunteers (
                device_id TEXT PRIMARY KEY,
                contributor_id TEXT NOT NULL,
                cause_id TEXT,
                capabilities_json TEXT NOT NULL,
                registered_at REAL NOT NULL,
                last_seen REAL NOT NULL
            );
            CREATE TABLE IF NOT EXISTS work_units (
                work_unit_id TEXT PRIMARY KEY,
                cause_id TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                status TEXT NOT NULL,
                verified_sha256 TEXT,
                created_at REAL NOT NULL
            );
            CREATE TABLE IF NOT EXISTS replicas (
                replica_id INTEGER PRIMARY KEY AUTOINCREMENT,
                work_unit_id TEXT NOT NULL,
                slot INTEGER NOT NULL,
                device_id TEXT,
                contributor_id TEXT,
                status TEXT NOT NULL,
                lease_expires_at REAL,
                result_sha256 TEXT,
                compute_lane TEXT,
                compute_ms INTEGER,
                summary TEXT,
                submitted_at REAL,
                UNIQUE(work_unit_id, slot),
                FOREIGN KEY(work_unit_id) REFERENCES work_units(work_unit_id)
            );
            CREATE TABLE IF NOT EXISTS quorum_events (
                event_id INTEGER PRIMARY KEY AUTOINCREMENT,
                work_unit_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                detail_json TEXT NOT NULL,
                created_at REAL NOT NULL
            );
            CREATE TABLE IF NOT EXISTS coordinator_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            """
        )
        self._migrate_schema()
        self._conn.commit()
        self.bundle_sha256 = self._meta_get("bundle_sha256")
        try:
            self.generation = int(self._meta_get("generation") or "0")
        except ValueError:
            self.generation = 0

    def _table_columns(self, table: str) -> set[str]:
        return {row[1] for row in self._conn.execute(f"PRAGMA table_info({table})")}

    def _migrate_schema(self) -> None:
        unit_cols = self._table_columns("work_units")
        if "bundle_sha256" not in unit_cols:
            self._conn.execute("ALTER TABLE work_units ADD COLUMN bundle_sha256 TEXT NOT NULL DEFAULT ''")
        if "archived" not in unit_cols:
            self._conn.execute("ALTER TABLE work_units ADD COLUMN archived INTEGER NOT NULL DEFAULT 0")
        replica_cols = self._table_columns("replicas")
        if "bundle_sha256" not in replica_cols:
            self._conn.execute("ALTER TABLE replicas ADD COLUMN bundle_sha256 TEXT NOT NULL DEFAULT ''")
        # Nullable identity columns are safe on the existing production database.
        # Older runners omit these fields; existing rows stay readable as unknown.
        volunteer_cols = self._table_columns("volunteers")
        for column in ("hostname", "client_version", "client_commit", "compute_lane", "gpu_name"):
            if column not in volunteer_cols:
                self._conn.execute(f"ALTER TABLE volunteers ADD COLUMN {column} TEXT")
        self._conn.execute(
            """
            CREATE TABLE IF NOT EXISTS coordinator_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            )
            """
        )
        # Idempotent indexes for admin per-device and live-lease queries.
        # CREATE INDEX IF NOT EXISTS is safe on the existing production database.
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_replicas_device_id ON replicas(device_id)"
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_replicas_device_status ON replicas(device_id, status)"
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_replicas_device_submitted ON replicas(device_id, submitted_at)"
        )
        # The broad (status, lease_expires_at) index makes SQLite scan every
        # available replica for the old lease query. Keep a partial index for
        # live leases only, and drop the harmful one if a previous build created it.
        self._conn.execute("DROP INDEX IF EXISTS idx_replicas_status_expires")
        self._conn.execute(
            """
            CREATE INDEX IF NOT EXISTS idx_replicas_leased_expires
            ON replicas(lease_expires_at)
            WHERE status = 'leased'
            """
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_volunteers_last_seen ON volunteers(last_seen)"
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_volunteers_cause_id ON volunteers(cause_id)"
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_quorum_events_unit_kind ON quorum_events(work_unit_id, kind)"
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_quorum_events_kind_created ON quorum_events(kind, created_at)"
        )
        # Lease selection walks units by cause. Without these, SQLite can scan
        # every available replica and sort the result while holding the store lock.
        self._conn.execute(
            """
            CREATE INDEX IF NOT EXISTS idx_work_units_cause_status_created
            ON work_units(cause_id, archived, status, created_at, work_unit_id)
            """
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_replicas_unit_status ON replicas(work_unit_id, status)"
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_work_units_archived_status ON work_units(archived, status)"
        )
        # Public result listing pages by work_unit_id and filters cause/tier in SQL.
        self._conn.execute(
            """
            CREATE INDEX IF NOT EXISTS idx_work_units_cause_status_id
            ON work_units(cause_id, status, archived, work_unit_id)
            """
        )
        self._conn.execute(
            f"""
            CREATE INDEX IF NOT EXISTS idx_work_units_payload_tier
            ON work_units({_WORK_UNIT_TIER_SQL})
            """
        )
        # Result documents are additive. CREATE TABLE IF NOT EXISTS is safe on the
        # existing production database and leaves hash-only historical rows intact.
        self._conn.execute(
            """
            CREATE TABLE IF NOT EXISTS replica_results (
                replica_id INTEGER PRIMARY KEY,
                work_unit_id TEXT NOT NULL,
                result_sha256 TEXT NOT NULL,
                encoding TEXT NOT NULL,
                payload BLOB NOT NULL,
                uncompressed_bytes INTEGER NOT NULL,
                uploaded_at REAL NOT NULL
            )
            """
        )
        self._conn.execute(
            """
            CREATE TABLE IF NOT EXISTS verified_results (
                work_unit_id TEXT PRIMARY KEY,
                cause_id TEXT NOT NULL,
                result_sha256 TEXT NOT NULL,
                encoding TEXT NOT NULL,
                payload BLOB NOT NULL,
                uncompressed_bytes INTEGER NOT NULL,
                stored_at REAL NOT NULL
            )
            """
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_replica_results_unit ON replica_results(work_unit_id)"
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_verified_results_cause ON verified_results(cause_id)"
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_verified_results_sha ON verified_results(result_sha256)"
        )
        # Device-test scores are additive. CREATE TABLE IF NOT EXISTS is safe on
        # the existing Railway volume and leaves lease/ledger tables untouched.
        self._conn.execute(
            """
            CREATE TABLE IF NOT EXISTS device_benchmarks (
                device_id TEXT PRIMARY KEY,
                score REAL NOT NULL,
                cpu_score REAL,
                gpu_score REAL,
                gpu_skipped INTEGER NOT NULL DEFAULT 0,
                cpu_model TEXT,
                gpu_model TEXT,
                runner_version TEXT,
                estimated_verified_per_hour REAL,
                submitted_at REAL NOT NULL
            )
            """
        )
        self._conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_device_benchmarks_score ON device_benchmarks(score)"
        )

    def _meta_get(self, key: str) -> str:
        row = self._conn.execute(
            "SELECT value FROM coordinator_meta WHERE key = ?", (key,)
        ).fetchone()
        return str(row["value"]) if row else ""

    def _meta_set(self, key: str, value: str) -> None:
        self._conn.execute(
            """
            INSERT INTO coordinator_meta (key, value) VALUES (?, ?)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value
            """,
            (key, value),
        )

    def _payload_is_catalog_unit(self, payload_json: str) -> bool:
        try:
            payload = json.loads(payload_json)
        except json.JSONDecodeError:
            return False
        return isinstance(payload, dict) and isinstance(payload.get("slice"), dict)

    def _reseed(self) -> None:
        self._conn.execute("DELETE FROM replica_results")
        self._conn.execute("DELETE FROM verified_results")
        self._conn.execute("DELETE FROM replicas")
        self._conn.execute("DELETE FROM work_units")
        self._conn.execute("DELETE FROM quorum_events")
        self._conn.commit()

    def _stamp_empty_bundle_sha(self, bundle_sha256: str) -> None:
        self._conn.execute(
            """
            UPDATE work_units
            SET bundle_sha256 = ?
            WHERE IFNULL(archived, 0) = 0 AND (bundle_sha256 IS NULL OR bundle_sha256 = '')
            """,
            (bundle_sha256,),
        )
        self._conn.execute(
            """
            UPDATE replicas
            SET bundle_sha256 = ?
            WHERE bundle_sha256 IS NULL OR bundle_sha256 = ''
            """,
            (bundle_sha256,),
        )

    def _set_generation_locked(self, bundle_sha256: str) -> None:
        self.bundle_sha256 = bundle_sha256
        self._meta_set("bundle_sha256", bundle_sha256)
        self._meta_set("generation", str(self.generation))

    def set_bundle_sha256(self, bundle_sha256: str) -> None:
        with self._lock:
            self._stamp_empty_bundle_sha(bundle_sha256)
            self._set_generation_locked(bundle_sha256)
            self._conn.commit()

    def _current_unit_shas_locked(self) -> set[str]:
        rows = self._conn.execute(
            """
            SELECT DISTINCT IFNULL(bundle_sha256, '') AS bundle_sha256
            FROM work_units
            WHERE IFNULL(archived, 0) = 0
            """
        ).fetchall()
        return {str(row["bundle_sha256"] or "") for row in rows}

    def set_fingerprint_context(self, previous: dict[str, str] | None, next_fps: dict[str, str] | None) -> None:
        self._previous_fingerprints = dict(previous or {})
        self._next_fingerprints = dict(next_fps or {})

    def save_compute_fingerprints(self, fingerprints: dict[str, str]) -> None:
        with self._lock:
            self._meta_set("compute_fingerprints", json.dumps(fingerprints, sort_keys=True))
            self._next_fingerprints = dict(fingerprints)
            self._conn.commit()

    def _load_fingerprints(self) -> None:
        raw = self._meta_get("compute_fingerprints")
        if not raw:
            return
        try:
            payload = json.loads(raw)
        except json.JSONDecodeError:
            return
        if isinstance(payload, dict):
            self._next_fingerprints = {str(k): str(v) for k, v in payload.items() if v}
            if not self._previous_fingerprints:
                self._previous_fingerprints = dict(self._next_fingerprints)

    def _computation_unchanged(self, cause_id: str) -> bool:
        previous = self._previous_fingerprints.get(cause_id) or ""
        current = self._next_fingerprints.get(cause_id) or ""
        return bool(previous) and previous == current

    def reconcile_bundle(self, loaded_sha256: str, previous_disk_sha256: str = "") -> dict[str, Any]:
        """Align stored work with the bundle loaded at startup.

        Pre-PR #6 databases have empty bundle SHAs. If the previous on-disk zip
        matches the loaded bundle, stamp those units. Otherwise start a new
        generation so old payloads are never leased against a different bundle.
        """
        with self._lock:
            current_count = self._conn.execute(
                "SELECT COUNT(*) FROM work_units WHERE IFNULL(archived, 0) = 0"
            ).fetchone()[0]
            unit_shas = self._current_unit_shas_locked()
            stored = self.bundle_sha256
            if current_count == 0:
                self._set_generation_locked(loaded_sha256)
                self._conn.commit()
                return {
                    "changed": False,
                    "migrated": False,
                    "previous": stored,
                    "current": loaded_sha256,
                }
            unlabeled = unit_shas <= {""}
            if unlabeled:
                disk_matches = bool(previous_disk_sha256) and previous_disk_sha256 == loaded_sha256
                if disk_matches:
                    self._stamp_empty_bundle_sha(loaded_sha256)
                    self._set_generation_locked(loaded_sha256)
                    self._conn.commit()
                    return {
                        "changed": False,
                        "migrated": True,
                        "previous": previous_disk_sha256,
                        "current": loaded_sha256,
                    }
                return self._adopt_bundle_locked(loaded_sha256)
            if stored == loaded_sha256 and unit_shas <= {loaded_sha256, ""}:
                if "" in unit_shas:
                    self._stamp_empty_bundle_sha(loaded_sha256)
                self._set_generation_locked(loaded_sha256)
                self._conn.commit()
                return {
                    "changed": False,
                    "migrated": False,
                    "previous": stored,
                    "current": loaded_sha256,
                }
            return self._adopt_bundle_locked(loaded_sha256)

    def adopt_bundle(self, new_sha256: str) -> dict[str, Any]:
        """Retire the current generation so results from two bundles are never compared.

        Verified ledger rows stay in verified.jsonl. Current work units are archived
        under generation-specific ids, in-flight leases are invalidated, and the
        planner rematerializes the new catalog as a fresh generation.
        """
        with self._lock:
            return self._adopt_bundle_locked(new_sha256)

    def _adopt_bundle_locked(self, new_sha256: str) -> dict[str, Any]:
        previous = self.bundle_sha256
        carried = self._verified_progress_locked()
        if previous == new_sha256:
            current_shas = self._current_unit_shas_locked()
            if current_shas <= {new_sha256, ""}:
                if "" in current_shas:
                    self._stamp_empty_bundle_sha(new_sha256)
                    self._conn.commit()
                return {"changed": False, "archived": 0, "previous": previous, "current": new_sha256}
        now = time.time()
        current = self._conn.execute(
            "SELECT work_unit_id FROM work_units WHERE IFNULL(archived, 0) = 0"
        ).fetchall()
        archived = 0
        next_generation = self.generation + 1
        try:
            self._conn.commit()
            # SQLite ignores foreign_keys changes inside a transaction.
            self._conn.execute("PRAGMA foreign_keys=OFF")
            self._conn.execute("BEGIN IMMEDIATE")
            for row in current:
                original = row["work_unit_id"]
                archived_id = (
                    f"archived:{next_generation}:{previous or 'unknown'}:{original}"
                )
                self._conn.execute(
                    """
                    UPDATE replicas
                    SET work_unit_id = ?,
                        status = CASE
                            WHEN status IN ('leased', 'available') THEN 'superseded'
                            ELSE status
                        END,
                        lease_expires_at = NULL
                    WHERE work_unit_id = ?
                    """,
                    (archived_id, original),
                )
                self._conn.execute(
                    """
                    UPDATE work_units
                    SET work_unit_id = ?, archived = 1
                    WHERE work_unit_id = ?
                    """,
                    (archived_id, original),
                )
                self._conn.execute(
                    "UPDATE replica_results SET work_unit_id = ? WHERE work_unit_id = ?",
                    (archived_id, original),
                )
                self._conn.execute(
                    "UPDATE verified_results SET work_unit_id = ? WHERE work_unit_id = ?",
                    (archived_id, original),
                )
                self._event(
                    original,
                    "bundle_superseded",
                    {
                        "previous_bundle_sha256": previous,
                        "next_bundle_sha256": new_sha256,
                        "archived_work_unit_id": archived_id,
                        "generation": next_generation,
                    },
                    now,
                )
                archived += 1
            self.generation = next_generation
            self._set_generation_locked(new_sha256)
            self._carried_verified = carried
            self._save_carried_verified_locked()
            self._conn.commit()
        except Exception:
            self._conn.rollback()
            self.bundle_sha256 = previous
            self.generation = next_generation - 1
            raise
        finally:
            self._conn.execute("PRAGMA foreign_keys=ON")
        return {
            "changed": True,
            "archived": archived,
            "previous": previous,
            "current": new_sha256,
            "generation": self.generation,
        }

    def _load_carried_verified(self) -> None:
        raw = self._meta_get("carried_verified")
        if not raw:
            self._carried_verified = {}
            return
        try:
            payload = json.loads(raw)
        except json.JSONDecodeError:
            self._carried_verified = {}
            return
        carried: dict[tuple[str, str, str], str] = {}
        if isinstance(payload, dict):
            for key, digest in payload.items():
                if not isinstance(key, str) or not isinstance(digest, str) or not digest:
                    continue
                parts = key.split("\t")
                # Legacy keys were cause\tslice and mixed tiers that reused slice ids.
                # Ignore those entries so a later generation cannot copy the wrong hash.
                if len(parts) != 3:
                    continue
                cause_id, tier, slice_id = parts
                if cause_id and tier and slice_id:
                    carried[(cause_id, tier, slice_id)] = digest
        self._carried_verified = carried

    def _save_carried_verified_locked(self) -> None:
        encoded = {
            f"{cause_id}\t{tier}\t{slice_id}": digest
            for (cause_id, tier, slice_id), digest in self._carried_verified.items()
        }
        self._meta_set("carried_verified", json.dumps(encoded, sort_keys=True))

    def _verified_progress_locked(self) -> dict[tuple[str, str, str], str]:
        rows = self._conn.execute(
            """
            SELECT cause_id, payload_json, verified_sha256
            FROM work_units
            WHERE status = 'verified' AND IFNULL(verified_sha256, '') != ''
            """
        ).fetchall()
        carried: dict[tuple[str, str, str], str] = dict(self._carried_verified)
        for row in rows:
            try:
                payload = json.loads(row["payload_json"])
            except json.JSONDecodeError:
                continue
            if not isinstance(payload, dict):
                continue
            slice_obj = payload.get("slice") if isinstance(payload.get("slice"), dict) else {}
            slice_id = str(payload.get("slice_id") or slice_obj.get("id") or "")
            digest = str(row["verified_sha256"] or "")
            cause_id = str(row["cause_id"])
            tier = str(record_tier(payload) or payload.get("tier") or 1)
            if slice_id and digest and self._computation_unchanged(cause_id):
                carried[(cause_id, tier, slice_id)] = digest
        return carried

    def _insert_unit(self, unit: dict[str, Any], now: float) -> None:
        payload = unit.get("payload") if isinstance(unit.get("payload"), dict) else {}
        slice_obj = payload.get("slice") if isinstance(payload.get("slice"), dict) else {}
        slice_id = str(payload.get("slice_id") or slice_obj.get("id") or "")
        cause_id = str(unit["cause_id"])
        tier = str(record_tier(payload) or payload.get("tier") or 1)
        carried_sha = ""
        if self._computation_unchanged(cause_id):
            carried_sha = self._carried_verified.get((cause_id, tier, slice_id), "")
        status = "verified" if carried_sha else "open"
        self._conn.execute(
            """
            INSERT INTO work_units (
                work_unit_id, cause_id, payload_json, status, created_at, bundle_sha256, archived, verified_sha256
            )
            VALUES (?, ?, ?, ?, ?, ?, 0, ?)
            """,
            (
                unit["work_unit_id"],
                unit["cause_id"],
                json.dumps(unit["payload"]),
                status,
                now,
                self.bundle_sha256,
                carried_sha or None,
            ),
        )
        replica_status = "submitted" if carried_sha else "available"
        for slot in (1, 2):
            self._conn.execute(
                """
                INSERT INTO replicas (work_unit_id, slot, status, bundle_sha256, result_sha256)
                VALUES (?, ?, ?, ?, ?)
                """,
                (unit["work_unit_id"], slot, replica_status, self.bundle_sha256, carried_sha or None),
            )

    def _seed_if_empty(self, units: list[dict[str, Any]]) -> None:
        count = self._conn.execute(
            "SELECT COUNT(*) FROM work_units WHERE IFNULL(archived, 0) = 0"
        ).fetchone()[0]
        if count:
            sample = self._conn.execute(
                "SELECT payload_json FROM work_units WHERE IFNULL(archived, 0) = 0 LIMIT 1"
            ).fetchone()
            if not (sample and self._payload_is_catalog_unit(sample["payload_json"])):
                self._reseed()
                count = 0
        now = time.time()
        added = 0
        for unit in units:
            exists = self._conn.execute(
                "SELECT 1 FROM work_units WHERE work_unit_id = ?",
                (unit["work_unit_id"],),
            ).fetchone()
            if exists:
                continue
            self._insert_unit(unit, now)
            added += 1
        if added or count == 0:
            self._conn.commit()

    def _expire_leases(self, now: float) -> None:
        expired = self._conn.execute(
            """
            SELECT replica_id, work_unit_id, device_id FROM replicas
            WHERE status = 'leased' AND lease_expires_at IS NOT NULL AND lease_expires_at < ?
            """,
            (now,),
        ).fetchall()
        touched: set[str] = set()
        for row in expired:
            self._conn.execute(
                """
                UPDATE replicas
                SET status = 'available', device_id = NULL, contributor_id = NULL,
                    lease_expires_at = NULL
                WHERE replica_id = ?
                """,
                (row["replica_id"],),
            )
            self._event(
                row["work_unit_id"],
                "lease_expired",
                {"device_id": row["device_id"], "replica_id": row["replica_id"]},
                now,
            )
            touched.add(str(row["work_unit_id"]))
        for work_unit_id in touched:
            self._refresh_unit_lease_status_locked(work_unit_id)

    def _refresh_unit_lease_status_locked(self, work_unit_id: str) -> None:
        unit = self._conn.execute(
            """
            SELECT status FROM work_units
            WHERE work_unit_id = ? AND IFNULL(archived, 0) = 0
            """,
            (work_unit_id,),
        ).fetchone()
        if unit is None:
            return
        current = str(unit["status"] or "")
        if current in ("verified", "quarantine", "tiebreak"):
            return
        counts = self._conn.execute(
            """
            SELECT
                SUM(CASE WHEN status = 'submitted' THEN 1 ELSE 0 END) AS submitted,
                SUM(CASE WHEN status = 'leased' THEN 1 ELSE 0 END) AS leased
            FROM replicas
            WHERE work_unit_id = ?
            """,
            (work_unit_id,),
        ).fetchone()
        submitted = int(counts["submitted"] or 0)
        leased = int(counts["leased"] or 0)
        next_status = "leased" if submitted or leased else "open"
        if next_status != current:
            self._conn.execute(
                "UPDATE work_units SET status = ? WHERE work_unit_id = ?",
                (next_status, work_unit_id),
            )

    def _event(self, work_unit_id: str, kind: str, detail: dict, now: float) -> None:
        self._conn.execute(
            """
            INSERT INTO quorum_events (work_unit_id, kind, detail_json, created_at)
            VALUES (?, ?, ?, ?)
            """,
            (work_unit_id, kind, json.dumps(detail, sort_keys=True), now),
        )

    def register(self, body: dict[str, Any]) -> dict[str, Any]:
        device_id = _require(body, "device_id")
        contributor_id = _require(body, "contributor_id")
        capabilities = body.get("capabilities") or {}
        if not isinstance(capabilities, dict):
            raise CoordinatorError(400, "capabilities must be an object")
        cause_id = body.get("cause_id") or body.get("causeId")
        hostname = _optional_identity(body, capabilities, "hostname")
        client_version = _optional_identity(body, capabilities, "version")
        client_commit = _optional_identity(body, capabilities, "commit") or client_version
        compute_lane = (
            _optional_identity(body, capabilities, "lane")
            or _optional_identity(body, capabilities, "compute_lane")
        )
        gpu_name = _optional_identity(body, capabilities, "gpu_name")
        now = time.time()
        with self._lock:
            self._invalidate_stats_cache()
            existing = self._conn.execute(
                "SELECT cause_id FROM volunteers WHERE device_id = ?", (device_id,)
            ).fetchone()
            stay_cause = cause_id or (existing["cause_id"] if existing else None)
            self._conn.execute(
                """
                INSERT INTO volunteers (
                    device_id, contributor_id, cause_id, capabilities_json, registered_at, last_seen,
                    hostname, client_version, client_commit, compute_lane, gpu_name
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(device_id) DO UPDATE SET
                    contributor_id = excluded.contributor_id,
                    cause_id = COALESCE(excluded.cause_id, volunteers.cause_id),
                    capabilities_json = excluded.capabilities_json,
                    last_seen = excluded.last_seen,
                    hostname = COALESCE(excluded.hostname, volunteers.hostname),
                    client_version = COALESCE(excluded.client_version, volunteers.client_version),
                    client_commit = COALESCE(excluded.client_commit, volunteers.client_commit),
                    compute_lane = COALESCE(excluded.compute_lane, volunteers.compute_lane),
                    gpu_name = COALESCE(excluded.gpu_name, volunteers.gpu_name)
                """,
                (
                    device_id,
                    contributor_id,
                    stay_cause,
                    json.dumps(capabilities, sort_keys=True),
                    now,
                    now,
                    hostname,
                    client_version,
                    client_commit,
                    compute_lane,
                    gpu_name,
                ),
            )
            self._conn.commit()
            row = self._conn.execute(
                "SELECT * FROM volunteers WHERE device_id = ?", (device_id,)
            ).fetchone()
        return {
            "device_id": row["device_id"],
            "contributor_id": row["contributor_id"],
            "cause_id": row["cause_id"],
            "capabilities": json.loads(row["capabilities_json"]),
        }

    def _require_client_bundle(self, body: dict[str, Any]) -> str:
        client = str(body.get("bundle_sha256") or body.get("bundleSha256") or "").strip().lower()
        if not client:
            raise CoordinatorError(
                409,
                "bundle_sha256 is required; update the runner to send the loaded workload bundle SHA-256",
            )
        if len(client) != 64 or any(c not in "0123456789abcdef" for c in client):
            raise CoordinatorError(400, "bundle_sha256 must be a 64-character hex digest")
        if self.bundle_sha256 and client != self.bundle_sha256:
            raise CoordinatorError(
                409,
                "bundle mismatch: runner loaded a different workload bundle",
            )
        raw_generation = body.get("bundle_generation", body.get("bundleGeneration"))
        if raw_generation is None or str(raw_generation).strip() == "":
            raise CoordinatorError(
                409,
                "bundle_generation is required; update the runner to send the loaded workload generation",
            )
        try:
            generation = int(raw_generation)
        except (TypeError, ValueError) as exc:
            raise CoordinatorError(400, "bundle_generation must be an integer") from exc
        if generation != self.generation:
            raise CoordinatorError(
                409,
                "bundle mismatch: runner loaded a different workload generation",
            )
        return client

    def lease(self, body: dict[str, Any]) -> dict[str, Any]:
        device_id = _require(body, "device_id")
        cause_id = body.get("causeId") or body.get("cause_id")
        if not cause_id:
            raise CoordinatorError(400, "causeId is required")
        now = time.time()
        with self._lock:
            self._invalidate_stats_cache()
            self._require_client_bundle(body)
            self._expire_leases(now)
            volunteer = self._conn.execute(
                "SELECT * FROM volunteers WHERE device_id = ?", (device_id,)
            ).fetchone()
            if volunteer is None:
                raise CoordinatorError(404, "device is not registered")
            stay = volunteer["cause_id"]
            if stay and stay != cause_id:
                raise CoordinatorError(
                    409,
                    f"stay-on-cause: device is bound to {stay}, not {cause_id}",
                )
            if not stay:
                self._conn.execute(
                    "UPDATE volunteers SET cause_id = ?, last_seen = ? WHERE device_id = ?",
                    (cause_id, now, device_id),
                )
            else:
                self._conn.execute(
                    "UPDATE volunteers SET last_seen = ? WHERE device_id = ?",
                    (now, device_id),
                )

            # A device may hold only one live lease. A retry or a premature
            # follow-up request returns the existing lease instead of stacking
            # another unit (or a second replica of the same unit).
            existing = self._active_lease_row_locked(device_id)
            if existing is not None:
                expires = now + self.lease_ttl_sec
                self._conn.execute(
                    "UPDATE replicas SET lease_expires_at = ? WHERE replica_id = ?",
                    (expires, existing["replica_id"]),
                )
                self._conn.commit()
                self._refresh_lease_metrics_locked(now)
                return self._format_lease_locked(
                    existing, device_id, volunteer["contributor_id"], expires
                )

            # Prefer a unit that already has one submitted replica from another device.
            candidate = self._find_lease_candidate_locked(cause_id, device_id)
            if candidate is None:
                self._conn.commit()
                self._refresh_lease_metrics_locked(now)
                raise CoordinatorError(404, f"no work available for cause {cause_id}")

            expires = now + self.lease_ttl_sec
            self._conn.execute(
                """
                UPDATE replicas
                SET status = 'leased', device_id = ?, contributor_id = ?, lease_expires_at = ?
                WHERE replica_id = ?
                """,
                (device_id, volunteer["contributor_id"], expires, candidate["replica_id"]),
            )
            self._conn.execute(
                "UPDATE work_units SET status = 'leased' WHERE work_unit_id = ? AND status = 'open'",
                (candidate["work_unit_id"],),
            )
            self._event(
                candidate["work_unit_id"],
                "leased",
                {
                    "device_id": device_id,
                    "slot": candidate["slot"],
                    "lease_expires_at": expires,
                },
                now,
            )
            self._conn.commit()
            self._refresh_lease_metrics_locked(now)
            return self._format_lease_locked(
                candidate, device_id, volunteer["contributor_id"], expires
            )

    def fail(self, body: dict[str, Any]) -> dict[str, Any]:
        work_unit_id = _require(body, "work_unit_id")
        device_id = _require(body, "device_id")
        reason = str(body.get("reason") or "timeout")
        now = time.time()
        with self._lock:
            self._invalidate_stats_cache()
            self._expire_leases(now)
            replica = self._conn.execute(
                """
                SELECT * FROM replicas
                WHERE work_unit_id = ? AND device_id = ? AND status = 'leased'
                """,
                (work_unit_id, device_id),
            ).fetchone()
            if replica is None:
                raise CoordinatorError(409, "no active lease for this device and work unit")
            self._conn.execute(
                """
                UPDATE replicas
                SET status = 'available', device_id = NULL, contributor_id = NULL,
                    lease_expires_at = NULL
                WHERE replica_id = ?
                """,
                (replica["replica_id"],),
            )
            self._event(
                work_unit_id,
                "unit_failed",
                {"device_id": device_id, "reason": reason, "replica_id": replica["replica_id"]},
                now,
            )
            failures = self._conn.execute(
                """
                SELECT COUNT(*) FROM quorum_events
                WHERE work_unit_id = ? AND kind = 'unit_failed'
                """,
                (work_unit_id,),
            ).fetchone()[0]
            poisoned = int(failures) >= 2
            if poisoned:
                self._conn.execute(
                    "UPDATE work_units SET status = 'quarantine' WHERE work_unit_id = ?",
                    (work_unit_id,),
                )
                self._event(
                    work_unit_id,
                    "poisoned",
                    {"failures": int(failures), "reason": reason},
                    now,
                )
            else:
                self._refresh_unit_lease_status_locked(work_unit_id)
            self._conn.execute(
                "UPDATE volunteers SET last_seen = ? WHERE device_id = ?",
                (now, device_id),
            )
            self._conn.commit()
            self._refresh_lease_metrics_locked(now)
            return {
                "work_unit_id": work_unit_id,
                "device_id": device_id,
                "status": "quarantine" if poisoned else "released",
                "failures": int(failures),
                "poisoned": poisoned,
            }

    def renew(self, body: dict[str, Any]) -> dict[str, Any]:
        work_unit_id = _require(body, "work_unit_id")
        device_id = _require(body, "device_id")
        now = time.time()
        with self._lock:
            self._invalidate_stats_cache()
            self._expire_leases(now)
            replica = self._conn.execute(
                """
                SELECT * FROM replicas
                WHERE work_unit_id = ? AND device_id = ? AND status = 'leased'
                """,
                (work_unit_id, device_id),
            ).fetchone()
            if replica is None:
                raise CoordinatorError(409, "no active lease for this device and work unit")
            expires = now + self.lease_ttl_sec
            self._conn.execute(
                """
                UPDATE replicas SET lease_expires_at = ? WHERE replica_id = ?
                """,
                (expires, replica["replica_id"]),
            )
            self._conn.execute(
                "UPDATE volunteers SET last_seen = ? WHERE device_id = ?",
                (now, device_id),
            )
            self._event(
                work_unit_id,
                "lease_renewed",
                {"device_id": device_id, "replica_id": replica["replica_id"], "lease_expires_at": expires},
                now,
            )
            self._conn.commit()
            self._refresh_lease_metrics_locked(now)
            return {
                "work_unit_id": work_unit_id,
                "device_id": device_id,
                "replica_slot": replica["slot"],
                "lease_expires_at": expires,
                "lease_ttl_sec": self.lease_ttl_sec,
            }

    def unit_status(self, work_unit_id: str) -> dict[str, Any]:
        now = time.time()
        with self._lock:
            self._expire_leases(now)
            self._conn.commit()
            unit = self._conn.execute(
                """
                SELECT * FROM work_units
                WHERE work_unit_id = ? AND IFNULL(archived, 0) = 0
                """,
                (work_unit_id,),
            ).fetchone()
            if unit is None:
                raise CoordinatorError(404, "unknown work unit")
            replicas = self._conn.execute(
                """
                SELECT slot, device_id, status, result_sha256
                FROM replicas WHERE work_unit_id = ? ORDER BY slot ASC
                """,
                (work_unit_id,),
            ).fetchall()
            result_stored = self._verified_result_exists_locked(unit["work_unit_id"])
        submitted = [row for row in replicas if row["status"] == "submitted"]
        return {
            "work_unit_id": unit["work_unit_id"],
            "cause_id": unit["cause_id"],
            "status": unit["status"],
            "payload": json.loads(unit["payload_json"]) if unit["payload_json"] else {},
            "verified_sha256": unit["verified_sha256"],
            "bundle_sha256": unit["bundle_sha256"] or self.bundle_sha256,
            "bundle_generation": self.generation,
            "result_stored": result_stored,
            "submitted": len(submitted),
            "needed": 2 if unit["status"] != "tiebreak" else 3,
            "replicas": [
                {
                    "slot": row["slot"],
                    "device_id": row["device_id"],
                    "status": row["status"],
                    "result_sha256": row["result_sha256"],
                }
                for row in replicas
            ],
        }

    def submit(self, body: dict[str, Any], result_bytes: bytes | None = None) -> dict[str, Any]:
        work_unit_id = _require(body, "work_unit_id")
        device_id = _require(body, "device_id")
        contributor_id = _require(body, "contributor_id")
        result_sha256 = _require(body, "result_sha256").lower()
        if len(result_sha256) != 64 or any(c not in "0123456789abcdef" for c in result_sha256):
            raise CoordinatorError(400, "result_sha256 must be a 64-character hex digest")
        if result_bytes is not None:
            digest = hashlib.sha256(result_bytes).hexdigest()
            if digest != result_sha256:
                raise CoordinatorError(400, "uploaded result bytes do not match result_sha256")
        compute_lane = body.get("compute_lane") or "cpu"
        compute_ms = int(body.get("compute_ms") or 0)
        summary = body.get("summary") or ""
        now = time.time()
        with self._lock:
            self._invalidate_stats_cache()
            self._require_client_bundle(body)
            self._expire_leases(now)
            replica = self._conn.execute(
                """
                SELECT * FROM replicas
                WHERE work_unit_id = ? AND device_id = ? AND status = 'leased'
                """,
                (work_unit_id, device_id),
            ).fetchone()
            if replica is None:
                raise CoordinatorError(409, "no active lease for this device and work unit")
            if replica["lease_expires_at"] is not None and replica["lease_expires_at"] < now:
                raise CoordinatorError(409, "lease expired")
            unit = self._conn.execute(
                "SELECT * FROM work_units WHERE work_unit_id = ?", (work_unit_id,)
            ).fetchone()
            if unit is None:
                raise CoordinatorError(404, "unknown work unit")
            if int(unit["archived"] or 0) == 1:
                raise CoordinatorError(409, "bundle changed; lease is no longer valid")
            replica_bundle = replica["bundle_sha256"] or unit["bundle_sha256"] or ""
            if self.bundle_sha256 and replica_bundle and replica_bundle != self.bundle_sha256:
                raise CoordinatorError(409, "bundle changed; results from different bundles are not compared")
            if unit["status"] == "verified":
                raise CoordinatorError(409, "work unit already verified")

            self._conn.execute(
                """
                UPDATE replicas
                SET status = 'submitted', contributor_id = ?, result_sha256 = ?,
                    compute_lane = ?, compute_ms = ?, summary = ?, submitted_at = ?,
                    lease_expires_at = NULL
                WHERE replica_id = ?
                """,
                (
                    contributor_id,
                    result_sha256,
                    compute_lane,
                    compute_ms,
                    summary,
                    now,
                    replica["replica_id"],
                ),
            )
            if result_bytes is not None:
                self._store_replica_result_locked(
                    int(replica["replica_id"]),
                    work_unit_id,
                    result_sha256,
                    result_bytes,
                    now,
                )
            self._conn.execute(
                "UPDATE volunteers SET last_seen = ? WHERE device_id = ?",
                (now, device_id),
            )
            outcome = self._evaluate_quorum(work_unit_id, now)
            outcome["result_stored"] = self._verified_result_exists_locked(work_unit_id)
            self._conn.commit()
            self._refresh_lease_metrics_locked(now)
            return outcome

    def _evaluate_quorum(self, work_unit_id: str, now: float) -> dict[str, Any]:
        submitted = self._conn.execute(
            """
            SELECT * FROM replicas
            WHERE work_unit_id = ? AND status = 'submitted'
            ORDER BY slot ASC
            """,
            (work_unit_id,),
        ).fetchall()
        hashes = [row["result_sha256"] for row in submitted]
        devices = [row["device_id"] for row in submitted]
        bundles = {(row["bundle_sha256"] or self.bundle_sha256 or "") for row in submitted}
        if len(bundles) > 1:
            raise CoordinatorError(409, "replicas from different bundles are not compared")
        if len(set(devices)) != len(devices):
            raise CoordinatorError(409, "replicas must come from different devices")

        if len(submitted) < 2:
            return {
                "work_unit_id": work_unit_id,
                "status": "awaiting_quorum",
                "submitted": len(submitted),
                "needed": 2,
            }

        counts: dict[str, int] = {}
        for digest in hashes:
            counts[digest] = counts.get(digest, 0) + 1
        winner = next((digest for digest, n in counts.items() if n >= 2), None)

        if winner and len(submitted) == 2 and hashes[0] == hashes[1]:
            return self._verify(work_unit_id, winner, submitted, now, "quorum_match")

        if len(submitted) == 2 and hashes[0] != hashes[1]:
            existing_third = self._conn.execute(
                "SELECT replica_id FROM replicas WHERE work_unit_id = ? AND slot = 3",
                (work_unit_id,),
            ).fetchone()
            if existing_third is None:
                self._conn.execute(
                    """
                    INSERT INTO replicas (work_unit_id, slot, status, bundle_sha256)
                    VALUES (?, 3, 'available', ?)
                    """,
                    (work_unit_id, self.bundle_sha256),
                )
            self._conn.execute(
                "UPDATE work_units SET status = 'tiebreak' WHERE work_unit_id = ?",
                (work_unit_id,),
            )
            self._event(
                work_unit_id,
                "quorum_mismatch",
                {"hashes": hashes, "devices": devices},
                now,
            )
            return {
                "work_unit_id": work_unit_id,
                "status": "tiebreak",
                "submitted": 2,
                "needed": 3,
            }

        if winner:
            matching = [row for row in submitted if row["result_sha256"] == winner]
            return self._verify(work_unit_id, winner, matching, now, "tiebreak_match")

        self._conn.execute(
            "UPDATE work_units SET status = 'quarantine' WHERE work_unit_id = ?",
            (work_unit_id,),
        )
        self._event(
            work_unit_id,
            "quarantine",
            {"hashes": hashes, "devices": devices},
            now,
        )
        return {
            "work_unit_id": work_unit_id,
            "status": "quarantine",
            "submitted": len(submitted),
        }

    def _verify(
        self,
        work_unit_id: str,
        digest: str,
        rows: list[sqlite3.Row],
        now: float,
        kind: str,
    ) -> dict[str, Any]:
        unit = self._conn.execute(
            "SELECT * FROM work_units WHERE work_unit_id = ?", (work_unit_id,)
        ).fetchone()
        self._conn.execute(
            """
            UPDATE work_units
            SET status = 'verified', verified_sha256 = ?
            WHERE work_unit_id = ?
            """,
            (digest, work_unit_id),
        )
        record = {
            "work_unit_id": work_unit_id,
            "cause_id": unit["cause_id"],
            "result_sha256": digest,
            "bundle_sha256": unit["bundle_sha256"] or self.bundle_sha256,
            "verified_at": now,
            "replicas": [
                {
                    "device_id": row["device_id"],
                    "contributor_id": row["contributor_id"],
                    "compute_lane": row["compute_lane"],
                    "compute_ms": row["compute_ms"],
                    "summary": row["summary"],
                    "result_sha256": row["result_sha256"],
                }
                for row in rows
            ],
        }
        with self.ledger_path.open("a", encoding="utf-8") as handle:
            handle.write(json.dumps(record, sort_keys=True) + "\n")
        self._event(work_unit_id, kind, {"result_sha256": digest}, now)
        self._promote_canonical_result_locked(work_unit_id, digest, now)
        return {
            "work_unit_id": work_unit_id,
            "status": "verified",
            "result_sha256": digest,
            "cause_id": unit["cause_id"],
        }

    def stats(self, active_window_sec: int = 300) -> dict[str, Any]:
        now = time.time()
        with self._lock:
            cached = self._stats_cache
            if (
                cached is not None
                and cached.get("active_window_sec") == active_window_sec
                and now - self._stats_cache_at < 2.0
            ):
                payload = dict(cached)
                payload.pop("active_window_sec", None)
                return payload
            self._expire_leases(now)
            self._conn.commit()
            active = self._conn.execute(
                "SELECT COUNT(*) FROM volunteers WHERE last_seen >= ?",
                (now - active_window_sec,),
            ).fetchone()[0]
            volunteers = self._conn.execute("SELECT COUNT(*) FROM volunteers").fetchone()[0]
            verified = self._conn.execute(
                "SELECT COUNT(*) FROM work_units WHERE status = 'verified' AND IFNULL(archived, 0) = 0"
            ).fetchone()[0]
            total = self._conn.execute(
                "SELECT COUNT(*) FROM work_units WHERE IFNULL(archived, 0) = 0"
            ).fetchone()[0]
            historical_verified = self._conn.execute(
                "SELECT COUNT(*) FROM work_units WHERE status = 'verified' AND IFNULL(archived, 0) = 1"
            ).fetchone()[0]
            matches = self._conn.execute(
                "SELECT COUNT(*) FROM quorum_events WHERE kind IN ('quorum_match', 'tiebreak_match')"
            ).fetchone()[0]
            mismatches = self._conn.execute(
                "SELECT COUNT(*) FROM quorum_events WHERE kind = 'quorum_mismatch'"
            ).fetchone()[0]
            decided = matches + mismatches
            causes = []
            for row in self._conn.execute(
                """
                SELECT cause_id,
                       COUNT(*) AS total,
                       SUM(CASE WHEN status = 'verified' THEN 1 ELSE 0 END) AS verified
                FROM work_units
                WHERE IFNULL(archived, 0) = 0
                GROUP BY cause_id
                ORDER BY cause_id
                """
            ):
                causes.append(
                    {
                        "cause_id": row["cause_id"],
                        "total": row["total"],
                        "verified": row["verified"],
                    }
                )
            recent = []
            if self.ledger_path.exists():
                lines = self.ledger_path.read_text(encoding="utf-8").splitlines()
                for line in lines[-10:]:
                    if line.strip():
                        recent.append(json.loads(line))
            lease_metrics = self._refresh_lease_metrics_locked(now)
        result = {
            "active_volunteers": active,
            "registered_volunteers": volunteers,
            "verified_work_units": verified,
            "historical_verified_work_units": historical_verified,
            "total_work_units": total,
            "bundle_sha256": self.bundle_sha256,
            "bundle_generation": self.generation,
            "quorum_pass_rate": (matches / decided) if decided else None,
            "quorum_matches": matches,
            "quorum_mismatches": mismatches,
            "causes": causes,
            "recent_verified": list(reversed(recent)),
            "catalog_expanding": self.catalog_expanding,
            "catalog_ready": self.catalog_ready,
            "catalog_error": self.catalog_error,
            "live_leases": lease_metrics["live_leases"],
            "active_leases_per_device_avg": lease_metrics["active_leases_per_device_avg"],
            "active_leases_per_device_max": lease_metrics["active_leases_per_device_max"],
            "devices_with_leases": lease_metrics["devices_with_leases"],
        }
        cached = dict(result)
        cached["active_window_sec"] = active_window_sec
        self._stats_cache = cached
        self._stats_cache_at = now
        return result

    def lease_metrics_snapshot(self) -> dict[str, Any]:
        """Return the in-memory lease metrics. Safe to call without the store lock."""
        snapshot = self._lease_metrics
        return {
            "live_leases": int(snapshot.get("live_leases") or 0),
            "active_leases_per_device_avg": float(snapshot.get("active_leases_per_device_avg") or 0.0),
            "active_leases_per_device_max": int(snapshot.get("active_leases_per_device_max") or 0),
            "devices_with_leases": int(snapshot.get("devices_with_leases") or 0),
            "updated_at": float(snapshot.get("updated_at") or 0.0),
        }

    def refresh_lease_metrics(self) -> dict[str, Any]:
        now = time.time()
        with self._lock:
            self._expire_leases(now)
            self._conn.commit()
            return self._refresh_lease_metrics_locked(now)

    def audit_leases(self, max_per_device: int = 2) -> dict[str, Any]:
        """Expire stale leases, refresh metrics, and report devices over the cap."""
        now = time.time()
        threshold = max(1, int(max_per_device))
        with self._lock:
            self._expire_leases(now)
            self._conn.commit()
            metrics = self._refresh_lease_metrics_locked(now)
            rows = self._conn.execute(
                """
                SELECT device_id, COUNT(*) AS n
                FROM replicas
                WHERE status = 'leased' AND device_id IS NOT NULL AND device_id != ''
                GROUP BY device_id
                HAVING COUNT(*) > ?
                ORDER BY n DESC, device_id ASC
                """,
                (threshold,),
            ).fetchall()
        offenders = [
            {"device_id": row["device_id"], "active_leases": int(row["n"])} for row in rows
        ]
        return {
            **metrics,
            "threshold": threshold,
            "offenders": offenders,
        }

    def _refresh_lease_metrics_locked(self, now: float) -> dict[str, Any]:
        rows = self._conn.execute(
            """
            SELECT device_id, COUNT(*) AS n
            FROM replicas
            WHERE status = 'leased' AND device_id IS NOT NULL AND device_id != ''
            GROUP BY device_id
            """
        ).fetchall()
        counts = [int(row["n"]) for row in rows]
        live = sum(counts)
        devices = len(counts)
        metrics = {
            "live_leases": live,
            "active_leases_per_device_avg": (live / devices) if devices else 0.0,
            "active_leases_per_device_max": max(counts) if counts else 0,
            "devices_with_leases": devices,
            "updated_at": now,
        }
        self._lease_metrics = metrics
        return dict(metrics)

    def _active_lease_row_locked(self, device_id: str) -> sqlite3.Row | None:
        return self._conn.execute(
            """
            SELECT r.replica_id, r.work_unit_id, r.slot, r.lease_expires_at,
                   u.payload_json, u.cause_id
            FROM replicas r
            JOIN work_units u ON u.work_unit_id = r.work_unit_id
            WHERE r.device_id = ?
              AND r.status = 'leased'
              AND IFNULL(u.archived, 0) = 0
            ORDER BY r.lease_expires_at DESC, r.replica_id DESC
            LIMIT 1
            """,
            (device_id,),
        ).fetchone()

    def _format_lease_locked(
        self,
        row: sqlite3.Row | dict[str, Any],
        device_id: str,
        contributor_id: str,
        expires: float,
    ) -> dict[str, Any]:
        payload_json = row["payload_json"]
        slot = row["slot"]
        return {
            "work_unit_id": row["work_unit_id"],
            "replica_slot": slot,
            "cause_id": row["cause_id"],
            "device_id": device_id,
            "contributor_id": contributor_id,
            "lease_expires_at": expires,
            "lease_ttl_sec": self.lease_ttl_sec,
            "payload": json.loads(payload_json),
            "bundle_sha256": self.bundle_sha256,
            "bundle_generation": self.generation,
        }

    def _find_lease_unit_locked(self, cause_id: str, device_id: str) -> sqlite3.Row | None:
        # Pair first: a second device should take a unit that already has one
        # submitted replica, even if a previous lease expired and left the unit
        # marked open. Then finish leased/tiebreak work, then open units.
        row = self._conn.execute(
            """
            SELECT work_unit_id, payload_json, cause_id
            FROM work_units
            WHERE cause_id = ?
              AND archived = 0
              AND status IN ('open', 'leased', 'tiebreak')
              AND EXISTS (
                SELECT 1 FROM replicas submitted
                WHERE submitted.work_unit_id = work_units.work_unit_id
                  AND submitted.status = 'submitted'
                  AND IFNULL(submitted.device_id, '') != ?
              )
              AND EXISTS (
                SELECT 1 FROM replicas r
                WHERE r.work_unit_id = work_units.work_unit_id
                  AND r.status = 'available'
              )
              AND NOT EXISTS (
                SELECT 1 FROM replicas other
                WHERE other.work_unit_id = work_units.work_unit_id
                  AND other.device_id = ?
                  AND other.status IN ('leased', 'submitted')
              )
              AND NOT EXISTS (
                SELECT 1 FROM quorum_events failed
                WHERE failed.work_unit_id = work_units.work_unit_id
                  AND failed.kind = 'unit_failed'
                  AND json_extract(failed.detail_json, '$.device_id') = ?
              )
            ORDER BY created_at ASC, work_unit_id ASC
            LIMIT 1
            """,
            (cause_id, device_id, device_id, device_id),
        ).fetchone()
        if row is not None:
            return row
        for statuses in (("leased", "tiebreak"), ("open",)):
            placeholders = ",".join("?" for _ in statuses)
            row = self._conn.execute(
                f"""
                SELECT work_unit_id, payload_json, cause_id
                FROM work_units
                WHERE cause_id = ?
                  AND archived = 0
                  AND status IN ({placeholders})
                  AND EXISTS (
                    SELECT 1 FROM replicas r
                    WHERE r.work_unit_id = work_units.work_unit_id
                      AND r.status = 'available'
                  )
                  AND NOT EXISTS (
                    SELECT 1 FROM replicas other
                    WHERE other.work_unit_id = work_units.work_unit_id
                      AND other.device_id = ?
                      AND other.status IN ('leased', 'submitted')
                  )
                  AND NOT EXISTS (
                    SELECT 1 FROM quorum_events failed
                    WHERE failed.work_unit_id = work_units.work_unit_id
                      AND failed.kind = 'unit_failed'
                      AND json_extract(failed.detail_json, '$.device_id') = ?
                  )
                ORDER BY created_at ASC, work_unit_id ASC
                LIMIT 1
                """,
                (cause_id, *statuses, device_id, device_id),
            ).fetchone()
            if row is not None:
                return row
        return None

    def _find_lease_candidate_locked(self, cause_id: str, device_id: str) -> dict[str, Any] | None:
        unit = self._find_lease_unit_locked(cause_id, device_id)
        if unit is None:
            return None
        replica = self._conn.execute(
            """
            SELECT replica_id, slot
            FROM replicas
            WHERE work_unit_id = ? AND status = 'available'
            ORDER BY slot ASC
            LIMIT 1
            """,
            (unit["work_unit_id"],),
        ).fetchone()
        if replica is None:
            return None
        return {
            "replica_id": replica["replica_id"],
            "work_unit_id": unit["work_unit_id"],
            "slot": replica["slot"],
            "payload_json": unit["payload_json"],
            "cause_id": unit["cause_id"],
        }

    def ledger_records(self) -> list[dict[str, Any]]:
        if not self.ledger_path.exists():
            return []
        records = []
        for line in self.ledger_path.read_text(encoding="utf-8").splitlines():
            if line.strip():
                records.append(json.loads(line))
        return records

    def admin_summary(self, active_window_sec: int = 300) -> dict[str, Any]:
        now = time.time()
        cutoff = now - active_window_sec
        with self._lock:
            self._expire_leases(now)
            self._conn.commit()
            devices = self._conn.execute("SELECT COUNT(*) FROM volunteers").fetchone()[0]
            online = self._conn.execute(
                "SELECT COUNT(*) FROM volunteers WHERE last_seen >= ?", (cutoff,)
            ).fetchone()[0]
            live_leases = self._conn.execute(
                "SELECT COUNT(*) FROM replicas WHERE status = 'leased'"
            ).fetchone()[0]
            submitted = self._conn.execute(
                "SELECT COUNT(*) FROM replicas WHERE status = 'submitted'"
            ).fetchone()[0]
            verified = self._conn.execute(
                """
                SELECT COUNT(*) FROM work_units
                WHERE status = 'verified' AND IFNULL(archived, 0) = 0
                """
            ).fetchone()[0]
            mismatches = self._conn.execute(
                "SELECT COUNT(*) FROM quorum_events WHERE kind = 'quorum_mismatch'"
            ).fetchone()[0]
            causes = [
                row["cause_id"]
                for row in self._conn.execute(
                    """
                    SELECT DISTINCT cause_id FROM volunteers
                    WHERE cause_id IS NOT NULL AND cause_id != ''
                    UNION
                    SELECT DISTINCT cause_id FROM work_units
                    WHERE IFNULL(archived, 0) = 0
                    ORDER BY cause_id
                    """
                )
            ]
        return {
            "devices": devices,
            "online": online,
            "offline": max(0, devices - online),
            "live_leases": live_leases,
            "submitted": submitted,
            "verified": verified,
            "mismatches": mismatches,
            "causes": causes,
            "online_window_sec": active_window_sec,
            "generated_at": now,
        }

    def admin_list_clients(
        self,
        *,
        online: bool | None = None,
        cause_id: str = "",
        lane: str = "",
        page: int = 1,
        page_size: int = 50,
        active_window_sec: int = 300,
    ) -> dict[str, Any]:
        now = time.time()
        cutoff = now - active_window_sec
        page = max(1, int(page))
        page_size = min(100, max(1, int(page_size)))
        cause_id = (cause_id or "").strip()
        lane = (lane or "").strip().lower()
        with self._lock:
            self._expire_leases(now)
            self._conn.commit()
            rows = self._conn.execute(
                """
                SELECT device_id, contributor_id, cause_id, capabilities_json,
                       registered_at, last_seen, hostname, client_version,
                       client_commit, compute_lane, gpu_name
                FROM volunteers
                ORDER BY last_seen DESC, device_id ASC
                """
            ).fetchall()
            clients = [self._admin_client_row(row, now, cutoff) for row in rows]
        if online is True:
            clients = [row for row in clients if row["online"]]
        elif online is False:
            clients = [row for row in clients if not row["online"]]
        if cause_id:
            clients = [row for row in clients if row["cause_id"] == cause_id]
        if lane:
            clients = [row for row in clients if (row["lane"] or "unknown") == lane]
        total = len(clients)
        start = (page - 1) * page_size
        page_rows = clients[start : start + page_size]
        return {
            "page": page,
            "page_size": page_size,
            "total": total,
            "clients": page_rows,
            "summary": self.admin_summary(active_window_sec),
        }

    def admin_client_detail(
        self,
        device_id: str,
        *,
        result_limit: int = 25,
        event_limit: int = 50,
        active_window_sec: int = 300,
    ) -> dict[str, Any]:
        device_id = (device_id or "").strip()
        if not device_id:
            raise CoordinatorError(400, "device_id is required")
        now = time.time()
        cutoff = now - active_window_sec
        result_limit = min(100, max(1, int(result_limit)))
        event_limit = min(200, max(1, int(event_limit)))
        with self._lock:
            self._expire_leases(now)
            self._conn.commit()
            volunteer = self._conn.execute(
                """
                SELECT device_id, contributor_id, cause_id, capabilities_json,
                       registered_at, last_seen, hostname, client_version,
                       client_commit, compute_lane, gpu_name
                FROM volunteers WHERE device_id = ?
                """,
                (device_id,),
            ).fetchone()
            if volunteer is None:
                raise CoordinatorError(404, "unknown device")
            client = self._admin_client_row(volunteer, now, cutoff)
            leases = self._admin_live_leases_locked(device_id=device_id)
            results = self._conn.execute(
                """
                SELECT r.work_unit_id, r.slot, r.status, r.result_sha256, r.compute_lane,
                       r.compute_ms, r.submitted_at, u.cause_id, u.status AS unit_status,
                       u.verified_sha256, u.payload_json, IFNULL(u.archived, 0) AS archived
                FROM replicas r
                JOIN work_units u ON u.work_unit_id = r.work_unit_id
                WHERE r.device_id = ? AND r.status = 'submitted'
                ORDER BY r.submitted_at DESC, r.replica_id DESC
                LIMIT ?
                """,
                (device_id, result_limit),
            ).fetchall()
            unit_ids = {
                row["work_unit_id"]
                for row in self._conn.execute(
                    "SELECT DISTINCT work_unit_id FROM replicas WHERE device_id = ?",
                    (device_id,),
                )
            }
            for lease in leases:
                unit_ids.add(lease["work_unit_id"])
            events = []
            event_rows = self._conn.execute(
                """
                SELECT work_unit_id, kind, detail_json, created_at
                FROM quorum_events
                ORDER BY created_at DESC, event_id DESC
                LIMIT ?
                """,
                (max(event_limit * 20, 400),),
            ).fetchall()
            for row in event_rows:
                detail = _safe_json_object(row["detail_json"])
                if detail.get("device_id") == device_id:
                    unit_ids.add(row["work_unit_id"])
                devices = detail.get("devices")
                if isinstance(devices, list) and device_id in devices:
                    unit_ids.add(row["work_unit_id"])
            for row in event_rows:
                detail = _safe_json_object(row["detail_json"])
                if not _event_involves_device(row["kind"], detail, device_id, unit_ids):
                    continue
                events.append(
                    {
                        "work_unit_id": row["work_unit_id"],
                        "kind": row["kind"],
                        "created_at": row["created_at"],
                        "detail": _admin_event_detail(detail),
                    }
                )
                if len(events) >= event_limit:
                    break
        recent_results = []
        for row in results:
            payload = _safe_json_object(row["payload_json"])
            digest = row["result_sha256"]
            verified_sha = row["verified_sha256"]
            recent_results.append(
                {
                    "work_unit_id": row["work_unit_id"],
                    "cause_id": row["cause_id"],
                    "tier": record_tier(payload) if payload else None,
                    "slot": row["slot"],
                    "result_sha256": digest,
                    "compute_lane": row["compute_lane"] or "unknown",
                    "compute_ms": row["compute_ms"],
                    "submitted_at": row["submitted_at"],
                    "unit_status": row["unit_status"],
                    "archived": bool(row["archived"]),
                    "matched_verified": bool(
                        digest and verified_sha and digest == verified_sha
                    ),
                }
            )
        return {
            "client": client,
            "live_leases": leases,
            "recent_results": recent_results,
            "quorum_history": events,
        }

    def admin_live_leases(self, cause_id: str = "") -> dict[str, Any]:
        now = time.time()
        cause_id = (cause_id or "").strip()
        with self._lock:
            self._expire_leases(now)
            self._conn.commit()
            leases = self._admin_live_leases_locked(cause_id=cause_id)
        grouped: dict[str, list[dict[str, Any]]] = {}
        for lease in leases:
            grouped.setdefault(lease["cause_id"], []).append(lease)
        causes = [
            {"cause_id": key, "leases": grouped[key], "live_leases": len(grouped[key])}
            for key in sorted(grouped)
        ]
        return {
            "cause_id": cause_id or None,
            "live_leases": len(leases),
            "causes": causes,
            "generated_at": now,
        }

    def _admin_client_row(
        self, volunteer: sqlite3.Row, now: float, cutoff: float
    ) -> dict[str, Any]:
        device_id = volunteer["device_id"]
        last_seen = float(volunteer["last_seen"] or 0)
        lane_row = self._conn.execute(
            """
            SELECT compute_lane FROM replicas
            WHERE device_id = ? AND submitted_at IS NOT NULL
            ORDER BY submitted_at DESC, replica_id DESC
            LIMIT 1
            """,
            (device_id,),
        ).fetchone()
        stored_lane = _row_text(volunteer, "compute_lane")
        lane = stored_lane or (
            (lane_row["compute_lane"] if lane_row and lane_row["compute_lane"] else "") or "unknown"
        )
        hostname = _row_text(volunteer, "hostname")
        gpu_name = _row_text(volunteer, "gpu_name")
        version = (
            _row_text(volunteer, "client_commit")
            or _row_text(volunteer, "client_version")
            or "unknown"
        )
        current = self._conn.execute(
            """
            SELECT r.work_unit_id, r.slot, r.lease_expires_at, u.cause_id, u.payload_json
            FROM replicas r
            JOIN work_units u ON u.work_unit_id = r.work_unit_id
            WHERE r.device_id = ? AND r.status = 'leased'
            ORDER BY r.lease_expires_at DESC, r.replica_id DESC
            """,
            (device_id,),
        ).fetchall()
        current_unit = current[0] if current else None
        payload = _safe_json_object(current_unit["payload_json"]) if current_unit else {}
        submitted_count = self._conn.execute(
            "SELECT COUNT(*) FROM replicas WHERE device_id = ? AND status = 'submitted'",
            (device_id,),
        ).fetchone()[0]
        verified_count = self._conn.execute(
            """
            SELECT COUNT(*) FROM replicas r
            JOIN work_units u ON u.work_unit_id = r.work_unit_id
            WHERE r.device_id = ? AND r.status = 'submitted'
              AND u.status = 'verified'
              AND r.result_sha256 IS NOT NULL
              AND r.result_sha256 = u.verified_sha256
            """,
            (device_id,),
        ).fetchone()[0]
        mismatch_count = 0
        mismatch_rows = self._conn.execute(
            """
            SELECT e.detail_json
            FROM quorum_events e
            JOIN replicas r ON r.work_unit_id = e.work_unit_id
            WHERE e.kind = 'quorum_mismatch' AND r.device_id = ?
            """,
            (device_id,),
        ).fetchall()
        seen_mismatch: set[str] = set()
        for row in mismatch_rows:
            detail = _safe_json_object(row["detail_json"])
            devices = detail.get("devices") if isinstance(detail.get("devices"), list) else []
            key = row["detail_json"]
            if device_id in devices and key not in seen_mismatch:
                seen_mismatch.add(key)
                mismatch_count += 1
        return {
            "device_id": device_id,
            "contributor_id": volunteer["contributor_id"],
            "cause_id": volunteer["cause_id"],
            "lane": lane,
            "version": version,
            "commit": _row_text(volunteer, "client_commit") or version,
            "hostname": hostname,
            "gpu_name": gpu_name,
            "machine": _machine_label(hostname, lane, gpu_name),
            "registered_at": volunteer["registered_at"],
            "last_seen": last_seen,
            "online": last_seen >= cutoff,
            "current_work_unit_id": current_unit["work_unit_id"] if current_unit else None,
            "current_cause_id": current_unit["cause_id"] if current_unit else None,
            "current_tier": record_tier(payload) if current_unit else None,
            "current_lease_count": len(current),
            "current_lease_expires_at": current_unit["lease_expires_at"] if current_unit else None,
            "submitted_count": submitted_count,
            "verified_count": verified_count,
            "mismatch_count": mismatch_count,
            "generated_at": now,
        }

    def _admin_live_leases_locked(
        self, cause_id: str = "", device_id: str = ""
    ) -> list[dict[str, Any]]:
        clauses = ["r.status = 'leased'"]
        params: list[Any] = []
        if cause_id:
            clauses.append("u.cause_id = ?")
            params.append(cause_id)
        if device_id:
            clauses.append("r.device_id = ?")
            params.append(device_id)
        rows = self._conn.execute(
            f"""
            SELECT r.replica_id, r.work_unit_id, r.slot, r.device_id, r.contributor_id,
                   r.lease_expires_at, u.cause_id, u.payload_json
            FROM replicas r
            JOIN work_units u ON u.work_unit_id = r.work_unit_id
            WHERE {' AND '.join(clauses)}
            ORDER BY u.cause_id ASC, r.lease_expires_at ASC, r.work_unit_id ASC, r.slot ASC
            """,
            params,
        ).fetchall()
        leases = []
        for row in rows:
            payload = _safe_json_object(row["payload_json"])
            started_at = self._lease_started_at(
                row["work_unit_id"], row["device_id"], row["replica_id"]
            )
            leases.append(
                {
                    "device_id": row["device_id"],
                    "contributor_id": row["contributor_id"],
                    "work_unit_id": row["work_unit_id"],
                    "cause_id": row["cause_id"],
                    "tier": record_tier(payload) if payload else None,
                    "slot": row["slot"],
                    "started_at": started_at,
                    "expires_at": row["lease_expires_at"],
                }
            )
        return leases

    def _lease_started_at(
        self, work_unit_id: str, device_id: str | None, replica_id: int
    ) -> float | None:
        rows = self._conn.execute(
            """
            SELECT kind, detail_json, created_at
            FROM quorum_events
            WHERE work_unit_id = ? AND kind IN ('leased', 'lease_renewed')
            ORDER BY event_id DESC
            """,
            (work_unit_id,),
        ).fetchall()
        started = None
        for row in rows:
            detail = _safe_json_object(row["detail_json"])
            if device_id and detail.get("device_id") not in (None, device_id):
                continue
            if detail.get("replica_id") not in (None, replica_id) and row["kind"] == "lease_renewed":
                if detail.get("replica_id") != replica_id:
                    continue
            if row["kind"] == "leased":
                started = row["created_at"]
                break
        if started is not None:
            return started
        replica = self._conn.execute(
            "SELECT lease_expires_at FROM replicas WHERE replica_id = ?",
            (replica_id,),
        ).fetchone()
        if replica and replica["lease_expires_at"] is not None:
            return float(replica["lease_expires_at"]) - float(self.lease_ttl_sec)
        return None

    def _verified_result_exists_locked(self, work_unit_id: str) -> bool:
        row = self._conn.execute(
            "SELECT 1 FROM verified_results WHERE work_unit_id = ?",
            (work_unit_id,),
        ).fetchone()
        return row is not None

    def _store_replica_result_locked(
        self,
        replica_id: int,
        work_unit_id: str,
        result_sha256: str,
        result_bytes: bytes,
        now: float,
    ) -> None:
        payload = gzip.compress(result_bytes, compresslevel=6)
        self._conn.execute(
            """
            INSERT INTO replica_results (
                replica_id, work_unit_id, result_sha256, encoding, payload,
                uncompressed_bytes, uploaded_at
            ) VALUES (?, ?, ?, 'gzip', ?, ?, ?)
            ON CONFLICT(replica_id) DO UPDATE SET
                work_unit_id = excluded.work_unit_id,
                result_sha256 = excluded.result_sha256,
                encoding = excluded.encoding,
                payload = excluded.payload,
                uncompressed_bytes = excluded.uncompressed_bytes,
                uploaded_at = excluded.uploaded_at
            """,
            (
                replica_id,
                work_unit_id,
                result_sha256,
                payload,
                len(result_bytes),
                now,
            ),
        )

    def _store_verified_result_locked(
        self,
        work_unit_id: str,
        cause_id: str,
        result_sha256: str,
        result_bytes: bytes,
        now: float,
    ) -> None:
        payload = gzip.compress(result_bytes, compresslevel=6)
        self._conn.execute(
            """
            INSERT INTO verified_results (
                work_unit_id, cause_id, result_sha256, encoding, payload,
                uncompressed_bytes, stored_at
            ) VALUES (?, ?, ?, 'gzip', ?, ?, ?)
            ON CONFLICT(work_unit_id) DO UPDATE SET
                cause_id = excluded.cause_id,
                result_sha256 = excluded.result_sha256,
                encoding = excluded.encoding,
                payload = excluded.payload,
                uncompressed_bytes = excluded.uncompressed_bytes,
                stored_at = excluded.stored_at
            """,
            (
                work_unit_id,
                cause_id,
                result_sha256,
                payload,
                len(result_bytes),
                now,
            ),
        )

    def _promote_canonical_result_locked(
        self, work_unit_id: str, digest: str, now: float
    ) -> None:
        if self._verified_result_exists_locked(work_unit_id):
            self._conn.execute(
                "DELETE FROM replica_results WHERE work_unit_id = ?",
                (work_unit_id,),
            )
            return
        unit = self._conn.execute(
            "SELECT cause_id FROM work_units WHERE work_unit_id = ?",
            (work_unit_id,),
        ).fetchone()
        if unit is None:
            return
        row = self._conn.execute(
            """
            SELECT rr.payload, rr.encoding, rr.result_sha256, rr.uncompressed_bytes
            FROM replica_results rr
            JOIN replicas r ON r.replica_id = rr.replica_id
            WHERE rr.work_unit_id = ?
              AND rr.result_sha256 = ?
              AND r.status = 'submitted'
              AND r.result_sha256 = ?
            ORDER BY r.slot ASC, rr.uploaded_at ASC
            LIMIT 1
            """,
            (work_unit_id, digest, digest),
        ).fetchone()
        if row is not None:
            data = gzip.decompress(row["payload"]) if (row["encoding"] or "gzip") == "gzip" else row["payload"]
            if hashlib.sha256(data).hexdigest() == digest:
                self._store_verified_result_locked(
                    work_unit_id,
                    str(unit["cause_id"]),
                    digest,
                    data,
                    now,
                )
        self._conn.execute(
            "DELETE FROM replica_results WHERE work_unit_id = ?",
            (work_unit_id,),
        )

    def upload_verified_result(self, body: dict[str, Any], result_bytes: bytes) -> dict[str, Any]:
        work_unit_id = _require(body, "work_unit_id")
        result_sha256 = _require(body, "result_sha256").lower()
        if len(result_sha256) != 64 or any(c not in "0123456789abcdef" for c in result_sha256):
            raise CoordinatorError(400, "result_sha256 must be a 64-character hex digest")
        digest = hashlib.sha256(result_bytes).hexdigest()
        if digest != result_sha256:
            raise CoordinatorError(400, "uploaded result bytes do not match result_sha256")
        now = time.time()
        with self._lock:
            unit = self._conn.execute(
                """
                SELECT * FROM work_units
                WHERE work_unit_id = ? AND IFNULL(archived, 0) = 0
                """,
                (work_unit_id,),
            ).fetchone()
            if unit is None:
                raise CoordinatorError(404, "unknown work unit")
            if unit["status"] != "verified":
                raise CoordinatorError(409, "work unit is not verified")
            verified = str(unit["verified_sha256"] or "").lower()
            if not verified or verified != result_sha256:
                raise CoordinatorError(409, "result_sha256 does not match verified_sha256")
            if self._verified_result_exists_locked(work_unit_id):
                existing = self._conn.execute(
                    "SELECT result_sha256 FROM verified_results WHERE work_unit_id = ?",
                    (work_unit_id,),
                ).fetchone()
                if existing and existing["result_sha256"] == verified:
                    return {
                        "work_unit_id": work_unit_id,
                        "status": "verified",
                        "result_sha256": verified,
                        "result_stored": True,
                        "duplicate": True,
                    }
            self._store_verified_result_locked(
                work_unit_id,
                str(unit["cause_id"]),
                verified,
                result_bytes,
                now,
            )
            self._conn.execute(
                "DELETE FROM replica_results WHERE work_unit_id = ?",
                (work_unit_id,),
            )
            self._conn.commit()
        return {
            "work_unit_id": work_unit_id,
            "status": "verified",
            "result_sha256": verified,
            "result_stored": True,
            "duplicate": False,
        }

    def results_needed(self, work_unit_ids: list[str]) -> dict[str, Any]:
        ids = []
        seen: set[str] = set()
        for raw in work_unit_ids:
            work_unit_id = str(raw or "").strip()
            if not work_unit_id or work_unit_id in seen:
                continue
            seen.add(work_unit_id)
            ids.append(work_unit_id)
        needed = []
        with self._lock:
            for work_unit_id in ids:
                unit = self._conn.execute(
                    """
                    SELECT work_unit_id, verified_sha256, status
                    FROM work_units
                    WHERE work_unit_id = ? AND IFNULL(archived, 0) = 0
                    """,
                    (work_unit_id,),
                ).fetchone()
                if unit is None or unit["status"] != "verified":
                    continue
                if self._verified_result_exists_locked(work_unit_id):
                    continue
                digest = str(unit["verified_sha256"] or "")
                if not digest:
                    continue
                needed.append(
                    {
                        "work_unit_id": work_unit_id,
                        "verified_sha256": digest,
                    }
                )
        return {"needed": needed}

    def public_results_causes(self) -> dict[str, Any]:
        with self._lock:
            verified_rows = self._conn.execute(
                """
                SELECT cause_id, payload_json
                FROM work_units
                WHERE status = 'verified' AND IFNULL(archived, 0) = 0
                """
            ).fetchall()
            stored_rows = self._conn.execute(
                """
                SELECT u.cause_id, u.payload_json
                FROM verified_results r
                JOIN work_units u ON u.work_unit_id = r.work_unit_id
                WHERE u.status = 'verified' AND IFNULL(u.archived, 0) = 0
                """
            ).fetchall()
        causes: dict[str, dict[str, Any]] = {}

        def bucket(cause_id: str) -> dict[str, Any]:
            row = causes.get(cause_id)
            if row is None:
                row = {
                    "cause": cause_id,
                    "verified_units": 0,
                    "stored_results": 0,
                    "tiers": {},
                }
                causes[cause_id] = row
            return row

        def tier_bucket(cause_row: dict[str, Any], tier: int) -> dict[str, Any]:
            tiers = cause_row["tiers"]
            item = tiers.get(tier)
            if item is None:
                item = {"tier": tier, "verified_units": 0, "stored_results": 0}
                tiers[tier] = item
            return item

        for row in verified_rows:
            payload = _safe_json_object(row["payload_json"])
            cause_row = bucket(str(row["cause_id"]))
            cause_row["verified_units"] += 1
            tier_bucket(cause_row, record_tier(payload) or 1)["verified_units"] += 1
        for row in stored_rows:
            payload = _safe_json_object(row["payload_json"])
            cause_row = bucket(str(row["cause_id"]))
            cause_row["stored_results"] += 1
            tier_bucket(cause_row, record_tier(payload) or 1)["stored_results"] += 1
        packed = []
        stored_total = 0
        verified_total = 0
        for cause_id in sorted(causes):
            cause_row = causes[cause_id]
            stored_total += int(cause_row["stored_results"])
            verified_total += int(cause_row["verified_units"])
            packed.append(
                {
                    "cause": cause_id,
                    "verified_units": cause_row["verified_units"],
                    "stored_results": cause_row["stored_results"],
                    "tiers": [cause_row["tiers"][tier] for tier in sorted(cause_row["tiers"])],
                }
            )
        return {
            "causes": packed,
            "stored_results": stored_total,
            "verified_units": verified_total,
        }

    def _verified_at_locked(self, work_unit_id: str) -> float | None:
        row = self._conn.execute(
            """
            SELECT created_at FROM quorum_events
            WHERE work_unit_id = ? AND kind IN ('quorum_match', 'tiebreak_match')
            ORDER BY event_id DESC
            LIMIT 1
            """,
            (work_unit_id,),
        ).fetchone()
        if row is not None:
            return float(row["created_at"])
        stored = self._conn.execute(
            "SELECT stored_at FROM verified_results WHERE work_unit_id = ?",
            (work_unit_id,),
        ).fetchone()
        if stored is not None:
            return float(stored["stored_at"])
        return None

    def _agreement_locked(self, work_unit_id: str, digest: str) -> tuple[int, list[str]]:
        rows = self._conn.execute(
            """
            SELECT compute_lane FROM replicas
            WHERE work_unit_id = ? AND status = 'submitted' AND result_sha256 = ?
            ORDER BY slot ASC
            """,
            (work_unit_id, digest),
        ).fetchall()
        lanes = self._collect_lanes(rows)
        if not lanes:
            archived = self._conn.execute(
                """
                SELECT compute_lane FROM replicas
                WHERE (work_unit_id = ? OR work_unit_id LIKE ?)
                  AND status = 'submitted' AND result_sha256 = ?
                ORDER BY slot ASC
                """,
                (work_unit_id, f"archived:%:{work_unit_id}", digest),
            ).fetchall()
            lanes = self._collect_lanes(archived)
        if not lanes:
            lanes = self._ledger_lanes(work_unit_id, digest)
        if not lanes:
            lanes = ["unknown"]
        agreeing = len(rows)
        if agreeing == 0:
            agreeing = 2
        return agreeing, lanes

    def _collect_lanes(self, rows: list[sqlite3.Row]) -> list[str]:
        lanes: list[str] = []
        seen: set[str] = set()
        for row in rows:
            lane = str(row["compute_lane"] or "").strip()
            if not lane or lane == "unknown":
                continue
            if lane not in seen:
                seen.add(lane)
                lanes.append(lane)
        return lanes

    def _ledger_lanes(self, work_unit_id: str, digest: str) -> list[str]:
        if not self.ledger_path.exists():
            return []
        lanes: list[str] = []
        seen: set[str] = set()
        try:
            lines = self.ledger_path.read_text(encoding="utf-8").splitlines()
        except OSError:
            return []
        for line in lines:
            if not line.strip():
                continue
            try:
                record = json.loads(line)
            except json.JSONDecodeError:
                continue
            if not isinstance(record, dict):
                continue
            if str(record.get("work_unit_id") or "") != work_unit_id:
                continue
            if digest and str(record.get("result_sha256") or "") != digest:
                continue
            replicas = record.get("replicas") if isinstance(record.get("replicas"), list) else []
            for replica in replicas:
                if not isinstance(replica, dict):
                    continue
                lane = str(replica.get("compute_lane") or "").strip()
                if lane and lane != "unknown" and lane not in seen:
                    seen.add(lane)
                    lanes.append(lane)
        return lanes

    def repair_cross_tier_hash_collisions(self) -> dict[str, Any]:
        """Requeue verified units whose hash was copied from another tier.

        Epilepsy tier 1 and tier 2 reuse slice ids such as chb01/chb01_03.edf.
        Older carry-over keyed only by cause+slice, so one tier's verified hash
        was copied onto the other. Result documents include tier-specific slice
        labels, so identical hashes across tiers mean at least one unit is wrong.
        Only units that still lack a stored result are requeued.
        """
        now = time.time()
        requeued: list[str] = []
        with self._lock:
            rows = self._conn.execute(
                """
                SELECT work_unit_id, cause_id, payload_json, verified_sha256
                FROM work_units
                WHERE status = 'verified'
                  AND IFNULL(archived, 0) = 0
                  AND IFNULL(verified_sha256, '') != ''
                """
            ).fetchall()
            grouped: dict[tuple[str, str, str], list[sqlite3.Row]] = {}
            for row in rows:
                payload = _safe_json_object(row["payload_json"])
                slice_obj = payload.get("slice") if isinstance(payload.get("slice"), dict) else {}
                slice_id = str(payload.get("slice_id") or slice_obj.get("id") or "")
                digest = str(row["verified_sha256"] or "")
                if not slice_id or not digest:
                    continue
                grouped.setdefault((str(row["cause_id"]), slice_id, digest), []).append(row)
            for (_cause, _slice, _digest), members in grouped.items():
                tiers = set()
                for row in members:
                    payload = _safe_json_object(row["payload_json"])
                    tiers.add(str(record_tier(payload) or payload.get("tier") or 1))
                if len(tiers) < 2:
                    continue
                for row in members:
                    work_unit_id = str(row["work_unit_id"])
                    if self._verified_result_exists_locked(work_unit_id):
                        continue
                    self._requeue_missing_result_locked(work_unit_id, now)
                    requeued.append(work_unit_id)
            if requeued:
                self._invalidate_stats_cache()
                self._conn.commit()
        return {"requeued": requeued, "count": len(requeued)}

    def _requeue_missing_result_locked(self, work_unit_id: str, now: float) -> None:
        self._conn.execute(
            """
            UPDATE work_units
            SET status = 'open', verified_sha256 = NULL
            WHERE work_unit_id = ? AND status = 'verified'
            """,
            (work_unit_id,),
        )
        self._conn.execute(
            """
            UPDATE replicas
            SET status = 'available', device_id = NULL, contributor_id = NULL,
                result_sha256 = NULL, compute_lane = NULL, compute_ms = NULL,
                summary = NULL, submitted_at = NULL, lease_expires_at = NULL
            WHERE work_unit_id = ?
            """,
            (work_unit_id,),
        )
        self._conn.execute(
            "DELETE FROM replica_results WHERE work_unit_id = ?",
            (work_unit_id,),
        )
        self._event(
            work_unit_id,
            "result_missing_requeued",
            {"reason": "cross_tier_hash_collision"},
            now,
        )

    def public_result_record(
        self, work_unit_id: str, include_result: bool = True
    ) -> dict[str, Any]:
        work_unit_id = (work_unit_id or "").strip()
        if not work_unit_id:
            raise CoordinatorError(400, "work_unit_id is required")
        with self._lock:
            unit = self._conn.execute(
                """
                SELECT * FROM work_units
                WHERE work_unit_id = ? AND IFNULL(archived, 0) = 0
                """,
                (work_unit_id,),
            ).fetchone()
            if unit is None:
                raise CoordinatorError(404, "unknown work unit")
            stored = self._conn.execute(
                "SELECT * FROM verified_results WHERE work_unit_id = ?",
                (work_unit_id,),
            ).fetchone()
            if stored is None:
                raise CoordinatorError(404, "verified result is not stored yet")
            payload_bytes = (
                gzip.decompress(stored["payload"])
                if (stored["encoding"] or "gzip") == "gzip"
                else stored["payload"]
            )
            digest = str(unit["verified_sha256"] or stored["result_sha256"] or "")
            agreeing, lanes = self._agreement_locked(work_unit_id, digest)
            verified_at = self._verified_at_locked(work_unit_id)
            payload = _safe_json_object(unit["payload_json"])
            cause_id = str(unit["cause_id"])
        return {
            "work_unit_id": work_unit_id,
            "cause_id": cause_id,
            "payload": payload,
            "verified_sha256": digest,
            "verified_at": verified_at,
            "agreeing_devices": agreeing,
            "compute_lanes": lanes,
            "result_bytes": payload_bytes if include_result else None,
        }

    def public_results_page(
        self,
        *,
        cause_id: str = "",
        tier: int | None = None,
        dataset: str = "",
        limit: int = 50,
        cursor: str = "",
    ) -> dict[str, Any]:
        cause_id = (cause_id or "").strip()
        dataset = (dataset or "").strip()
        cursor = (cursor or "").strip()
        limit = min(200, max(1, int(limit)))
        clauses = [
            "u.status = 'verified'",
            "IFNULL(u.archived, 0) = 0",
        ]
        params: list[Any] = []
        if cause_id:
            clauses.append("u.cause_id = ?")
            params.append(cause_id)
        if tier is not None:
            clauses.append(f"{_sql_payload_tier('u')} = ?")
            params.append(int(tier))
        if dataset:
            clauses.append(
                """
                (
                    instr(lower(COALESCE(json_extract(u.payload_json, '$.slice.source'), '')), lower(?)) > 0
                    OR instr(lower(COALESCE(json_extract(u.payload_json, '$.dataset'), '')), lower(?)) > 0
                )
                """
            )
            params.extend([dataset, dataset])
        # Keep scanning in work_unit_id order until the page is full or no rows remain.
        # A fixed pre-filter window used to return an empty first page when matching
        # tiers started after the first LIMIT rows.
        batch_size = max(limit + 1, 50)
        packed: list[dict[str, Any]] = []
        scan_cursor = cursor
        with self._lock:
            while len(packed) < limit + 1:
                page_clauses = list(clauses)
                page_params = list(params)
                if scan_cursor:
                    page_clauses.append("u.work_unit_id > ?")
                    page_params.append(scan_cursor)
                rows = self._conn.execute(
                    f"""
                    SELECT u.work_unit_id, u.cause_id, u.payload_json, u.verified_sha256
                    FROM verified_results r
                    JOIN work_units u ON u.work_unit_id = r.work_unit_id
                    WHERE {' AND '.join(page_clauses)}
                    ORDER BY u.work_unit_id ASC
                    LIMIT ?
                    """,
                    (*page_params, batch_size),
                ).fetchall()
                if not rows:
                    break
                for row in rows:
                    scan_cursor = str(row["work_unit_id"])
                    payload = _safe_json_object(row["payload_json"])
                    if not _public_result_matches(payload, tier, dataset):
                        continue
                    digest = str(row["verified_sha256"] or "")
                    agreeing, lanes = self._agreement_locked(row["work_unit_id"], digest)
                    packed.append(
                        {
                            "work_unit_id": row["work_unit_id"],
                            "cause_id": row["cause_id"],
                            "payload": payload,
                            "verified_sha256": digest,
                            "verified_at": self._verified_at_locked(row["work_unit_id"]),
                            "agreeing_devices": agreeing,
                            "compute_lanes": lanes,
                        }
                    )
                    if len(packed) >= limit + 1:
                        break
                if len(rows) < batch_size:
                    break
        next_cursor = None
        if len(packed) > limit:
            packed = packed[:limit]
            next_cursor = packed[-1]["work_unit_id"]
        return {"results": packed, "next_cursor": next_cursor, "limit": limit}

    def submit_benchmark(self, body: dict[str, Any]) -> dict[str, Any]:
        device_id = _require(body, "device_id")
        if len(device_id) > 128:
            raise CoordinatorError(400, "device_id is too long")
        score = _require_score(body.get("score"), "score")
        cpu_score = _optional_score(body.get("cpuScore", body.get("cpu_score")))
        gpu_score = _optional_score(body.get("gpuScore", body.get("gpu_score")))
        gpu_skipped = bool(body.get("gpuSkipped") or body.get("gpu_skipped") or gpu_score is None)
        cpu_model = _hardware_class(body.get("cpuModel") or body.get("cpu_model"))
        gpu_model = _hardware_class(body.get("gpuModel") or body.get("gpu_model"))
        runner_version = _optional_text(body.get("runnerVersion") or body.get("runner_version"), 40)
        estimated = body.get("estimatedVerifiedSlicesPerHour")
        if estimated is None:
            estimated = body.get("estimated_verified_per_hour")
        estimated_value = None
        if estimated is not None and estimated != "":
            try:
                estimated_value = float(estimated)
            except (TypeError, ValueError) as exc:
                raise CoordinatorError(400, "estimatedVerifiedSlicesPerHour must be a number") from exc
            if estimated_value < 0 or estimated_value > 1_000_000:
                raise CoordinatorError(400, "estimatedVerifiedSlicesPerHour is out of range")
        now = time.time()
        with self._lock:
            self._conn.execute(
                """
                INSERT INTO device_benchmarks (
                    device_id, score, cpu_score, gpu_score, gpu_skipped,
                    cpu_model, gpu_model, runner_version,
                    estimated_verified_per_hour, submitted_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(device_id) DO UPDATE SET
                    score = excluded.score,
                    cpu_score = excluded.cpu_score,
                    gpu_score = excluded.gpu_score,
                    gpu_skipped = excluded.gpu_skipped,
                    cpu_model = excluded.cpu_model,
                    gpu_model = excluded.gpu_model,
                    runner_version = excluded.runner_version,
                    estimated_verified_per_hour = excluded.estimated_verified_per_hour,
                    submitted_at = excluded.submitted_at
                """,
                (
                    device_id,
                    score,
                    cpu_score,
                    gpu_score,
                    1 if gpu_skipped else 0,
                    cpu_model,
                    gpu_model,
                    runner_version,
                    estimated_value,
                    now,
                ),
            )
            self._conn.commit()
            sample_count = self._conn.execute(
                "SELECT COUNT(*) FROM device_benchmarks"
            ).fetchone()[0]
        return {
            "ok": True,
            "sampleCount": int(sample_count),
        }

    def benchmark_percentile(self, score: float, min_samples: int = 8) -> dict[str, Any]:
        with self._lock:
            total = int(
                self._conn.execute("SELECT COUNT(*) FROM device_benchmarks").fetchone()[0]
            )
            slower = int(
                self._conn.execute(
                    "SELECT COUNT(*) FROM device_benchmarks WHERE score < ?",
                    (score,),
                ).fetchone()[0]
            )
        if total < max(1, int(min_samples)):
            return {
                "enoughResults": False,
                "sampleCount": total,
                "fasterThanPercent": None,
                "message": (
                    "Not enough device tests yet to compare. "
                    "Check back after more computers have run the test."
                ),
            }
        percent = int(round(100.0 * slower / total))
        percent = max(0, min(100, percent))
        return {
            "enoughResults": True,
            "sampleCount": total,
            "fasterThanPercent": percent,
            "message": f"Faster than {percent}% of devices.",
        }


def _require_score(value: Any, name: str) -> float:
    try:
        score = float(value)
    except (TypeError, ValueError) as exc:
        raise CoordinatorError(400, f"{name} must be a number") from exc
    if score <= 0 or score > 1_000_000:
        raise CoordinatorError(400, f"{name} is out of range")
    return score


def _optional_score(value: Any) -> float | None:
    if value is None or value == "":
        return None
    return _require_score(value, "sub-score")


def _hardware_class(value: Any) -> str | None:
    text = _optional_text(value, 120)
    if text is None:
        return None
    lowered = text.lower()
    if any(token in lowered for token in ("device_id", "contributor", "hostname")):
        return None
    return "".join(ch for ch in text if ch.isprintable())


def _require(body: dict[str, Any], key: str) -> str:
    value = body.get(key)
    if value is None or str(value).strip() == "":
        raise CoordinatorError(400, f"{key} is required")
    return str(value).strip()


def _optional_text(value: Any, limit: int = 200) -> str | None:
    if value is None:
        return None
    text = str(value).strip()
    if not text:
        return None
    return text[:limit]


def _optional_identity(body: dict[str, Any], capabilities: dict[str, Any], key: str) -> str | None:
    return _optional_text(body.get(key)) or _optional_text(capabilities.get(key))


def _row_text(row: sqlite3.Row, key: str) -> str | None:
    try:
        value = row[key]
    except (IndexError, KeyError):
        return None
    return _optional_text(value)


def _machine_label(hostname: str | None, lane: str, gpu_name: str | None) -> str | None:
    compute = None
    if lane in ("local-cpu", "cpu"):
        compute = "CPU verifier"
    elif gpu_name:
        compute = gpu_name
    elif lane and lane != "unknown":
        compute = lane
    if hostname and compute:
        return f"{hostname} · {compute}"
    return hostname or compute


def _sql_payload_tier(alias: str = "") -> str:
    """SQLite expression matching coordinator.workloads.record_tier for stored payloads."""
    prefix = f"{alias}." if alias else ""
    payload = f"{prefix}payload_json"
    unit_id = (
        "COALESCE("
        f"NULLIF(json_extract({payload}, '$.unitId'), ''), "
        f"NULLIF(json_extract({payload}, '$.work_unit_id'), ''), "
        f"{prefix}work_unit_id)"
    )
    rest = f"substr({unit_id}, instr({unit_id}, '-t') + 2)"
    parsed = (
        "CASE "
        f"WHEN instr({unit_id}, '-t') > 0 THEN "
        "CASE "
        f"WHEN instr({rest}, '-') > 0 THEN substr({rest}, 1, instr({rest}, '-') - 1) "
        f"ELSE {rest} "
        "END "
        "END"
    )
    return (
        "COALESCE("
        f"CAST(NULLIF(json_extract({payload}, '$.slice.tier'), '') AS INTEGER), "
        f"CAST(NULLIF(json_extract({payload}, '$.tier'), '') AS INTEGER), "
        f"CAST({parsed} AS INTEGER), "
        "1)"
    )


_WORK_UNIT_TIER_SQL = _sql_payload_tier()


def _public_result_matches(
    payload: dict[str, Any],
    tier: int | None,
    dataset: str,
) -> bool:
    row_tier = record_tier(payload) or 1
    if tier is not None and row_tier != int(tier):
        return False
    labels_dataset = str(payload.get("dataset") or "")
    slice_obj = payload.get("slice") if isinstance(payload.get("slice"), dict) else {}
    source = str(slice_obj.get("source") or labels_dataset)
    if dataset and dataset.lower() not in source.lower() and dataset.lower() not in labels_dataset.lower():
        return False
    return True


def _safe_json_object(raw: str | None) -> dict[str, Any]:
    if not raw:
        return {}
    try:
        payload = json.loads(raw)
    except json.JSONDecodeError:
        return {}
    return payload if isinstance(payload, dict) else {}


def _admin_event_detail(detail: dict[str, Any]) -> dict[str, Any]:
    cleaned = {}
    for key, value in detail.items():
        lowered = str(key).lower()
        if "ip" == lowered or lowered.endswith("_ip") or "address" in lowered:
            continue
        cleaned[key] = value
    return cleaned


def _event_involves_device(
    kind: str, detail: dict[str, Any], device_id: str, unit_ids: set[str]
) -> bool:
    if detail.get("device_id") == device_id:
        return True
    devices = detail.get("devices")
    if isinstance(devices, list) and device_id in devices:
        return True
    # Match/verify events are unit-scoped; include them when this device worked the unit.
    if kind in ("quorum_match", "tiebreak_match", "quarantine", "bundle_superseded"):
        return True
    return False
