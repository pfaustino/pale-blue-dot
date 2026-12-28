"""Durable coordinator state: SQLite for leases, JSONL for the verified ledger."""

from __future__ import annotations

import json
import shutil
import sqlite3
import threading
import time
from pathlib import Path
from typing import Any

from coordinator.workloads import seed_units_from_project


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
        self._conn = sqlite3.connect(self.db_path, check_same_thread=False)
        self._conn.row_factory = sqlite3.Row
        self._conn.execute("PRAGMA journal_mode=WAL")
        self._conn.execute("PRAGMA foreign_keys=ON")
        self._init_schema()
        if units is None:
            units = seed_units_from_project(project) if project is not None else []
        self.catalog_expanding = False
        self.catalog_ready = True
        self.catalog_error = None
        self._carried_verified: dict[tuple[str, str], str] = {}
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
            row = self._conn.execute(
                """
                SELECT 1
                FROM replicas r
                JOIN work_units u ON u.work_unit_id = r.work_unit_id
                WHERE u.cause_id = ?
                  AND IFNULL(u.archived, 0) = 0
                  AND u.status IN ('open', 'leased', 'tiebreak')
                  AND r.status = 'available'
                  AND NOT EXISTS (
                    SELECT 1 FROM replicas other
                    WHERE other.work_unit_id = r.work_unit_id
                      AND other.device_id = ?
                      AND other.status IN ('leased', 'submitted')
                  )
                LIMIT 1
                """,
                (cause_id, device_id),
            ).fetchone()
        return row is not None

    def materialized_counts(self) -> dict[str, dict[int, int]]:
        with self._lock:
            rows = self._conn.execute(
                "SELECT cause_id, payload_json FROM work_units WHERE IFNULL(archived, 0) = 0"
            ).fetchall()
        counts: dict[str, dict[int, int]] = {}
        for row in rows:
            try:
                payload = json.loads(row["payload_json"])
            except json.JSONDecodeError:
                continue
            if not isinstance(payload, dict):
                continue
            tier = int(payload.get("tier") or 0)
            if tier <= 0:
                continue
            cause_counts = counts.setdefault(row["cause_id"], {})
            cause_counts[tier] = cause_counts.get(tier, 0) + 1
        return counts

    def add_units(self, units: list[dict[str, Any]]) -> int:
        with self._lock:
            before = self._conn.execute("SELECT COUNT(*) FROM work_units").fetchone()[0]
            self._seed_if_empty(units)
            after = self._conn.execute("SELECT COUNT(*) FROM work_units").fetchone()[0]
        return after - before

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
            self._conn = sqlite3.connect(self.db_path, check_same_thread=False)
            self._conn.row_factory = sqlite3.Row
            self._conn.execute("PRAGMA journal_mode=WAL")
            self._conn.execute("PRAGMA foreign_keys=ON")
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
        self._conn.execute(
            """
            CREATE TABLE IF NOT EXISTS coordinator_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            )
            """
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
        carried: dict[tuple[str, str], str] = {}
        if isinstance(payload, dict):
            for key, digest in payload.items():
                if not isinstance(key, str) or "\t" not in key:
                    continue
                cause_id, slice_id = key.split("\t", 1)
                if cause_id and slice_id and isinstance(digest, str) and digest:
                    carried[(cause_id, slice_id)] = digest
        self._carried_verified = carried

    def _save_carried_verified_locked(self) -> None:
        encoded = {
            f"{cause_id}\t{slice_id}": digest
            for (cause_id, slice_id), digest in self._carried_verified.items()
        }
        self._meta_set("carried_verified", json.dumps(encoded, sort_keys=True))

    def _verified_progress_locked(self) -> dict[tuple[str, str], str]:
        rows = self._conn.execute(
            """
            SELECT cause_id, payload_json, verified_sha256
            FROM work_units
            WHERE status = 'verified' AND IFNULL(verified_sha256, '') != ''
            """
        ).fetchall()
        carried: dict[tuple[str, str], str] = dict(self._carried_verified)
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
            if slice_id and digest and self._computation_unchanged(cause_id):
                carried[(cause_id, slice_id)] = digest
        return carried

    def _insert_unit(self, unit: dict[str, Any], now: float) -> None:
        payload = unit.get("payload") if isinstance(unit.get("payload"), dict) else {}
        slice_obj = payload.get("slice") if isinstance(payload.get("slice"), dict) else {}
        slice_id = str(payload.get("slice_id") or slice_obj.get("id") or "")
        cause_id = str(unit["cause_id"])
        carried_sha = ""
        if self._computation_unchanged(cause_id):
            carried_sha = self._carried_verified.get((cause_id, slice_id), "")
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
        existing = {
            row["work_unit_id"]
            for row in self._conn.execute(
                "SELECT work_unit_id FROM work_units WHERE IFNULL(archived, 0) = 0"
            ).fetchall()
        }
        added = 0
        for unit in units:
            if unit["work_unit_id"] in existing:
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
        now = time.time()
        with self._lock:
            existing = self._conn.execute(
                "SELECT cause_id FROM volunteers WHERE device_id = ?", (device_id,)
            ).fetchone()
            stay_cause = cause_id or (existing["cause_id"] if existing else None)
            self._conn.execute(
                """
                INSERT INTO volunteers (
                    device_id, contributor_id, cause_id, capabilities_json, registered_at, last_seen
                ) VALUES (?, ?, ?, ?, ?, ?)
                ON CONFLICT(device_id) DO UPDATE SET
                    contributor_id = excluded.contributor_id,
                    cause_id = COALESCE(excluded.cause_id, volunteers.cause_id),
                    capabilities_json = excluded.capabilities_json,
                    last_seen = excluded.last_seen
                """,
                (
                    device_id,
                    contributor_id,
                    stay_cause,
                    json.dumps(capabilities, sort_keys=True),
                    now,
                    now,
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

            # Prefer a unit that already has one submitted replica from another device.
            candidate = self._conn.execute(
                """
                SELECT r.replica_id, r.work_unit_id, r.slot, u.payload_json, u.cause_id
                FROM replicas r
                JOIN work_units u ON u.work_unit_id = r.work_unit_id
                WHERE u.cause_id = ?
                  AND IFNULL(u.archived, 0) = 0
                  AND u.status IN ('open', 'leased', 'tiebreak')
                  AND r.status = 'available'
                  AND NOT EXISTS (
                    SELECT 1 FROM replicas other
                    WHERE other.work_unit_id = r.work_unit_id
                      AND other.device_id = ?
                      AND other.status IN ('leased', 'submitted')
                  )
                ORDER BY (
                    SELECT COUNT(*) FROM replicas s
                    WHERE s.work_unit_id = r.work_unit_id
                      AND s.status IN ('leased', 'submitted')
                ) DESC, u.created_at ASC, r.work_unit_id ASC, r.slot ASC
                LIMIT 1
                """,
                (cause_id, device_id),
            ).fetchone()
            if candidate is None:
                self._conn.commit()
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
            payload = json.loads(candidate["payload_json"])
            return {
                "work_unit_id": candidate["work_unit_id"],
                "replica_slot": candidate["slot"],
                "cause_id": candidate["cause_id"],
                "device_id": device_id,
                "contributor_id": volunteer["contributor_id"],
                "lease_expires_at": expires,
                "lease_ttl_sec": self.lease_ttl_sec,
                "payload": payload,
                "bundle_sha256": self.bundle_sha256,
                "bundle_generation": self.generation,
            }

    def renew(self, body: dict[str, Any]) -> dict[str, Any]:
        work_unit_id = _require(body, "work_unit_id")
        device_id = _require(body, "device_id")
        now = time.time()
        with self._lock:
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
        submitted = [row for row in replicas if row["status"] == "submitted"]
        return {
            "work_unit_id": unit["work_unit_id"],
            "cause_id": unit["cause_id"],
            "status": unit["status"],
            "payload": json.loads(unit["payload_json"]) if unit["payload_json"] else {},
            "verified_sha256": unit["verified_sha256"],
            "bundle_sha256": unit["bundle_sha256"] or self.bundle_sha256,
            "bundle_generation": self.generation,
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

    def submit(self, body: dict[str, Any]) -> dict[str, Any]:
        work_unit_id = _require(body, "work_unit_id")
        device_id = _require(body, "device_id")
        contributor_id = _require(body, "contributor_id")
        result_sha256 = _require(body, "result_sha256").lower()
        if len(result_sha256) != 64 or any(c not in "0123456789abcdef" for c in result_sha256):
            raise CoordinatorError(400, "result_sha256 must be a 64-character hex digest")
        compute_lane = body.get("compute_lane") or "cpu"
        compute_ms = int(body.get("compute_ms") or 0)
        summary = body.get("summary") or ""
        now = time.time()
        with self._lock:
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
            self._conn.execute(
                "UPDATE volunteers SET last_seen = ? WHERE device_id = ?",
                (now, device_id),
            )
            outcome = self._evaluate_quorum(work_unit_id, now)
            self._conn.commit()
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
        return {
            "work_unit_id": work_unit_id,
            "status": "verified",
            "result_sha256": digest,
            "cause_id": unit["cause_id"],
        }

    def stats(self, active_window_sec: int = 300) -> dict[str, Any]:
        now = time.time()
        with self._lock:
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
        return {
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
        }

    def ledger_records(self) -> list[dict[str, Any]]:
        if not self.ledger_path.exists():
            return []
        records = []
        for line in self.ledger_path.read_text(encoding="utf-8").splitlines():
            if line.strip():
                records.append(json.loads(line))
        return records


def _require(body: dict[str, Any], key: str) -> str:
    value = body.get(key)
    if value is None or str(value).strip() == "":
        raise CoordinatorError(400, f"{key} is required")
    return str(value).strip()
