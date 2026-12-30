#!/usr/bin/env python3
"""Admin dashboard API, auth, and public-endpoint isolation tests."""

from __future__ import annotations

import json
import os
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from coordinator.app import CoordinatorApp, serve  # noqa: E402
from coordinator.store import Store  # noqa: E402

DUMMY_A = "aa" * 32
DUMMY_B = "bb" * 32
ADMIN_TOKEN = "test-admin-token-value"


class AdminClient:
    def __init__(self, base: str):
        self.base = base.rstrip("/")

    def request(
        self,
        method: str,
        path: str,
        body: dict | None = None,
        token: str | None = None,
        headers: dict | None = None,
    ):
        data = None if body is None else json.dumps(body).encode("utf-8")
        req_headers = dict(headers or {})
        if body is not None:
            req_headers["Content-Type"] = "application/json"
        if token is not None:
            req_headers["Authorization"] = f"Bearer {token}"
        req = urllib.request.Request(
            self.base + path,
            data=data,
            method=method,
            headers=req_headers,
        )
        try:
            with urllib.request.urlopen(req, timeout=10) as resp:
                raw = resp.read()
                return resp.status, raw, dict(resp.headers)
        except urllib.error.HTTPError as exc:
            return exc.code, exc.read(), dict(exc.headers)

    def json(self, method: str, path: str, body: dict | None = None, token: str | None = None):
        status, raw, headers = self.request(method, path, body=body, token=token)
        try:
            payload = json.loads(raw.decode("utf-8"))
        except json.JSONDecodeError:
            payload = {"error": raw.decode("utf-8", errors="replace")}
        return status, payload, headers


class AdminDashboardTests(unittest.TestCase):
    def setUp(self) -> None:
        os.environ["PBD_OFFLINE"] = "1"
        os.environ["PBD_ADMIN_TOKEN"] = ADMIN_TOKEN
        self.tmp = tempfile.TemporaryDirectory()
        self.app = CoordinatorApp(Path(self.tmp.name), lease_ttl_sec=2)
        self.server = serve("127.0.0.1", 0, self.app)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        host, port = self.server.server_address
        self.client = AdminClient(f"http://{host}:{port}")

    def tearDown(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.app.close()
        self.tmp.cleanup()
        os.environ.pop("PBD_ADMIN_TOKEN", None)

    def register(self, device_id: str, contributor_id: str, cause_id: str) -> None:
        status, payload, _headers = self.client.json(
            "POST",
            "/api/boinc/register",
            {
                "device_id": device_id,
                "contributor_id": contributor_id,
                "cause_id": cause_id,
                "capabilities": {"cpu": True, "gpu": False},
            },
        )
        self.assertEqual(status, 200, payload)

    def lease(self, device_id: str, cause_id: str) -> dict:
        status, payload, _headers = self.client.json(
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

    def submit(self, lease: dict, digest: str, contributor_id: str, lane: str = "cpu") -> dict:
        status, payload, _headers = self.client.json(
            "POST",
            "/api/boinc/submit",
            {
                "work_unit_id": lease["work_unit_id"],
                "device_id": lease["device_id"],
                "contributor_id": contributor_id,
                "result_sha256": digest,
                "compute_lane": lane,
                "compute_ms": 12,
                "summary": f"digest={digest}",
                "bundle_sha256": self.app.zip_sha256,
                "bundle_generation": lease.get("bundle_generation", self.app.store.generation),
            },
        )
        self.assertEqual(status, 200, payload)
        return payload

    def admin(self, path: str, token: str | None = ADMIN_TOKEN):
        return self.client.json("GET", path, token=token)

    def test_admin_page_is_served_without_token_and_escapes_in_script(self) -> None:
        status, raw, headers = self.client.request("GET", "/admin")
        self.assertEqual(status, 200)
        html = raw.decode("utf-8")
        self.assertIn("Coordinator admin", html)
        self.assertIn("devices", html.lower())
        self.assertIn("Machine", html)
        self.assertNotIn("Cruncher", html)
        self.assertNotIn("localStorage", html)
        self.assertNotIn(ADMIN_TOKEN, html)
        self.assertIn("textContent", html)
        self.assertIsNone(headers.get("Access-Control-Allow-Origin"))
        self.assertEqual(headers.get("Cache-Control"), "no-store")

    def test_admin_api_requires_bearer_token(self) -> None:
        status, payload, headers = self.admin("/admin/api/clients", token=None)
        self.assertEqual(status, 401, payload)
        self.assertEqual(payload["error"], "unauthorized")
        self.assertIsNone(headers.get("Access-Control-Allow-Origin"))
        self.assertEqual(headers.get("Cache-Control"), "no-store")

        status, payload, _headers = self.admin("/admin/api/clients", token="wrong-token")
        self.assertEqual(status, 401, payload)

        status, payload, headers = self.admin("/admin/api/clients")
        self.assertEqual(status, 200, payload)
        self.assertIn("clients", payload)
        self.assertIsNone(headers.get("Access-Control-Allow-Origin"))
        self.assertEqual(headers.get("Cache-Control"), "no-store")

    def test_unset_admin_token_fails_closed(self) -> None:
        os.environ.pop("PBD_ADMIN_TOKEN", None)
        status, payload, headers = self.admin("/admin/api/clients", token=ADMIN_TOKEN)
        self.assertEqual(status, 503, payload)
        self.assertIn("not configured", payload["error"])
        self.assertIsNone(headers.get("Access-Control-Allow-Origin"))
        status, page, _headers = self.client.request("GET", "/admin")
        self.assertEqual(status, 200)
        self.assertIn(b"Admin token", page)

    def test_failed_admin_auth_is_rate_limited(self) -> None:
        for _ in range(10):
            status, payload, _headers = self.admin("/admin/api/leases", token="nope")
            self.assertEqual(status, 401, payload)
        status, payload, headers = self.admin("/admin/api/leases", token="nope")
        self.assertEqual(status, 429, payload)
        self.assertTrue(headers.get("Retry-After"))
        status, payload, _headers = self.admin("/admin/api/leases")
        self.assertEqual(status, 429, payload)

    def test_online_and_offline_follow_last_seen_window(self) -> None:
        self.register("dev-online", "contrib-online", "lung-cancer")
        self.register("dev-offline", "contrib-offline", "lung-cancer")
        with self.app.store._lock:
            self.app.store._conn.execute(
                "UPDATE volunteers SET last_seen = ? WHERE device_id = ?",
                (time.time() - 400, "dev-offline"),
            )
            self.app.store._conn.commit()

        status, payload, _headers = self.admin("/admin/api/clients")
        self.assertEqual(status, 200, payload)
        by_id = {row["device_id"]: row for row in payload["clients"]}
        self.assertTrue(by_id["dev-online"]["online"])
        self.assertFalse(by_id["dev-offline"]["online"])
        self.assertEqual(by_id["dev-online"]["version"], "unknown")
        self.assertIsNone(by_id["dev-online"]["hostname"])
        self.assertGreaterEqual(payload["summary"]["online"], 1)
        self.assertGreaterEqual(payload["summary"]["offline"], 1)

        status, online_only, _headers = self.admin("/admin/api/clients?online=1")
        self.assertEqual(status, 200, online_only)
        self.assertEqual({row["device_id"] for row in online_only["clients"]}, {"dev-online"})
        status, offline_only, _headers = self.admin("/admin/api/clients?online=0")
        self.assertEqual({row["device_id"] for row in offline_only["clients"]}, {"dev-offline"})

    def test_renew_extends_live_lease_and_expiry_drops_it(self) -> None:
        self.register("dev-a", "contrib-a", "parkinsons")
        lease = self.lease("dev-a", "parkinsons")
        status, payload, _headers = self.admin("/admin/api/leases?cause=parkinsons")
        self.assertEqual(status, 200, payload)
        self.assertEqual(payload["live_leases"], 1)
        first = payload["causes"][0]["leases"][0]
        self.assertEqual(first["device_id"], "dev-a")
        self.assertEqual(first["work_unit_id"], lease["work_unit_id"])
        self.assertIsNotNone(first["started_at"])
        self.assertGreater(first["expires_at"], first["started_at"])

        time.sleep(0.4)
        status, renewed, _headers = self.client.json(
            "POST",
            "/api/boinc/renew",
            {"work_unit_id": lease["work_unit_id"], "device_id": "dev-a"},
        )
        self.assertEqual(status, 200, renewed)
        status, payload, _headers = self.admin("/admin/api/leases")
        live = payload["causes"][0]["leases"][0]
        self.assertGreater(live["expires_at"], first["expires_at"])
        self.assertAlmostEqual(live["started_at"], first["started_at"], places=3)

        status, clients, _headers = self.admin("/admin/api/clients")
        row = next(item for item in clients["clients"] if item["device_id"] == "dev-a")
        self.assertEqual(row["current_work_unit_id"], lease["work_unit_id"])
        self.assertEqual(row["current_cause_id"], "parkinsons")
        self.assertIsNotNone(row["current_tier"])

        time.sleep(2.2)
        status, expired, _headers = self.admin("/admin/api/leases?cause=parkinsons")
        self.assertEqual(status, 200, expired)
        self.assertEqual(expired["live_leases"], 0)
        status, clients, _headers = self.admin("/admin/api/clients")
        row = next(item for item in clients["clients"] if item["device_id"] == "dev-a")
        self.assertIsNone(row["current_work_unit_id"])

        status, detail, _headers = self.admin("/admin/api/clients/dev-a")
        self.assertEqual(status, 200, detail)
        kinds = {event["kind"] for event in detail["quorum_history"]}
        self.assertIn("leased", kinds)
        self.assertIn("lease_renewed", kinds)
        self.assertIn("lease_expired", kinds)

    def test_submit_drops_lease_from_admin_views(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        lease = self.lease("dev-a", "lung-cancer")
        status, live, _headers = self.admin("/admin/api/leases")
        self.assertEqual(status, 200, live)
        self.assertEqual(live["live_leases"], 1)
        status, clients, _headers = self.admin("/admin/api/clients")
        row = next(item for item in clients["clients"] if item["device_id"] == "dev-a")
        self.assertEqual(row["current_lease_count"], 1)
        self.submit(lease, DUMMY_A, "contrib-a")
        status, live, _headers = self.admin("/admin/api/leases")
        self.assertEqual(status, 200, live)
        self.assertEqual(live["live_leases"], 0)
        status, clients, _headers = self.admin("/admin/api/clients")
        row = next(item for item in clients["clients"] if item["device_id"] == "dev-a")
        self.assertEqual(row["current_lease_count"], 0)
        self.assertIsNone(row["current_work_unit_id"])
        status, detail, _headers = self.admin("/admin/api/clients/dev-a")
        self.assertEqual(status, 200, detail)
        self.assertEqual(detail["live_leases"], [])
        replica = self.app.store._conn.execute(
            """
            SELECT status, lease_expires_at FROM replicas
            WHERE work_unit_id = ? AND device_id = 'dev-a'
            """,
            (lease["work_unit_id"],),
        ).fetchone()
        self.assertEqual(replica["status"], "submitted")
        self.assertIsNone(replica["lease_expires_at"])

    def test_matches_and_mismatches_appear_on_device_rows(self) -> None:
        self.register("dev-a", "contrib-a", "alzheimers")
        self.register("dev-b", "contrib-b", "alzheimers")
        self.register("dev-c", "contrib-c", "epilepsy")
        self.register("dev-d", "contrib-d", "epilepsy")
        lease_a = self.lease("dev-a", "alzheimers")
        lease_b = self.lease("dev-b", "alzheimers")
        self.submit(lease_a, DUMMY_A, "contrib-a", lane="cpu")
        matched = self.submit(lease_b, DUMMY_A, "contrib-b", lane="gpu")
        self.assertEqual(matched["status"], "verified")

        lease_c = self.lease("dev-c", "epilepsy")
        lease_d = self.lease("dev-d", "epilepsy")
        self.submit(lease_c, DUMMY_A, "contrib-c")
        mismatched = self.submit(lease_d, DUMMY_B, "contrib-d")
        self.assertEqual(mismatched["status"], "tiebreak")

        status, payload, _headers = self.admin("/admin/api/clients")
        self.assertEqual(status, 200, payload)
        by_id = {row["device_id"]: row for row in payload["clients"]}
        self.assertEqual(by_id["dev-a"]["submitted_count"], 1)
        self.assertEqual(by_id["dev-a"]["verified_count"], 1)
        self.assertEqual(by_id["dev-a"]["mismatch_count"], 0)
        self.assertEqual(by_id["dev-a"]["lane"], "cpu")
        self.assertEqual(by_id["dev-b"]["lane"], "gpu")
        self.assertEqual(by_id["dev-c"]["mismatch_count"], 1)
        self.assertEqual(by_id["dev-d"]["mismatch_count"], 1)
        self.assertGreaterEqual(payload["summary"]["mismatches"], 1)
        self.assertGreaterEqual(payload["summary"]["verified"], 1)

        status, gpu_only, _headers = self.admin("/admin/api/clients?lane=gpu")
        self.assertEqual({row["device_id"] for row in gpu_only["clients"]}, {"dev-b"})
        status, cause_only, _headers = self.admin("/admin/api/clients?cause=epilepsy")
        self.assertEqual({row["device_id"] for row in cause_only["clients"]}, {"dev-c", "dev-d"})

        status, detail, _headers = self.admin("/admin/api/clients/dev-c")
        self.assertEqual(status, 200, detail)
        self.assertEqual(detail["recent_results"][0]["work_unit_id"], lease_c["work_unit_id"])
        kinds = {event["kind"] for event in detail["quorum_history"]}
        self.assertIn("quorum_mismatch", kinds)
        encoded = json.dumps(detail)
        self.assertNotIn("127.0.0.1", encoded)
        self.assertNotRegex(encoded, r"\b\d{1,3}(?:\.\d{1,3}){3}\b")

        status, matched_detail, _headers = self.admin("/admin/api/clients/dev-a")
        kinds = {event["kind"] for event in matched_detail["quorum_history"]}
        self.assertIn("quorum_match", kinds)
        self.assertTrue(matched_detail["recent_results"][0]["matched_verified"])

    def test_clients_are_paginated(self) -> None:
        for index in range(5):
            self.register(f"dev-{index}", f"contrib-{index}", "clean-energy")
        status, page1, _headers = self.admin("/admin/api/clients?page=1&page_size=2")
        self.assertEqual(status, 200, page1)
        self.assertEqual(page1["page"], 1)
        self.assertEqual(page1["page_size"], 2)
        self.assertEqual(page1["total"], 5)
        self.assertEqual(len(page1["clients"]), 2)
        status, page2, _headers = self.admin("/admin/api/clients?page=2&page_size=2")
        self.assertEqual(len(page2["clients"]), 2)
        status, page3, _headers = self.admin("/admin/api/clients?page=3&page_size=2")
        self.assertEqual(len(page3["clients"]), 1)
        ids = [row["device_id"] for row in page1["clients"] + page2["clients"] + page3["clients"]]
        self.assertEqual(len(ids), len(set(ids)))

    def test_public_endpoints_are_unchanged(self) -> None:
        status, health, headers = self.client.json("GET", "/health")
        self.assertEqual(status, 200, health)
        self.assertTrue(health["ok"])
        self.assertEqual(headers.get("Access-Control-Allow-Origin"), "*")

        status, missing, headers = self.client.json("GET", "/")
        self.assertEqual(status, 404, missing)
        self.assertEqual(missing["error"], "not found")
        self.assertEqual(headers.get("Access-Control-Allow-Origin"), "*")

        self.register("dev-public", "contrib-public", "lung-cancer")
        lease = self.lease("dev-public", "lung-cancer")
        status, stats, headers = self.client.json("GET", "/api/boinc/stats")
        self.assertEqual(status, 200, stats)
        self.assertEqual(headers.get("Access-Control-Allow-Origin"), "*")
        for key in (
            "active_volunteers",
            "registered_volunteers",
            "verified_work_units",
            "quorum_matches",
            "quorum_mismatches",
            "causes",
            "recent_verified",
        ):
            self.assertIn(key, stats)
        self.assertGreaterEqual(stats["registered_volunteers"], 1)
        status, unit, _headers = self.client.json("GET", f"/api/boinc/unit/{lease['work_unit_id']}")
        self.assertEqual(status, 200, unit)
        self.assertEqual(unit["work_unit_id"], lease["work_unit_id"])
        self.assertIn("replicas", unit)

        status, raw, headers = self.client.request("OPTIONS", "/api/boinc/stats")
        self.assertEqual(status, 204)
        self.assertEqual(headers.get("Access-Control-Allow-Origin"), "*")
        status, _raw, headers = self.client.request("OPTIONS", "/admin/api/clients")
        self.assertEqual(status, 204)
        self.assertIsNone(headers.get("Access-Control-Allow-Origin"))

    def test_register_stores_hostname_version_and_lane(self) -> None:
        status, payload, _headers = self.client.json(
            "POST",
            "/api/boinc/register",
            {
                "device_id": "dev-msi",
                "contributor_id": "contrib-msi",
                "cause_id": "epilepsy",
                "hostname": "MSI-LABTOP",
                "version": "a6c7128be059103cde2b85df86332150094b219a",
                "commit": "a6c7128be059103cde2b85df86332150094b219a",
                "lane": "wgpu",
                "gpu_name": "NVIDIA GeForce RTX 4060 Laptop GPU",
                "capabilities": {"cpu": True, "gpu": True, "runner": "pale-blue-dot-rs"},
            },
        )
        self.assertEqual(status, 200, payload)
        status, listing, _headers = self.admin("/admin/api/clients")
        self.assertEqual(status, 200, listing)
        row = next(item for item in listing["clients"] if item["device_id"] == "dev-msi")
        self.assertEqual(row["hostname"], "MSI-LABTOP")
        self.assertEqual(row["version"], "a6c7128be059103cde2b85df86332150094b219a")
        self.assertEqual(row["lane"], "wgpu")
        self.assertEqual(row["gpu_name"], "NVIDIA GeForce RTX 4060 Laptop GPU")
        self.assertEqual(row["machine"], "MSI-LABTOP · NVIDIA GeForce RTX 4060 Laptop GPU")

        status, detail, _headers = self.admin("/admin/api/clients/dev-msi")
        self.assertEqual(status, 200, detail)
        self.assertEqual(detail["client"]["hostname"], "MSI-LABTOP")
        self.assertEqual(detail["client"]["version"], "a6c7128be059103cde2b85df86332150094b219a")

        status, payload, _headers = self.client.json(
            "POST",
            "/api/boinc/register",
            {
                "device_id": "dev-cpu",
                "contributor_id": "contrib-cpu",
                "cause_id": "epilepsy",
                "hostname": "VERIFY-BOX",
                "commit": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "lane": "local-cpu",
                "capabilities": {"cpu": True, "gpu": False},
            },
        )
        self.assertEqual(status, 200, payload)
        status, listing, _headers = self.admin("/admin/api/clients")
        cpu = next(item for item in listing["clients"] if item["device_id"] == "dev-cpu")
        self.assertEqual(cpu["machine"], "VERIFY-BOX · CPU verifier")
        self.assertEqual(cpu["version"], "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")

    def test_old_runner_register_keeps_working_without_identity_fields(self) -> None:
        self.register("dev-old", "contrib-old", "lung-cancer")
        status, listing, _headers = self.admin("/admin/api/clients")
        self.assertEqual(status, 200, listing)
        row = next(item for item in listing["clients"] if item["device_id"] == "dev-old")
        self.assertEqual(row["version"], "unknown")
        self.assertIsNone(row["hostname"])
        status, payload, _headers = self.client.json(
            "POST",
            "/api/boinc/register",
            {
                "device_id": "dev-old",
                "contributor_id": "contrib-old",
                "cause_id": "lung-cancer",
                "hostname": "OLD-BOX",
                "commit": "cccccccccccccccccccccccccccccccccccccccc",
                "lane": "local-cpu",
                "capabilities": {"cpu": True},
            },
        )
        self.assertEqual(status, 200, payload)
        status, listing, _headers = self.admin("/admin/api/clients")
        row = next(item for item in listing["clients"] if item["device_id"] == "dev-old")
        self.assertEqual(row["hostname"], "OLD-BOX")
        self.assertEqual(row["version"], "cccccccccccccccccccccccccccccccccccccccc")
        # A later heartbeat from an older runner must not wipe the stored identity.
        self.register("dev-old", "contrib-old", "lung-cancer")
        status, listing, _headers = self.admin("/admin/api/clients")
        row = next(item for item in listing["clients"] if item["device_id"] == "dev-old")
        self.assertEqual(row["hostname"], "OLD-BOX")
        self.assertEqual(row["version"], "cccccccccccccccccccccccccccccccccccccccc")

    def test_volunteer_identity_columns_migrate_existing_database(self) -> None:
        db_path = Path(self.tmp.name) / "coordinator.sqlite"
        self.app.store.close()
        conn = __import__("sqlite3").connect(db_path)
        try:
            conn.execute("ALTER TABLE volunteers RENAME TO volunteers_old")
            conn.execute(
                """
                CREATE TABLE volunteers (
                    device_id TEXT PRIMARY KEY,
                    contributor_id TEXT NOT NULL,
                    cause_id TEXT,
                    capabilities_json TEXT NOT NULL,
                    registered_at REAL NOT NULL,
                    last_seen REAL NOT NULL
                )
                """
            )
            conn.execute(
                """
                INSERT INTO volunteers (
                    device_id, contributor_id, cause_id, capabilities_json, registered_at, last_seen
                ) VALUES ('dev-legacy', 'contrib-legacy', 'epilepsy', '{}', 1, 1)
                """
            )
            conn.execute("DROP TABLE volunteers_old")
            conn.commit()
        finally:
            conn.close()
        migrated = Store(Path(self.tmp.name), lease_ttl_sec=2, units=[])
        try:
            cols = {row[1] for row in migrated._conn.execute("PRAGMA table_info(volunteers)")}
            for column in ("hostname", "client_version", "client_commit", "compute_lane", "gpu_name"):
                self.assertIn(column, cols)
            listing = migrated.admin_list_clients()
            row = next(item for item in listing["clients"] if item["device_id"] == "dev-legacy")
            self.assertEqual(row["version"], "unknown")
            self.assertIsNone(row["hostname"])
        finally:
            migrated.close()
            self.app.store = Store(Path(self.tmp.name), lease_ttl_sec=2, units=[])

    def test_admin_indexes_are_created_idempotently(self) -> None:
        expected = {
            "idx_replicas_device_id",
            "idx_replicas_device_status",
            "idx_replicas_device_submitted",
            "idx_replicas_leased_expires",
            "idx_replicas_unit_status",
            "idx_work_units_cause_status_created",
            "idx_volunteers_last_seen",
            "idx_volunteers_cause_id",
            "idx_quorum_events_unit_kind",
            "idx_quorum_events_kind_created",
        }
        rows = self.app.store._conn.execute(
            "SELECT name FROM sqlite_master WHERE type = 'index'"
        ).fetchall()
        names = {row["name"] for row in rows}
        self.assertTrue(expected.issubset(names), names)
        self.app.store.close()
        reopened = Store(Path(self.tmp.name), lease_ttl_sec=2, units=[])
        try:
            rows = reopened._conn.execute(
                "SELECT name FROM sqlite_master WHERE type = 'index'"
            ).fetchall()
            names = {row["name"] for row in rows}
            self.assertTrue(expected.issubset(names), names)
        finally:
            reopened.close()
            self.app.store = Store(Path(self.tmp.name), lease_ttl_sec=2, units=[])


if __name__ == "__main__":
    unittest.main()
