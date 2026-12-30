#!/usr/bin/env python3
"""Result upload, canonical storage, public download, and migration tests."""

from __future__ import annotations

import base64
import gzip
import hashlib
import json
import os
import sqlite3
import sys
import tempfile
import threading
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from coordinator.app import CoordinatorApp, serve  # noqa: E402
from coordinator.results import RESULT_MAX_BYTES, contains_pii, decode_result_upload  # noqa: E402
from coordinator.store import CoordinatorError, Store  # noqa: E402

try:
    from tests.test_coordinator import CoordinatorClient
except ImportError:
    from test_coordinator import CoordinatorClient


def result_bytes(label: str = "slice-ok") -> bytes:
    return json.dumps({"summary": label, "value": 7}, sort_keys=True, separators=(",", ":")).encode(
        "utf-8"
    )


def result_digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def gzip_b64(data: bytes) -> str:
    return base64.b64encode(gzip.compress(data)).decode("ascii")


class ResultStoreTests(unittest.TestCase):
    def setUp(self) -> None:
        os.environ["PBD_OFFLINE"] = "1"
        self.tmp = tempfile.TemporaryDirectory()
        self.app = CoordinatorApp(Path(self.tmp.name), lease_ttl_sec=30)
        self.server = serve("127.0.0.1", 0, self.app)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        host, port = self.server.server_address
        self.client = CoordinatorClient(f"http://{host}:{port}")

    def tearDown(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.app.close()
        self.tmp.cleanup()

    def register(self, device_id: str, contributor_id: str, cause_id: str) -> None:
        status, payload = self.client.request(
            "POST",
            "/api/boinc/register",
            {
                "device_id": device_id,
                "contributor_id": contributor_id,
                "cause_id": cause_id,
                "capabilities": {"cpu": True},
            },
        )
        self.assertEqual(status, 200, payload)

    def lease(self, device_id: str, cause_id: str) -> dict:
        status, payload = self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": device_id,
                "causeId": cause_id,
                "bundle_sha256": self.app.zip_sha256,
                "bundle_generation": self.app.store.generation,
            },
        )
        self.assertEqual(status, 200, payload)
        return payload

    def submit(
        self,
        lease: dict,
        digest: str,
        contributor_id: str,
        data: bytes | None = None,
        hostname: str | None = None,
    ):
        body = {
            "work_unit_id": lease["work_unit_id"],
            "device_id": lease["device_id"],
            "contributor_id": contributor_id,
            "result_sha256": digest,
            "compute_lane": "cpu",
            "compute_ms": 12,
            "summary": "ok",
            "bundle_sha256": self.app.zip_sha256,
            "bundle_generation": lease.get("bundle_generation", self.app.store.generation),
        }
        if data is not None:
            body["result_gzip_b64"] = gzip_b64(data)
            body["result_encoding"] = "gzip+base64"
        if hostname:
            body["hostname"] = hostname
        return self.client.request("POST", "/api/boinc/submit", body)

    def verify_pair(self, cause_id: str, data: bytes, upload: bool = True) -> str:
        self.register("dev-a", "contrib-a", cause_id)
        self.register("dev-b", "contrib-b", cause_id)
        lease_a = self.lease("dev-a", cause_id)
        lease_b = self.lease("dev-b", cause_id)
        digest = result_digest(data)
        status, first = self.submit(lease_a, digest, "contrib-a", data if upload else None)
        self.assertEqual(status, 200, first)
        status, second = self.submit(lease_b, digest, "contrib-b", data if upload else None)
        self.assertEqual(status, 200, second)
        self.assertEqual(second["status"], "verified")
        return lease_a["work_unit_id"]

    def test_upload_bytes_must_match_result_sha256(self) -> None:
        data = result_bytes()
        self.register("dev-a", "contrib-a", "lung-cancer")
        lease = self.lease("dev-a", "lung-cancer")
        status, payload = self.submit(lease, "ab" * 32, "contrib-a", data)
        self.assertEqual(status, 400, payload)
        self.assertIn("do not match", payload["error"])

    def test_oversize_result_is_rejected(self) -> None:
        data = b"x" * (RESULT_MAX_BYTES + 1)
        with self.assertRaises(CoordinatorError) as raised:
            decode_result_upload({"result_b64": base64.b64encode(data).decode("ascii")})
        self.assertEqual(raised.exception.status, 413)
        self.assertIn("exceeds", raised.exception.message)

    def test_old_hash_only_submit_still_verifies(self) -> None:
        data = result_bytes("legacy")
        work_unit_id = self.verify_pair("parkinsons", data, upload=False)
        status, unit = self.client.request("GET", f"/api/boinc/unit/{work_unit_id}")
        self.assertEqual(status, 200, unit)
        self.assertEqual(unit["status"], "verified")
        self.assertFalse(unit["result_stored"])
        status, missing = self.client.request("GET", f"/api/results/{work_unit_id}")
        self.assertEqual(status, 404, missing)

    def test_quorum_keeps_one_canonical_result(self) -> None:
        data = result_bytes("canonical")
        work_unit_id = self.verify_pair("alzheimers", data, upload=True)
        status, unit = self.client.request("GET", f"/api/boinc/unit/{work_unit_id}")
        self.assertTrue(unit["result_stored"])
        stored = self.app.store._conn.execute(
            "SELECT COUNT(*) FROM verified_results WHERE work_unit_id = ?",
            (work_unit_id,),
        ).fetchone()[0]
        leftover = self.app.store._conn.execute(
            "SELECT COUNT(*) FROM replica_results WHERE work_unit_id = ?",
            (work_unit_id,),
        ).fetchone()[0]
        self.assertEqual(stored, 1)
        self.assertEqual(leftover, 0)
        status, public = self.client.request("GET", f"/api/results/{work_unit_id}")
        self.assertEqual(status, 200, public)
        self.assertEqual(public["verified_sha256"], result_digest(data))
        self.assertEqual(public["result"]["summary"], "canonical")
        self.assertEqual(public["agreeing_devices"], 2)
        self.assertFalse(contains_pii(public))
        blob = json.dumps(public)
        self.assertNotIn("dev-a", blob)
        self.assertNotIn("contrib-a", blob)
        self.assertNotIn("hostname", blob)

    def test_late_backfill_upload_for_verified_unit(self) -> None:
        data = result_bytes("backfill")
        work_unit_id = self.verify_pair("epilepsy", data, upload=False)
        status, needed = self.client.request(
            "POST",
            "/api/boinc/results/needed",
            {"work_unit_ids": [work_unit_id, "missing-unit"]},
        )
        self.assertEqual(status, 200, needed)
        self.assertEqual(needed["needed"][0]["work_unit_id"], work_unit_id)
        status, uploaded = self.client.request(
            "POST",
            "/api/boinc/result",
            {
                "work_unit_id": work_unit_id,
                "result_sha256": result_digest(data),
                "result_gzip_b64": gzip_b64(data),
                "result_encoding": "gzip+base64",
            },
        )
        self.assertEqual(status, 200, uploaded)
        self.assertTrue(uploaded["result_stored"])
        status, again = self.client.request(
            "POST",
            "/api/boinc/result",
            {
                "work_unit_id": work_unit_id,
                "result_sha256": result_digest(data),
                "result_gzip_b64": gzip_b64(data),
            },
        )
        self.assertEqual(status, 200, again)
        self.assertTrue(again["duplicate"])
        status, public = self.client.request("GET", f"/api/results/{work_unit_id}")
        self.assertEqual(status, 200, public)
        self.assertEqual(public["result"]["summary"], "backfill")

    def test_late_upload_rejects_hash_mismatch(self) -> None:
        data = result_bytes("mismatch")
        work_unit_id = self.verify_pair("climate-oceans", data, upload=False)
        other = result_bytes("other")
        status, payload = self.client.request(
            "POST",
            "/api/boinc/result",
            {
                "work_unit_id": work_unit_id,
                "result_sha256": result_digest(other),
                "result_gzip_b64": gzip_b64(other),
            },
        )
        self.assertEqual(status, 409, payload)

    def test_public_pagination_csv_and_causes(self) -> None:
        first = result_bytes("page-a")
        second = result_bytes("page-b")
        id_a = self.verify_pair("lung-cancer", first, upload=True)
        self.register("dev-c", "contrib-c", "lung-cancer")
        self.register("dev-d", "contrib-d", "lung-cancer")
        lease_c = self.lease("dev-c", "lung-cancer")
        lease_d = self.lease("dev-d", "lung-cancer")
        digest = result_digest(second)
        self.submit(lease_c, digest, "contrib-c", second)
        status, verified = self.submit(lease_d, digest, "contrib-d", second)
        self.assertEqual(verified["status"], "verified")
        id_b = lease_c["work_unit_id"]

        status, causes = self.client.request("GET", "/api/results/causes")
        self.assertEqual(status, 200, causes)
        lung = next(row for row in causes["causes"] if row["cause"] == "lung-cancer")
        self.assertGreaterEqual(lung["stored_results"], 2)
        self.assertFalse(contains_pii(causes))

        status, page = self.client.request("GET", "/api/results?cause=lung-cancer&limit=1")
        self.assertEqual(status, 200, page)
        self.assertEqual(len(page["results"]), 1)
        self.assertTrue(page["next_cursor"])
        self.assertIn("result_url", page["results"][0])
        self.assertNotIn("result", page["results"][0])
        self.assertFalse(contains_pii(page))
        status, page2 = self.client.request(
            "GET",
            f"/api/results?cause=lung-cancer&limit=1&cursor={page['next_cursor']}",
        )
        self.assertEqual(status, 200, page2)
        ids = {page["results"][0]["work_unit_id"], page2["results"][0]["work_unit_id"]}
        self.assertEqual(ids, {id_a, id_b})

        status, csv_body = self.client.request(
            "GET", "/api/results/export?cause=lung-cancer&format=csv"
        )
        self.assertEqual(status, 200)
        text = csv_body.decode("utf-8") if isinstance(csv_body, bytes) else str(csv_body)
        self.assertIn("work_unit_id,cause,tier,dataset,study_title,license", text)
        self.assertIn(id_a, text)
        self.assertNotIn("dev-a", text)
        self.assertNotIn("contrib-a", text)

        import urllib.request

        with urllib.request.urlopen(
            self.client.base + "/api/results/export?cause=lung-cancer&format=ndjson",
            timeout=10,
        ) as resp:
            self.assertEqual(resp.status, 200)
            ndjson = resp.read().decode("utf-8")
        lines = [json.loads(line) for line in ndjson.splitlines() if line.strip()]
        self.assertGreaterEqual(len(lines), 2)
        self.assertIn("result", lines[0])
        self.assertFalse(contains_pii(lines))

        status, html = self.client.request("GET", "/results")
        self.assertEqual(status, 200)
        html_text = html.decode("utf-8") if isinstance(html, bytes) else str(html)
        self.assertIn("Verified research results", html_text)
        self.assertIn("Post a Research Job", html_text)

    def test_migration_adds_result_tables_to_existing_database(self) -> None:
        db_path = Path(self.tmp.name) / "coordinator.sqlite"
        self.app.store.close()
        conn = sqlite3.connect(db_path)
        try:
            conn.execute("DROP TABLE IF EXISTS replica_results")
            conn.execute("DROP TABLE IF EXISTS verified_results")
            conn.execute(
                """
                INSERT INTO volunteers (
                    device_id, contributor_id, cause_id, capabilities_json, registered_at, last_seen
                ) VALUES ('dev-legacy', 'contrib-legacy', 'epilepsy', '{}', 1, 1)
                """
            )
            conn.commit()
        finally:
            conn.close()
        migrated = Store(Path(self.tmp.name), lease_ttl_sec=2, units=[])
        try:
            tables = {
                row[0]
                for row in migrated._conn.execute(
                    "SELECT name FROM sqlite_master WHERE type = 'table'"
                )
            }
            self.assertIn("replica_results", tables)
            self.assertIn("verified_results", tables)
            volunteer = migrated._conn.execute(
                "SELECT contributor_id FROM volunteers WHERE device_id = 'dev-legacy'"
            ).fetchone()
            self.assertEqual(volunteer["contributor_id"], "contrib-legacy")
            again = Store(Path(self.tmp.name), lease_ttl_sec=2, units=[])
            again.close()
        finally:
            migrated.close()
            self.app.store = Store(Path(self.tmp.name), lease_ttl_sec=2, units=[])

    def test_cross_tier_hash_collision_requeues_units_without_stored_results(self) -> None:
        data = result_bytes("tier-two")
        stored_id = self.verify_pair("epilepsy", data, upload=True)
        digest = result_digest(data)
        missing_id = "epilepsy-t1-collision"
        now = 1.0
        self.app.store._conn.execute(
            """
            INSERT INTO work_units (
                work_unit_id, cause_id, payload_json, status, created_at,
                bundle_sha256, archived, verified_sha256
            ) VALUES (?, 'epilepsy', ?, 'verified', ?, ?, 0, ?)
            """,
            (
                missing_id,
                json.dumps(
                    {
                        "tier": 1,
                        "slice_id": "shared-slice",
                        "slice": {"id": "shared-slice", "tier": 1},
                    }
                ),
                now,
                self.app.zip_sha256,
                digest,
            ),
        )
        stored_payload = json.loads(
            self.app.store._conn.execute(
                "SELECT payload_json FROM work_units WHERE work_unit_id = ?",
                (stored_id,),
            ).fetchone()[0]
        )
        slice_id = stored_payload.get("slice_id") or stored_payload.get("slice", {}).get("id")
        self.app.store._conn.execute(
            "UPDATE work_units SET payload_json = ? WHERE work_unit_id = ?",
            (
                json.dumps(
                    {
                        **stored_payload,
                        "tier": 2,
                        "slice_id": "shared-slice",
                        "slice": {**(stored_payload.get("slice") or {}), "id": "shared-slice", "tier": 2},
                    }
                ),
                stored_id,
            ),
        )
        self.app.store._conn.commit()
        repaired = self.app.store.repair_cross_tier_hash_collisions()
        self.assertIn(missing_id, repaired["requeued"])
        self.assertNotIn(stored_id, repaired["requeued"])
        status, unit = self.client.request("GET", f"/api/boinc/unit/{missing_id}")
        self.assertEqual(status, 200, unit)
        self.assertEqual(unit["status"], "open")
        status, kept = self.client.request("GET", f"/api/results/{stored_id}")
        self.assertEqual(status, 200, kept)
        self.assertEqual(slice_id, stored_payload.get("slice_id") or stored_payload.get("slice", {}).get("id"))

    def test_backfilled_rows_recover_compute_lanes_from_ledger(self) -> None:
        data = result_bytes("lanes")
        work_unit_id = self.verify_pair("parkinsons", data, upload=False)
        status, uploaded = self.client.request(
            "POST",
            "/api/boinc/result",
            {
                "work_unit_id": work_unit_id,
                "result_sha256": result_digest(data),
                "result_gzip_b64": gzip_b64(data),
            },
        )
        self.assertEqual(status, 200, uploaded)
        self.app.store._conn.execute(
            "UPDATE replicas SET compute_lane = NULL WHERE work_unit_id = ?",
            (work_unit_id,),
        )
        self.app.store._conn.commit()
        status, public = self.client.request("GET", f"/api/results/{work_unit_id}")
        self.assertEqual(status, 200, public)
        self.assertEqual(public["compute_lanes"], ["cpu"])
        self.assertNotIn("unknown", public["compute_lanes"])
        self.assertFalse(contains_pii(public))

    def test_result_upload_rate_limit_returns_429(self) -> None:
        from coordinator.results import RateLimiter

        self.app.result_upload_limiter = RateLimiter(1)
        data = result_bytes("limit-a")
        work_unit_id = self.verify_pair("climate-oceans", data, upload=False)
        body = {
            "work_unit_id": work_unit_id,
            "result_sha256": result_digest(data),
            "result_gzip_b64": gzip_b64(data),
        }
        status, first = self.client.request("POST", "/api/boinc/result", body)
        self.assertEqual(status, 200, first)
        other = result_bytes("limit-b")
        other_id = None
        self.register("dev-c", "contrib-c", "climate-oceans")
        self.register("dev-d", "contrib-d", "climate-oceans")
        lease_c = self.lease("dev-c", "climate-oceans")
        lease_d = self.lease("dev-d", "climate-oceans")
        digest = result_digest(other)
        self.submit(lease_c, digest, "contrib-c")
        self.submit(lease_d, digest, "contrib-d")
        other_id = lease_c["work_unit_id"]
        status, limited = self.client.request(
            "POST",
            "/api/boinc/result",
            {
                "work_unit_id": other_id,
                "result_sha256": digest,
                "result_gzip_b64": gzip_b64(other),
            },
        )
        self.assertEqual(status, 429, limited)


if __name__ == "__main__":
    unittest.main()
