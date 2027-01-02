#!/usr/bin/env python3
"""End-to-end tests for the Phase 1 coordinator."""

from __future__ import annotations

import hashlib
import io
import json
import os
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from coordinator.app import CoordinatorApp, serve  # noqa: E402
from coordinator.catalog import fetch_text, sweep_chunk  # noqa: E402
from coordinator.planner import CatalogPlanner  # noqa: E402
from coordinator.store import Store  # noqa: E402
from coordinator.workloads import (  # noqa: E402
    BASELINE_CAUSE_IDS,
    CAUSE_IDS,
    seed_units_from_project,
    sha256_file,
    unit_labels,
    units_for_tier,
)
from coordinator.workloads import _validate_project  # noqa: E402
try:
    from tests.catalog_fixtures import catalog_fixture_http  # noqa: E402
except ImportError:  # unittest discover -s tests
    from catalog_fixtures import catalog_fixture_http  # noqa: E402

DUMMY_A = "aa" * 32
DUMMY_B = "bb" * 32


class CoordinatorClient:
    def __init__(self, base: str):
        self.base = base.rstrip("/")

    def request(self, method: str, path: str, body: dict | None = None):
        data = None if body is None else json.dumps(body).encode("utf-8")
        req = urllib.request.Request(
            self.base + path,
            data=data,
            method=method,
            headers={"Content-Type": "application/json"} if body is not None else {},
        )
        try:
            with urllib.request.urlopen(req, timeout=10) as resp:
                raw = resp.read()
                ctype = resp.headers.get("Content-Type", "")
                if "json" in ctype:
                    return resp.status, json.loads(raw.decode("utf-8"))
                return resp.status, raw
        except urllib.error.HTTPError as exc:
            raw = exc.read()
            try:
                payload = json.loads(raw.decode("utf-8"))
            except json.JSONDecodeError:
                payload = {"error": raw.decode("utf-8", errors="replace")}
            return exc.code, payload


class CoordinatorTests(unittest.TestCase):
    def setUp(self) -> None:
        os.environ["PBD_OFFLINE"] = "1"
        self.tmp = tempfile.TemporaryDirectory()
        self.app = CoordinatorApp(Path(self.tmp.name), lease_ttl_sec=1)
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

    def register(self, device_id: str, contributor_id: str, cause_id: str | None = None):
        body = {
            "device_id": device_id,
            "contributor_id": contributor_id,
            "capabilities": {"cpu": True, "gpu": False, "cpu_count": 2},
        }
        if cause_id:
            body["cause_id"] = cause_id
        status, payload = self.client.request("POST", "/api/boinc/register", body)
        self.assertEqual(status, 200, payload)
        return payload

    def lease(self, device_id: str, cause_id: str, bundle_sha256: str | None = None):
        return self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": device_id,
                "causeId": cause_id,
                "bundle_sha256": bundle_sha256 or self.app.zip_sha256,
                "bundle_generation": self.app.store.generation,
            },
        )

    def submit(self, lease: dict, digest: str, contributor_id: str, bundle_sha256: str | None = None):
        return self.client.request(
            "POST",
            "/api/boinc/submit",
            {
                "work_unit_id": lease["work_unit_id"],
                "device_id": lease["device_id"],
                "contributor_id": contributor_id,
                "result_sha256": digest,
                "compute_lane": "cpu",
                "compute_ms": 12,
                "summary": f"digest={digest}",
                "bundle_sha256": bundle_sha256 or self.app.zip_sha256,
                "bundle_generation": lease.get("bundle_generation", self.app.store.generation),
            },
        )

    def test_health_manifest_and_workload_checksum(self) -> None:
        status, health = self.client.request("GET", "/health")
        self.assertEqual(status, 200)
        self.assertTrue(health["ok"])

        status, manifest = self.client.request("GET", "/boinc-manifest.json")
        self.assertEqual(status, 200)
        self.assertEqual(manifest["workload_sha256"], self.app.zip_sha256)
        self.assertEqual(manifest["sha256"], self.app.zip_sha256)
        self.assertEqual(manifest["bundle"], "pale-blue-dot-workloads.zip")
        self.assertEqual(manifest["protocol"], "pbd-boinc-coordinator/1")
        self.assertTrue(manifest["coordinatorUrl"].startswith("http://"))
        self.assertEqual(manifest["coordinator"]["url"], manifest["coordinatorUrl"])
        cause_ids = [cause["id"] for cause in manifest["causes"]]
        self.assertEqual(cause_ids, list(CAUSE_IDS))

        status, alias = self.client.request("GET", "/api/boinc/manifest")
        self.assertEqual(status, 200)
        self.assertEqual(alias["sha256"], manifest["sha256"])

        status, blob = self.client.request("GET", "/workloads/pale-blue-dot-workloads.zip")
        self.assertEqual(status, 200)
        self.assertEqual(hashlib.sha256(blob).hexdigest(), self.app.zip_sha256)
        self.assertIn(b"project.json", blob)

        status, checksum = self.client.request(
            "GET", "/workloads/pale-blue-dot-workloads.zip.sha256"
        )
        self.assertEqual(status, 200)
        self.assertEqual(checksum.decode("utf-8").strip(), self.app.zip_sha256)
        self.assertEqual(sha256_file(self.app.zip_path), self.app.zip_sha256)

    def test_all_seven_causes_lease_catalog_slices(self) -> None:
        for cause_id in CAUSE_IDS:
            device = f"dev-{cause_id}"
            self.register(device, f"contrib-{cause_id}", cause_id)
            status, lease = self.lease(device, cause_id)
            self.assertEqual(status, 200, lease)
            self.assertEqual(lease["cause_id"], cause_id)
            payload = lease["payload"]
            self.assertEqual(payload["cause_id"], cause_id)
            self.assertIsInstance(payload["slice"], dict)
            self.assertTrue(payload["slice"].get("id"))
            self.assertEqual(lease["work_unit_id"], f"{cause_id}-t{payload['tier']}-{payload['slice_index']:04d}")

    def test_two_replicas_receive_identical_catalog_payloads(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        self.register("dev-b", "contrib-b", "lung-cancer")
        status_a, lease_a = self.lease("dev-a", "lung-cancer")
        status_b, lease_b = self.lease("dev-b", "lung-cancer")
        self.assertEqual(status_a, 200, lease_a)
        self.assertEqual(status_b, 200, lease_b)
        self.assertEqual(lease_a["work_unit_id"], lease_b["work_unit_id"])
        self.assertEqual(lease_a["payload"], lease_b["payload"])
        self.assertNotEqual(lease_a["replica_slot"], lease_b["replica_slot"])

    def test_leased_units_carry_tier_dataset_labels(self) -> None:
        self.register("dev-epi", "contrib-epi", "epilepsy")
        status, lease = self.lease("dev-epi", "epilepsy")
        self.assertEqual(status, 200, lease)
        self.assertEqual(lease["payload"]["dataset"], "PhysioNet CHB-MIT")
        self.assertEqual(lease["dataset"], "PhysioNet CHB-MIT")
        status, unit = self.client.request("GET", f"/api/boinc/unit/{lease['work_unit_id']}")
        self.assertEqual(status, 200, unit)
        self.assertEqual(unit["dataset"], "PhysioNet CHB-MIT")

        catalogs = self.app.project.get("catalogs") or {}
        tier3_slices = ((catalogs.get("epilepsy") or {}).get("tiers") or {}).get("3", {}).get("offlineSlices") or []
        self.assertTrue(tier3_slices)
        tier3_units = units_for_tier(self.app.project, "epilepsy", 3, tier3_slices, 0)
        self.assertEqual(tier3_units[0]["payload"]["dataset"], "OpenNeuro ds005873")
        self.assertEqual(tier3_units[0]["payload"]["license"], "CC0")
        self.assertIn("SeizeIT2", tier3_units[0]["payload"]["studyTitle"])
        stale = unit_labels(
            self.app.project,
            "epilepsy",
            {
                "work_unit_id": "epilepsy-t3-0000",
                "dataset": "PhysioNet CHB-MIT",
                "slice": {"id": "ds005873/sub-001_eeg.edf", "datasetId": "ds005873", "tier": 3},
            },
        )
        self.assertEqual(stale["dataset"], "OpenNeuro ds005873")

        ad_slices = ((catalogs.get("alzheimers") or {}).get("tiers") or {}).get("2", {}).get("offlineSlices") or []
        self.assertTrue(ad_slices)
        ad_units = units_for_tier(self.app.project, "alzheimers", 2, ad_slices, 0)
        self.assertEqual(ad_units[0]["payload"]["dataset"], "OpenNeuro ds004504 raw")
        stale_ad = unit_labels(
            self.app.project,
            "alzheimers",
            {
                "work_unit_id": "alzheimers-t2-0000",
                "dataset": "OpenNeuro ds004504",
                "slice": {"subject": "sub-001", "subset": "raw", "tier": 2},
            },
        )
        self.assertEqual(stale_ad["dataset"], "OpenNeuro ds004504 raw")

    def test_published_bundle_without_new_cause_still_starts(self) -> None:
        project = {
            "causes": [{"id": cause_id} for cause_id in BASELINE_CAUSE_IDS],
            "catalogs": {
                cause_id: {
                    "maxTier": 1,
                    "tiers": {"1": {"slices": [{"id": cause_id + "-slice"}], "offlineSlices": [{"id": cause_id + "-slice"}]}},
                }
                for cause_id in BASELINE_CAUSE_IDS
            },
        }
        _validate_project(project)
        units = seed_units_from_project(project, offline=True, max_tier=1)
        self.assertEqual({unit["cause_id"] for unit in units}, set(BASELINE_CAUSE_IDS))
        with self.assertRaises(RuntimeError):
            _validate_project({"causes": [{"id": "lung-cancer"}]})

    def test_neglected_diseases_vina_unit_leases_and_verifies_by_quorum(self) -> None:
        digest = "c78264983230ae34a81ce28cf188ba74defb526839235a446b181714251e87b7"
        self.register("dev-vina-a", "contrib-vina-a", "neglected-diseases")
        self.register("dev-vina-b", "contrib-vina-b", "neglected-diseases")
        status_a, lease_a = self.lease("dev-vina-a", "neglected-diseases")
        status_b, lease_b = self.lease("dev-vina-b", "neglected-diseases")
        self.assertEqual(status_a, 200, lease_a)
        self.assertEqual(status_b, 200, lease_b)
        self.assertEqual(lease_a["work_unit_id"], "neglected-diseases-t1-0000")
        self.assertEqual(lease_a["work_unit_id"], lease_b["work_unit_id"])
        self.assertEqual(lease_a["payload"]["slice"]["pdbId"], "5U04")
        self.assertEqual(lease_a["payload"]["slice"]["exhaustiveness"], 1)
        status, first = self.submit(lease_a, digest, "contrib-vina-a")
        self.assertEqual(status, 200, first)
        self.assertEqual(first["status"], "awaiting_quorum")
        status, second = self.submit(lease_b, digest, "contrib-vina-b")
        self.assertEqual(status, 200, second)
        self.assertEqual(second["status"], "verified")
        self.assertEqual(second["result_sha256"], digest)

    def test_two_of_two_quorum_match_records_contributors(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        self.register("dev-b", "contrib-b", "lung-cancer")
        status_a, lease_a = self.lease("dev-a", "lung-cancer")
        status_b, lease_b = self.lease("dev-b", "lung-cancer")
        self.assertEqual(status_a, 200, lease_a)
        self.assertEqual(status_b, 200, lease_b)
        self.assertEqual(lease_a["work_unit_id"], lease_b["work_unit_id"])
        self.assertNotEqual(lease_a["device_id"], lease_b["device_id"])
        self.assertNotEqual(lease_a["replica_slot"], lease_b["replica_slot"])

        status, first = self.submit(lease_a, DUMMY_A, "contrib-a")
        self.assertEqual(status, 200, first)
        self.assertEqual(first["status"], "awaiting_quorum")
        status, unit = self.client.request("GET", f"/api/boinc/unit/{lease_a['work_unit_id']}")
        self.assertEqual(status, 200, unit)
        self.assertEqual(unit["status"], "leased")
        status, second = self.submit(lease_b, DUMMY_A, "contrib-b")
        self.assertEqual(status, 200, second)
        self.assertEqual(second["status"], "verified")
        self.assertEqual(second["result_sha256"], DUMMY_A)

        records = self.app.store.ledger_records()
        self.assertEqual(len(records), 1)
        contributors = {row["contributor_id"] for row in records[0]["replicas"]}
        devices = {row["device_id"] for row in records[0]["replicas"]}
        self.assertEqual(contributors, {"contrib-a", "contrib-b"})
        self.assertEqual(devices, {"dev-a", "dev-b"})

        status, stats = self.client.request("GET", "/api/boinc/stats")
        self.assertEqual(status, 200)
        self.assertGreaterEqual(stats["verified_work_units"], 1)
        self.assertEqual(stats["recent_verified"][0]["work_unit_id"], lease_a["work_unit_id"])
        status, unit = self.client.request("GET", f"/api/boinc/unit/{lease_a['work_unit_id']}")
        self.assertEqual(unit["status"], "verified")
        self.assertEqual(unit["verified_sha256"], DUMMY_A)

    def test_same_device_cannot_take_both_replicas(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        status, first = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, first)
        status, second = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, second)
        self.assertEqual(first["work_unit_id"], second["work_unit_id"])
        self.assertEqual(first["replica_slot"], second["replica_slot"])
        leased = self.app.store._conn.execute(
            """
            SELECT COUNT(*) FROM replicas
            WHERE device_id = 'dev-a' AND work_unit_id = ? AND status = 'leased'
            """,
            (first["work_unit_id"],),
        ).fetchone()[0]
        self.assertEqual(leased, 1)

    def test_mismatch_dispatches_tiebreaker_and_majority_verifies(self) -> None:
        self.register("dev-a", "contrib-a", "alzheimers")
        self.register("dev-b", "contrib-b", "alzheimers")
        self.register("dev-c", "contrib-c", "alzheimers")
        _, lease_a = self.lease("dev-a", "alzheimers")
        _, lease_b = self.lease("dev-b", "alzheimers")
        self.assertEqual(lease_a["work_unit_id"], lease_b["work_unit_id"])
        self.submit(lease_a, DUMMY_A, "contrib-a")
        status, mismatch = self.submit(lease_b, DUMMY_B, "contrib-b")
        self.assertEqual(status, 200, mismatch)
        self.assertEqual(mismatch["status"], "tiebreak")

        status, lease_c = self.lease("dev-c", "alzheimers")
        self.assertEqual(status, 200, lease_c)
        self.assertEqual(lease_c["work_unit_id"], lease_a["work_unit_id"])
        self.assertEqual(lease_c["replica_slot"], 3)
        status, verified = self.submit(lease_c, DUMMY_A, "contrib-c")
        self.assertEqual(status, 200, verified)
        self.assertEqual(verified["status"], "verified")
        record = self.app.store.ledger_records()[-1]
        contributors = {row["contributor_id"] for row in record["replicas"]}
        self.assertEqual(contributors, {"contrib-a", "contrib-c"})

    def test_lease_expiry_reassigns_replica(self) -> None:
        self.register("dev-a", "contrib-a", "climate-oceans")
        self.register("dev-b", "contrib-b", "climate-oceans")
        status, lease_a = self.lease("dev-a", "climate-oceans")
        self.assertEqual(status, 200, lease_a)
        time.sleep(1.2)
        status, lease_b = self.lease("dev-b", "climate-oceans")
        self.assertEqual(status, 200, lease_b)
        self.assertEqual(lease_b["work_unit_id"], lease_a["work_unit_id"])
        self.assertEqual(lease_b["replica_slot"], lease_a["replica_slot"])
        status, expired = self.submit(lease_a, DUMMY_A, "contrib-a")
        self.assertEqual(status, 409, expired)

    def test_renew_keeps_long_jobs_from_expiring(self) -> None:
        self.register("dev-a", "contrib-a", "parkinsons")
        status, lease = self.lease("dev-a", "parkinsons")
        self.assertEqual(status, 200, lease)
        time.sleep(0.6)
        status, renewed = self.client.request(
            "POST",
            "/api/boinc/renew",
            {"work_unit_id": lease["work_unit_id"], "device_id": "dev-a"},
        )
        self.assertEqual(status, 200, renewed)
        self.assertGreater(renewed["lease_expires_at"], lease["lease_expires_at"])
        time.sleep(0.6)
        status, submitted = self.submit(lease, DUMMY_A, "contrib-a")
        self.assertEqual(status, 200, submitted)
        self.assertEqual(submitted["status"], "awaiting_quorum")

    def test_stay_on_cause_rejects_other_cause(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        status, payload = self.lease("dev-a", "alzheimers")
        self.assertEqual(status, 409, payload)
        self.assertIn("stay-on-cause", payload["error"])
        status, lease = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, lease)
        self.assertEqual(lease["cause_id"], "lung-cancer")

    def test_upstream_manifest_does_not_loop_back_to_self(self) -> None:
        host, port = self.server.server_address
        self.app.upstream_manifest_url = f"http://{host}:{port}/boinc-manifest.json"
        status, manifest = self.client.request("GET", "/boinc-manifest.json")
        self.assertEqual(status, 200, manifest)
        self.assertEqual(
            manifest.get("upstream_manifest_error"),
            "skipped upstream manifest that points at this coordinator",
        )
        self.assertEqual(manifest["sha256"], self.app.zip_sha256)

    def test_no_work_available_when_cause_is_exhausted_for_device_pair(self) -> None:
        self.register("dev-a", "contrib-a", "clean-energy")
        leased = []
        while True:
            status, payload = self.lease("dev-a", "clean-energy")
            if status == 404:
                self.assertIn("no work available", payload["error"])
                break
            self.assertEqual(status, 200, payload)
            leased.append(payload["work_unit_id"])
            self.assertLess(len(leased), 50)
            status, submitted = self.submit(payload, DUMMY_A, "contrib-a")
            self.assertEqual(status, 200, submitted)
        self.assertGreaterEqual(len(leased), 1)
        self.assertEqual(len(leased), len(set(leased)))

    def test_forwarded_proto_builds_https_manifest_urls(self) -> None:
        req = urllib.request.Request(
            self.client.base + "/boinc-manifest.json",
            headers={"X-Forwarded-Proto": "https", "Host": "coordinator.example"},
        )
        with urllib.request.urlopen(req, timeout=10) as resp:
            manifest = json.loads(resp.read().decode("utf-8"))
        self.assertTrue(manifest["url"].startswith("https://coordinator.example/"))
        self.assertTrue(manifest["coordinatorUrl"].startswith("https://coordinator.example"))

    def test_reregister_after_restart_accepts_saved_cause(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        status, payload = self.client.request(
            "POST",
            "/api/boinc/register",
            {
                "device_id": "dev-a",
                "contributor_id": "contrib-a",
                "cause_id": "epilepsy",
                "capabilities": {"cpu": True},
            },
        )
        self.assertEqual(status, 200, payload)
        self.assertEqual(payload["cause_id"], "epilepsy")
        status, lease = self.lease("dev-a", "epilepsy")
        self.assertEqual(status, 200, lease)
        self.assertEqual(lease["cause_id"], "epilepsy")

    def test_restart_adds_new_catalog_units(self) -> None:
        before = self.app.store.stats()["total_work_units"]
        extra = {
            "work_unit_id": "lung-cancer-t9-0000",
            "cause_id": "lung-cancer",
            "payload": {
                "cause_id": "lung-cancer",
                "tier": 9,
                "slice_index": 0,
                "slice_id": "restart-slice",
                "seed": 1,
                "slice": {"id": "restart-slice"},
            },
        }
        self.app.store.close()
        from coordinator.store import Store

        store = Store(Path(self.tmp.name), lease_ttl_sec=1, units=[extra])
        after = store.stats()["total_work_units"]
        store.close()
        self.assertEqual(after, before + 1)
        self.app.store = Store(Path(self.tmp.name), lease_ttl_sec=1, units=[])

    def test_submit_releases_lease_immediately(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        status, lease = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, lease)
        status, health = self.client.request("GET", "/health")
        self.assertEqual(status, 200, health)
        self.assertEqual(health["live_leases"], 1)
        status, submitted = self.submit(lease, DUMMY_A, "contrib-a")
        self.assertEqual(status, 200, submitted)
        replica = self.app.store._conn.execute(
            """
            SELECT status, lease_expires_at FROM replicas
            WHERE work_unit_id = ? AND device_id = ?
            """,
            (lease["work_unit_id"], "dev-a"),
        ).fetchone()
        self.assertEqual(replica["status"], "submitted")
        self.assertIsNone(replica["lease_expires_at"])
        live = self.app.store._conn.execute(
            "SELECT COUNT(*) FROM replicas WHERE status = 'leased'"
        ).fetchone()[0]
        self.assertEqual(live, 0)
        status, stats = self.client.request("GET", "/api/boinc/stats")
        self.assertEqual(status, 200, stats)
        self.assertEqual(stats["live_leases"], 0)
        self.assertEqual(stats["active_leases_per_device_max"], 0)
        status, health = self.client.request("GET", "/health")
        self.assertEqual(health["live_leases"], 0)
        status, again = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, again)
        self.assertNotEqual(again["work_unit_id"], lease["work_unit_id"])

    def test_second_device_pairs_onto_waiting_replica_after_first_moves_on(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        self.register("dev-b", "contrib-b", "lung-cancer")
        status, lease_a = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, lease_a)
        status, submitted = self.submit(lease_a, DUMMY_A, "contrib-a")
        self.assertEqual(status, 200, submitted)
        status, lease_a_next = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, lease_a_next)
        self.assertNotEqual(lease_a_next["work_unit_id"], lease_a["work_unit_id"])
        status, lease_b = self.lease("dev-b", "lung-cancer")
        self.assertEqual(status, 200, lease_b)
        self.assertEqual(lease_b["work_unit_id"], lease_a["work_unit_id"])
        self.assertNotEqual(lease_b["replica_slot"], lease_a["replica_slot"])
        status, verified = self.submit(lease_b, DUMMY_A, "contrib-b")
        self.assertEqual(status, 200, verified)
        self.assertEqual(verified["status"], "verified")

    def test_timeout_releases_lease_and_second_timeout_poisons_unit(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        self.register("dev-b", "contrib-b", "lung-cancer")
        status, lease_a = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, lease_a)
        status, failed = self.client.request(
            "POST",
            "/api/boinc/fail",
            {
                "work_unit_id": lease_a["work_unit_id"],
                "device_id": "dev-a",
                "reason": "timeout",
            },
        )
        self.assertEqual(status, 200, failed)
        self.assertFalse(failed["poisoned"])
        status, unit = self.client.request("GET", f"/api/boinc/unit/{lease_a['work_unit_id']}")
        self.assertEqual(status, 200, unit)
        self.assertTrue(all(row["status"] != "leased" or row["device_id"] != "dev-a" for row in unit["replicas"]))
        status, lease_again = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, lease_again)
        self.assertNotEqual(lease_again["work_unit_id"], lease_a["work_unit_id"])
        target = lease_a["work_unit_id"]
        lease_b = None
        for _ in range(8):
            status, candidate = self.lease("dev-b", "lung-cancer")
            self.assertEqual(status, 200, candidate)
            if candidate["work_unit_id"] == target:
                lease_b = candidate
                break
            status, released = self.client.request(
                "POST",
                "/api/boinc/fail",
                {
                    "work_unit_id": candidate["work_unit_id"],
                    "device_id": "dev-b",
                    "reason": "skip",
                },
            )
            self.assertEqual(status, 200, released)
        self.assertIsNotNone(lease_b, "second device never received the timed-out unit")
        status, failed_b = self.client.request(
            "POST",
            "/api/boinc/fail",
            {
                "work_unit_id": target,
                "device_id": "dev-b",
                "reason": "timeout",
            },
        )
        self.assertEqual(status, 200, failed_b)
        self.assertTrue(failed_b["poisoned"])
        status, poisoned = self.client.request("GET", f"/api/boinc/unit/{lease_a['work_unit_id']}")
        self.assertEqual(status, 200, poisoned)
        self.assertEqual(poisoned["status"], "quarantine")

    def test_expired_lease_without_submit_reopens_unit(self) -> None:
        self.register("dev-a", "contrib-a", "climate-oceans")
        status, lease = self.lease("dev-a", "climate-oceans")
        self.assertEqual(status, 200, lease)
        time.sleep(1.2)
        status, unit = self.client.request("GET", f"/api/boinc/unit/{lease['work_unit_id']}")
        self.assertEqual(status, 200, unit)
        self.assertEqual(unit["status"], "open")
        self.assertEqual(unit["submitted"], 0)
        self.assertTrue(all(row["status"] == "available" for row in unit["replicas"]))

    def test_repeat_lease_returns_existing_unit_lease(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        self.register("dev-b", "contrib-b", "lung-cancer")
        status, first = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, first)
        status, repeat = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, repeat)
        self.assertEqual(repeat["work_unit_id"], first["work_unit_id"])
        self.assertEqual(repeat["replica_slot"], first["replica_slot"])
        self.assertGreaterEqual(repeat["lease_expires_at"], first["lease_expires_at"])
        status, other = self.lease("dev-b", "lung-cancer")
        self.assertEqual(status, 200, other)
        self.assertEqual(other["work_unit_id"], first["work_unit_id"])
        self.assertNotEqual(other["replica_slot"], first["replica_slot"])
        rows = self.app.store._conn.execute(
            """
            SELECT device_id, slot, status FROM replicas
            WHERE work_unit_id = ? AND status = 'leased'
            ORDER BY slot
            """,
            (first["work_unit_id"],),
        ).fetchall()
        self.assertEqual(len(rows), 2)
        self.assertEqual({row["device_id"] for row in rows}, {"dev-a", "dev-b"})
        held = self.app.store._conn.execute(
            "SELECT COUNT(*) FROM replicas WHERE device_id = 'dev-a' AND status = 'leased'"
        ).fetchone()[0]
        self.assertEqual(held, 1)

    def test_lease_metrics_and_audit_threshold_warning(self) -> None:
        self.register("dev-a", "contrib-a", "epilepsy")
        self.register("dev-b", "contrib-b", "epilepsy")
        status, lease_a = self.lease("dev-a", "epilepsy")
        status_b, lease_b = self.lease("dev-b", "epilepsy")
        self.assertEqual(status, 200, lease_a)
        self.assertEqual(status_b, 200, lease_b)
        status, stats = self.client.request("GET", "/api/boinc/stats")
        self.assertEqual(status, 200, stats)
        self.assertEqual(stats["live_leases"], 2)
        self.assertEqual(stats["devices_with_leases"], 2)
        self.assertEqual(stats["active_leases_per_device_avg"], 1.0)
        self.assertEqual(stats["active_leases_per_device_max"], 1)
        status, health = self.client.request("GET", "/health")
        self.assertEqual(status, 200, health)
        self.assertEqual(health["live_leases"], 2)
        self.assertEqual(health["active_leases_per_device_avg"], 1.0)
        self.assertEqual(health["active_leases_per_device_max"], 1)

        now = time.time()
        extra = self.app.store._conn.execute(
            """
            SELECT replica_id FROM replicas
            WHERE status = 'available' AND work_unit_id != ?
            LIMIT 2
            """,
            (lease_a["work_unit_id"],),
        ).fetchall()
        self.assertEqual(len(extra), 2)
        for row in extra:
            self.app.store._conn.execute(
                """
                UPDATE replicas
                SET status = 'leased', device_id = 'dev-a', contributor_id = 'contrib-a',
                    lease_expires_at = ?
                WHERE replica_id = ?
                """,
                (now + 120, row["replica_id"]),
            )
        self.app.store._conn.commit()
        self.app.lease_audit_max_per_device = 2
        with self.assertLogs("pbd.coordinator", level="INFO") as captured:
            report = self.app.run_lease_audit()
        self.assertEqual(report["active_leases_per_device_max"], 3)
        self.assertEqual(report["live_leases"], 4)
        self.assertEqual(report["offenders"][0]["device_id"], "dev-a")
        self.assertEqual(report["offenders"][0]["active_leases"], 3)
        joined = "\n".join(captured.output)
        self.assertIn("lease audit: live_leases=4", joined)
        self.assertIn("lease audit WARNING: device dev-a holds 3 active leases (threshold 2)", joined)

    def test_lease_and_submit_stay_fast_with_many_units(self) -> None:
        now = time.time()
        units = []
        for index in range(1500):
            units.append(
                {
                    "work_unit_id": f"lung-cancer-t8-{index:04d}",
                    "cause_id": "lung-cancer",
                    "payload": {
                        "cause_id": "lung-cancer",
                        "tier": 8,
                        "slice_index": index,
                        "slice_id": f"perf-{index}",
                        "seed": index,
                        "slice": {"id": f"perf-{index}", "index": index, "tier": 8},
                    },
                }
            )
        added = self.app.store.add_units(units)
        self.assertEqual(added, 1500)
        self.register("dev-perf", "contrib-perf", "lung-cancer")
        started = time.perf_counter()
        status, lease = self.lease("dev-perf", "lung-cancer")
        leased_at = time.perf_counter()
        self.assertEqual(status, 200, lease)
        status, submitted = self.submit(lease, DUMMY_A, "contrib-perf")
        submitted_at = time.perf_counter()
        self.assertEqual(status, 200, submitted)
        self.assertLess(leased_at - started, 1.0)
        self.assertLess(submitted_at - leased_at, 1.0)
        self.assertGreater(now, 0)


def _planner_project() -> dict:
    return {
        "causes": [{"id": "lung-cancer", "seedOffset": 0}],
        "catalogs": {
            "lung-cancer": {
                "maxTier": 2,
                "tiers": {
                    "1": {"slices": [{"id": f"t1-{i}", "label": f"t1-{i}"} for i in range(3)]},
                    "2": {"slices": [{"id": f"t2-{i}", "label": f"t2-{i}"} for i in range(10)]},
                },
            }
        },
    }


class PlannerTests(unittest.TestCase):
    def setUp(self) -> None:
        os.environ.pop("PBD_OFFLINE", None)
        os.environ["PBD_MATERIALIZE_CHUNK"] = "3"
        self.tmp = tempfile.TemporaryDirectory()
        self.store = Store(Path(self.tmp.name), lease_ttl_sec=30, units=[])
        self.store.set_bundle_sha256("ab" * 32)
        self.planner = CatalogPlanner(Path(self.tmp.name), _planner_project(), self.store)
        self.planner.seed_startup()

    def tearDown(self) -> None:
        self.planner.close()
        self.store.close()
        self.tmp.cleanup()
        os.environ["PBD_OFFLINE"] = "1"
        os.environ.pop("PBD_MATERIALIZE_CHUNK", None)

    def _lease_all_available(self, device_id: str) -> int:
        leased = 0
        seen: set[str] = set()
        while self.store.device_has_leasable_unit("lung-cancer", device_id):
            lease = self.store.lease(
                {
                    "device_id": device_id,
                    "causeId": "lung-cancer",
                    "bundle_sha256": self.store.bundle_sha256,
                    "bundle_generation": self.store.generation,
                }
            )
            unit_id = lease["work_unit_id"]
            self.assertNotIn(unit_id, seen)
            seen.add(unit_id)
            self.store.submit(
                {
                    "work_unit_id": unit_id,
                    "device_id": device_id,
                    "contributor_id": "contrib-a",
                    "result_sha256": "aa" * 32,
                    "bundle_sha256": self.store.bundle_sha256,
                    "bundle_generation": self.store.generation,
                }
            )
            leased += 1
            self.assertLess(leased, 50)
        return leased

    def test_chunked_materialization_adds_a_bounded_batch(self) -> None:
        self.assertEqual(self.store.stats()["total_work_units"], 3)
        self.store.register(
            {
                "device_id": "dev-a",
                "contributor_id": "contrib-a",
                "cause_id": "lung-cancer",
                "capabilities": {"cpu": True},
            }
        )
        self.assertEqual(self._lease_all_available("dev-a"), 3)
        self.planner.ensure_cause_work("lung-cancer", "dev-a")
        self.assertEqual(self.store.stats()["total_work_units"], 6)
        self.assertEqual(self.planner.materialized_count["lung-cancer"][2], 3)
        self.assertEqual(self._lease_all_available("dev-a"), 3)
        self.planner.ensure_cause_work("lung-cancer", "dev-a")
        self.assertEqual(self.planner.materialized_count["lung-cancer"][2], 6)

    def test_restart_recovers_materialized_progress(self) -> None:
        self.store.register(
            {
                "device_id": "dev-a",
                "contributor_id": "contrib-a",
                "cause_id": "lung-cancer",
                "capabilities": {"cpu": True},
            }
        )
        self._lease_all_available("dev-a")
        self.planner.ensure_cause_work("lung-cancer", "dev-a")
        self.assertEqual(self.planner.materialized_count["lung-cancer"][2], 3)
        self.planner.close()
        self.store.close()

        store = Store(Path(self.tmp.name), lease_ttl_sec=30, units=[])
        store.set_bundle_sha256("ab" * 32)
        planner = CatalogPlanner(Path(self.tmp.name), _planner_project(), store)
        planner.seed_startup()
        try:
            self.assertEqual(planner.materialized_count["lung-cancer"][1], 3)
            self.assertEqual(planner.materialized_count["lung-cancer"][2], 3)
            self.assertEqual(store.stats()["total_work_units"], 6)
            seen: set[str] = set()
            while store.device_has_leasable_unit("lung-cancer", "dev-a"):
                lease = store.lease(
                    {
                        "device_id": "dev-a",
                        "causeId": "lung-cancer",
                        "bundle_sha256": store.bundle_sha256,
                        "bundle_generation": store.generation,
                    }
                )
                unit_id = lease["work_unit_id"]
                self.assertNotIn(unit_id, seen)
                seen.add(unit_id)
                store.submit(
                    {
                        "work_unit_id": unit_id,
                        "device_id": "dev-a",
                        "contributor_id": "contrib-a",
                        "result_sha256": "aa" * 32,
                        "bundle_sha256": store.bundle_sha256,
                        "bundle_generation": store.generation,
                    }
                )
            planner.ensure_cause_work("lung-cancer", "dev-a")
            self.assertEqual(planner.materialized_count["lung-cancer"][2], 6)
            self.assertEqual(store.stats()["total_work_units"], 9)
        finally:
            planner.close()
            store.close()
            self.store = Store(Path(self.tmp.name), lease_ttl_sec=30, units=[])
            self.store.set_bundle_sha256("ab" * 32)
            self.planner = CatalogPlanner(Path(self.tmp.name), _planner_project(), self.store)

    def test_materialize_failure_recovers_ready(self) -> None:
        self.assertTrue(self.planner.wait_ready(2))
        self.store.register(
            {
                "device_id": "dev-a",
                "contributor_id": "contrib-a",
                "cause_id": "lung-cancer",
                "capabilities": {"cpu": True},
            }
        )
        self._lease_all_available("dev-a")

        def boom(cause_id: str, tier: int) -> int:
            raise RuntimeError("catalog fetch failed")

        self.planner.materialize_chunk = boom  # type: ignore[method-assign]
        self.planner.ensure_cause_work("lung-cancer", "dev-a")
        self.assertFalse(self.store.catalog_ready)
        self.assertTrue(self.store.catalog_expanding)
        self.planner.materialize_chunk = CatalogPlanner.materialize_chunk.__get__(self.planner, CatalogPlanner)
        self.planner.ensure_cause_work("lung-cancer", "dev-a")
        self.assertTrue(self.store.catalog_ready)
        self.assertFalse(self.store.catalog_expanding)
        self.assertIsNone(self.store.catalog_error)

    def test_sweep_chunk_matches_full_expansion_without_building_it(self) -> None:
        spec = {
            "kind": "parameter-sweep",
            "tier": 8,
            "windows": [2],
            "stepRatios": [1.0],
            "thresholds": [2.0, 2.5],
        }
        base = [{"id": "rec-a", "label": "rec-a"}, {"id": "rec-b", "label": "rec-b"}]
        chunk = sweep_chunk(base, spec, 1, 2)
        self.assertEqual(len(chunk), 2)
        self.assertEqual(chunk[0]["index"], 1)
        self.assertEqual(chunk[0]["id"], "sweep:rec-a:w2:s2.0:t2.5")
        self.assertEqual(chunk[1]["id"], "sweep:rec-b:w2:s2.0:t2.0")
        self.assertEqual(chunk[0]["total"], 4)


def _assert_online_catalog(test: unittest.TestCase, app: CoordinatorApp, wait_sec: float) -> None:
    stats = app.store.stats()
    materialized = stats["total_work_units"]
    test.assertLess(materialized, 1000, materialized)
    test.assertTrue(app.wait_for_catalog(wait_sec), app.store.catalog_error)
    overlay = app.planner.stats_overlay(app.store.stats().get("causes") or [])
    by_cause = {row["cause_id"]: row["total"] for row in overlay}
    materialized_by_cause = {row["cause_id"]: row["materialized"] for row in overlay}
    for cause_id in CAUSE_IDS:
        test.assertGreater(by_cause.get(cause_id, 0), 0, cause_id)
        test.assertGreater(by_cause[cause_id], materialized_by_cause.get(cause_id, 0), cause_id)
    test.assertGreater(by_cause["epilepsy"], 831)
    test.assertEqual(materialized_by_cause["epilepsy"], 141)
    test.assertLess(sum(materialized_by_cause.values()), 1000)
    test.assertFalse(app.store.catalog_expanding)
    test.assertTrue(app.store.catalog_ready)
    test.assertGreaterEqual(by_cause["lung-cancer"], 20)
    test.assertGreater(by_cause["lung-cancer"], 20)
    test.assertGreaterEqual(by_cause["parkinsons"], 471)
    test.assertGreater(by_cause["parkinsons"], 471)
    test.assertGreater(by_cause["alzheimers"], 176)
    test.assertGreater(by_cause["climate-oceans"], 44)
    test.assertGreater(by_cause["antimicrobial-resistance"], 44)
    test.assertGreater(by_cause["clean-energy"], 76)
    print("online catalog units:", json.dumps(by_cause, sort_keys=True))
    print("online materialized units:", json.dumps(materialized_by_cause, sort_keys=True))


class OnlineCoordinatorTests(unittest.TestCase):
    def test_live_catalog_seeds_online_slices_for_all_causes(self) -> None:
        os.environ.pop("PBD_OFFLINE", None)
        tmp = tempfile.TemporaryDirectory()
        started = time.time()
        try:
            with catalog_fixture_http():
                app = CoordinatorApp(Path(tmp.name), lease_ttl_sec=120)
                startup = time.time() - started
                try:
                    self.assertLess(startup, 20, f"coordinator init took {startup:.2f}s")
                    _assert_online_catalog(self, app, 30)
                finally:
                    app.close()
        finally:
            tmp.cleanup()
            os.environ["PBD_OFFLINE"] = "1"

    def test_slow_catalog_source_does_not_block_other_causes(self) -> None:
        os.environ.pop("PBD_OFFLINE", None)
        tmp = tempfile.TemporaryDirectory()
        store = Store(Path(tmp.name), lease_ttl_sec=30, units=[])
        started = threading.Event()
        release = threading.Event()

        def selective_count(records, tier):
            specs = records if isinstance(records, list) else [records]
            kinds = {spec.get("kind") for spec in specs if isinstance(spec, dict)}
            if "slow-source" in kinds:
                started.set()
                release.wait(5)
                return 11
            return 7

        planner = CatalogPlanner(
            Path(tmp.name) / "planner",
            {
                "causes": [
                    {"id": "lung-cancer", "seedOffset": 0},
                    {"id": "parkinsons", "seedOffset": 0},
                ],
                "catalogs": {
                    "lung-cancer": {
                        "maxTier": 2,
                        "tiers": {
                            "1": {"slices": [{"id": "lung-t1"}]},
                            "2": {"records": {"kind": "slow-source"}, "slices": []},
                        },
                    },
                    "parkinsons": {
                        "maxTier": 2,
                        "tiers": {
                            "1": {"slices": [{"id": "park-t1"}]},
                            "2": {"records": {"kind": "fast-source"}, "slices": []},
                        },
                    },
                },
            },
            store,
        )
        import coordinator.planner as planner_mod

        original = planner_mod.count_remote_catalog
        planner_mod.count_remote_catalog = selective_count
        try:
            planner.seed_startup()
            self.assertTrue(started.wait(2))
            deadline = time.time() + 2
            while time.time() < deadline and planner.tier_counts.get("parkinsons", {}).get(2) is None:
                time.sleep(0.05)
            self.assertEqual(planner.tier_counts.get("parkinsons", {}).get(2), 7)
            self.assertIsNone(planner.tier_counts.get("lung-cancer", {}).get(2))
            self.assertFalse(planner.ready)
            release.set()
            self.assertTrue(planner.wait_ready(6))
            self.assertEqual(planner.tier_counts["lung-cancer"][2], 11)
            self.assertTrue(planner.ready)
        finally:
            release.set()
            planner_mod.count_remote_catalog = original
            planner.close()
            store.close()
            tmp.cleanup()
            os.environ["PBD_OFFLINE"] = "1"


@unittest.skipUnless(os.environ.get("PBD_LIVE_CATALOG") == "1", "live catalog check is opt-in")
class LiveCatalogTests(unittest.TestCase):
    def test_live_network_catalog_seeds_online_slices_for_all_causes(self) -> None:
        os.environ.pop("PBD_OFFLINE", None)
        tmp = tempfile.TemporaryDirectory()
        started = time.time()
        app = CoordinatorApp(Path(tmp.name), lease_ttl_sec=120)
        startup = time.time() - started
        try:
            self.assertLess(startup, 20, f"coordinator init took {startup:.2f}s")
            _assert_online_catalog(self, app, 300)
        finally:
            app.close()
            tmp.cleanup()
            os.environ["PBD_OFFLINE"] = "1"


class CatalogFetchBudgetTests(unittest.TestCase):
    def test_hung_catalog_fetch_fails_within_budget(self) -> None:
        class HangHandler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:  # noqa: N802
                time.sleep(5)

            def log_message(self, format: str, *args) -> None:  # noqa: A003
                return

        server = ThreadingHTTPServer(("127.0.0.1", 0), HangHandler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        host, port = server.server_address
        started = time.time()
        try:
            with self.assertRaises(RuntimeError):
                fetch_text(
                    f"http://{host}:{port}/hang",
                    timeout=30,
                    attempts=5,
                    budget_sec=1.5,
                )
            self.assertLess(time.time() - started, 4.0)
        finally:
            server.shutdown()
            server.server_close()


def _rewrite_bundle(src_zip: Path, dest_dir: Path, slice_id: str) -> tuple[Path, Path, str]:
    dest_dir.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(src_zip) as archive:
        files = {name: archive.read(name) for name in archive.namelist()}
    project = json.loads(files["project.json"].decode("utf-8"))
    project["catalogs"]["lung-cancer"]["tiers"]["1"]["slices"][0]["id"] = slice_id
    project["catalogs"]["lung-cancer"]["tiers"]["1"]["offlineSlices"][0]["id"] = slice_id
    files["project.json"] = json.dumps(project).encode("utf-8")
    dest_zip = dest_dir / "pale-blue-dot-workloads.zip"
    with zipfile.ZipFile(dest_zip, "w") as archive:
        for name, data in files.items():
            archive.writestr(name, data)
    digest = sha256_file(dest_zip)
    manifest = {
        "project": "pale-blue-dot",
        "bundle": "pale-blue-dot-workloads.zip",
        "sha256": digest,
        "causes": project["causes"],
    }
    dest_manifest = dest_dir / "boinc-manifest.json"
    dest_manifest.write_text(json.dumps(manifest), encoding="utf-8")
    return dest_zip, dest_manifest, digest


class _ReleaseState:
    def __init__(self) -> None:
        self.manifest = b"{}"
        self.bundle = b""
        self.fail = False
        self.lock = threading.Lock()


def _serve_release(state: _ReleaseState) -> tuple[ThreadingHTTPServer, str]:
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args) -> None:  # noqa: A003
            return

        def do_GET(self) -> None:  # noqa: N802
            with state.lock:
                fail = state.fail
                manifest = state.manifest
                bundle = state.bundle
            if fail:
                self.send_response(500)
                self.end_headers()
                return
            if self.path.endswith("boinc-manifest.json"):
                body = manifest
                ctype = "application/json"
            elif self.path.endswith("pale-blue-dot-workloads.zip"):
                body = bundle
                ctype = "application/zip"
            else:
                self.send_response(404)
                self.end_headers()
                return
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    host, port = server.server_address
    return server, f"http://{host}:{port}"


class BundleRefreshTests(unittest.TestCase):
    def setUp(self) -> None:
        os.environ["PBD_OFFLINE"] = "1"
        os.environ["PBD_DOWNLOAD_ATTEMPTS"] = "1"
        self.tmp = tempfile.TemporaryDirectory()
        self.release_dir = Path(self.tmp.name) / "release"
        self.app = CoordinatorApp(Path(self.tmp.name) / "coord", lease_ttl_sec=30)
        self.server = serve("127.0.0.1", 0, self.app)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        host, port = self.server.server_address
        self.client = CoordinatorClient(f"http://{host}:{port}")
        self.release_state = _ReleaseState()
        self.release_server, self.release_base = _serve_release(self.release_state)
        self.app.release_manifest_url = f"{self.release_base}/boinc-manifest.json"
        self.app.release_bundle_url = f"{self.release_base}/pale-blue-dot-workloads.zip"
        self.original_sha = self.app.zip_sha256

    def tearDown(self) -> None:
        os.environ.pop("PBD_DOWNLOAD_ATTEMPTS", None)
        self.server.shutdown()
        self.server.server_close()
        self.release_server.shutdown()
        self.release_server.server_close()
        self.app.close()
        self.tmp.cleanup()

    def publish(self, slice_id: str) -> str:
        zip_path, manifest_path, digest = _rewrite_bundle(
            self.app.zip_path, self.release_dir, slice_id
        )
        with self.release_state.lock:
            self.release_state.fail = False
            self.release_state.bundle = zip_path.read_bytes()
            self.release_state.manifest = manifest_path.read_bytes()
        return digest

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

    def lease(self, device_id: str, cause_id: str, bundle_sha256: str | None = None):
        return self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": device_id,
                "causeId": cause_id,
                "bundle_sha256": bundle_sha256 or self.app.zip_sha256,
                "bundle_generation": self.app.store.generation,
            },
        )

    def submit(
        self,
        lease: dict,
        digest: str,
        contributor_id: str,
        bundle_sha256: str | None = None,
    ):
        return self.client.request(
            "POST",
            "/api/boinc/submit",
            {
                "work_unit_id": lease["work_unit_id"],
                "device_id": lease["device_id"],
                "contributor_id": contributor_id,
                "result_sha256": digest,
                "bundle_sha256": bundle_sha256 or self.app.zip_sha256,
                "bundle_generation": lease.get("bundle_generation", self.app.store.generation),
            },
        )

    def test_refresh_while_running_serves_new_consistent_bundle(self) -> None:
        new_sha = self.publish("refresh-slice")
        self.assertNotEqual(new_sha, self.original_sha)
        result = self.app.refresh_bundle()
        self.assertTrue(result["changed"], result)
        self.assertEqual(result["sha256"], new_sha)

        status, health = self.client.request("GET", "/health")
        self.assertEqual(status, 200)
        self.assertTrue(health["ok"])

        status, manifest = self.client.request("GET", "/boinc-manifest.json")
        self.assertEqual(status, 200)
        self.assertEqual(manifest["sha256"], new_sha)
        self.assertEqual(manifest["workload_sha256"], new_sha)
        cause_ids = [cause["id"] for cause in manifest["causes"]]
        self.assertEqual(cause_ids, list(CAUSE_IDS))

        status, blob = self.client.request("GET", "/workloads/pale-blue-dot-workloads.zip")
        self.assertEqual(status, 200)
        self.assertEqual(hashlib.sha256(blob).hexdigest(), new_sha)
        with zipfile.ZipFile(io.BytesIO(blob)) as archive:
            project = json.loads(archive.read("project.json"))
        self.assertEqual(
            project["catalogs"]["lung-cancer"]["tiers"]["1"]["offlineSlices"][0]["id"],
            "refresh-slice",
        )

        status, checksum = self.client.request(
            "GET", "/workloads/pale-blue-dot-workloads.zip.sha256"
        )
        self.assertEqual(checksum.decode("utf-8").strip(), new_sha)

        self.register("dev-a", "contrib-a", "lung-cancer")
        status, lease = self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": "dev-a",
                "causeId": "lung-cancer",
                "bundle_sha256": new_sha,
                "bundle_generation": self.app.store.generation,
            },
        )
        self.assertEqual(status, 200, lease)
        self.assertEqual(lease["bundle_sha256"], new_sha)
        self.assertEqual(lease["payload"]["slice"]["id"], "refresh-slice")

        status, stats = self.client.request("GET", "/api/boinc/stats")
        self.assertEqual(status, 200)
        self.assertEqual(stats["bundle_sha256"], new_sha)
        self.assertEqual({row["cause_id"] for row in stats["causes"]}, set(CAUSE_IDS))

    def test_background_refresh_picks_up_republish_without_restart(self) -> None:
        self.app.refresh_interval_sec = 0.2
        self.app.start_bundle_refresh()
        new_sha = self.publish("background-slice")
        deadline = time.time() + 5
        seen = None
        while time.time() < deadline:
            status, manifest = self.client.request("GET", "/boinc-manifest.json")
            self.assertEqual(status, 200)
            seen = manifest["sha256"]
            if seen == new_sha:
                break
            time.sleep(0.1)
        self.assertEqual(seen, new_sha)
        status, blob = self.client.request("GET", "/workloads/pale-blue-dot-workloads.zip")
        self.assertEqual(hashlib.sha256(blob).hexdigest(), new_sha)

    def test_mismatched_or_failed_refresh_keeps_current_bundle(self) -> None:
        new_sha = self.publish("partial-slice")
        with self.release_state.lock:
            stale_manifest = {
                "sha256": new_sha,
                "bundle": "pale-blue-dot-workloads.zip",
            }
            self.release_state.manifest = json.dumps(stale_manifest).encode("utf-8")
            self.release_state.bundle = self.app.zip_bytes
        result = self.app.refresh_bundle()
        self.assertFalse(result["changed"])
        self.assertIn("mismatch", result["error"])
        status, manifest = self.client.request("GET", "/boinc-manifest.json")
        self.assertEqual(manifest["sha256"], self.original_sha)
        status, blob = self.client.request("GET", "/workloads/pale-blue-dot-workloads.zip")
        self.assertEqual(hashlib.sha256(blob).hexdigest(), self.original_sha)

        with self.release_state.lock:
            self.release_state.fail = True
        result = self.app.refresh_bundle()
        self.assertFalse(result["changed"])
        self.assertTrue(result["error"])
        status, manifest = self.client.request("GET", "/boinc-manifest.json")
        self.assertEqual(manifest["sha256"], self.original_sha)

        self.publish("partial-slice")
        result = self.app.refresh_bundle()
        self.assertTrue(result["changed"], result)
        self.assertEqual(result["sha256"], new_sha)

    def test_quorum_does_not_compare_results_across_bundle_versions(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        self.register("dev-b", "contrib-b", "lung-cancer")
        status, lease_a = self.lease("dev-a", "lung-cancer")
        status_b, lease_b = self.lease("dev-b", "lung-cancer")
        self.assertEqual(status, 200, lease_a)
        self.assertEqual(status_b, 200, lease_b)
        self.assertEqual(lease_a["work_unit_id"], lease_b["work_unit_id"])
        status, first = self.submit(lease_a, DUMMY_A, "contrib-a")
        self.assertEqual(status, 200, first)
        self.assertEqual(first["status"], "awaiting_quorum")

        verified_before = list(self.app.store.ledger_records())
        new_sha = self.publish("quorum-slice")
        result = self.app.refresh_bundle()
        self.assertTrue(result["changed"], result)

        status, rejected = self.submit(lease_b, DUMMY_A, "contrib-b", bundle_sha256=new_sha)
        self.assertEqual(status, 409, rejected)
        self.assertTrue(
            "lease" in rejected["error"] or "bundle mismatch" in rejected["error"],
            rejected,
        )
        self.assertEqual(self.app.store.ledger_records(), verified_before)

        status, lease_a2 = self.lease("dev-a", "lung-cancer")
        status, lease_b2 = self.lease("dev-b", "lung-cancer")
        self.assertEqual(status, 200, lease_b2)
        self.assertEqual(lease_a2["bundle_sha256"], new_sha)
        self.assertEqual(lease_b2["bundle_sha256"], new_sha)
        self.assertEqual(lease_a2["payload"]["slice"]["id"], "quorum-slice")
        self.submit(lease_a2, DUMMY_B, "contrib-a")
        status, verified = self.submit(lease_b2, DUMMY_B, "contrib-b")
        self.assertEqual(status, 200, verified)
        self.assertEqual(verified["status"], "verified")
        records = self.app.store.ledger_records()
        self.assertEqual(len(records), 1)
        self.assertEqual(records[0]["bundle_sha256"], new_sha)
        self.assertEqual(records[0]["result_sha256"], DUMMY_B)

    def test_verified_history_survives_bundle_change(self) -> None:
        self.register("dev-a", "contrib-a", "alzheimers")
        self.register("dev-b", "contrib-b", "alzheimers")
        _, lease_a = self.lease("dev-a", "alzheimers")
        _, lease_b = self.lease("dev-b", "alzheimers")
        for lease, contributor in ((lease_a, "contrib-a"), (lease_b, "contrib-b")):
            self.submit(lease, DUMMY_A, contributor)
        self.assertEqual(len(self.app.store.ledger_records()), 1)
        old_record = self.app.store.ledger_records()[0]
        self.publish("history-slice")
        self.app.refresh_bundle()
        records = self.app.store.ledger_records()
        self.assertEqual(len(records), 1)
        self.assertEqual(records[0]["work_unit_id"], old_record["work_unit_id"])
        self.assertEqual(records[0]["result_sha256"], DUMMY_A)
        self.app.planner.seed_startup()
        status, stats = self.client.request("GET", "/api/boinc/stats")
        self.assertEqual(stats["historical_verified_work_units"], 1)
        self.assertEqual(stats["verified_work_units"], 1)
        alz = next(row for row in stats["causes"] if row["cause_id"] == "alzheimers")
        self.assertGreaterEqual(alz["verified"], 1)
        self.assertEqual(stats["recent_verified"][0]["work_unit_id"], old_record["work_unit_id"])
        status, lease_after = self.lease("dev-a", "alzheimers")
        self.assertEqual(status, 200, lease_after)
        self.assertNotEqual(lease_after["work_unit_id"], old_record["work_unit_id"])

    def test_changed_computation_does_not_carry_verified_results(self) -> None:
        self.register("dev-a", "contrib-a", "alzheimers")
        self.register("dev-b", "contrib-b", "alzheimers")
        _, lease_a = self.lease("dev-a", "alzheimers")
        _, lease_b = self.lease("dev-b", "alzheimers")
        for lease, contributor in ((lease_a, "contrib-a"), (lease_b, "contrib-b")):
            self.submit(lease, DUMMY_A, contributor)
        verified_slice = lease_a["payload"]["slice"]["id"]
        zip_path, manifest_path, digest = _rewrite_bundle(
            self.app.zip_path, self.release_dir, "history-slice"
        )
        with zipfile.ZipFile(zip_path) as archive:
            files = {name: archive.read(name) for name in archive.namelist()}
        project = json.loads(files["project.json"].decode("utf-8"))
        fingerprints = dict(project.get("computeFingerprints") or {})
        fingerprints["alzheimers"] = "ff" * 32
        project["computeFingerprints"] = fingerprints
        files["project.json"] = json.dumps(project).encode("utf-8")
        with zipfile.ZipFile(zip_path, "w") as archive:
            for name, data in files.items():
                archive.writestr(name, data)
        digest = sha256_file(zip_path)
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["sha256"] = digest
        manifest["workload_sha256"] = digest
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        with self.release_state.lock:
            self.release_state.fail = False
            self.release_state.bundle = zip_path.read_bytes()
            self.release_state.manifest = manifest_path.read_bytes()
        result = self.app.refresh_bundle()
        self.assertTrue(result["changed"], result)
        self.app.planner.seed_startup()
        status, stats = self.client.request("GET", "/api/boinc/stats")
        self.assertEqual(status, 200, stats)
        alz = next(row for row in stats["causes"] if row["cause_id"] == "alzheimers")
        self.assertEqual(alz["verified"], 0)
        status, lease_after = self.lease("dev-a", "alzheimers")
        self.assertEqual(status, 200, lease_after)
        self.assertEqual(lease_after["payload"]["slice"]["id"], verified_slice)


class ReviewFixTests(unittest.TestCase):
    def setUp(self) -> None:
        os.environ["PBD_OFFLINE"] = "1"
        os.environ["PBD_DOWNLOAD_ATTEMPTS"] = "1"
        self.tmp = tempfile.TemporaryDirectory()
        self.data_dir = Path(self.tmp.name) / "coord"
        self.app = CoordinatorApp(self.data_dir, lease_ttl_sec=30)
        self.server = serve("127.0.0.1", 0, self.app)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        host, port = self.server.server_address
        self.client = CoordinatorClient(f"http://{host}:{port}")
        self.release_dir = Path(self.tmp.name) / "release"
        self.release_state = _ReleaseState()
        self.release_server, self.release_base = _serve_release(self.release_state)
        self.original_zip = self.app.zip_path.read_bytes()
        self.original_manifest = (self.data_dir / "boinc-manifest.json").read_bytes()
        self.original_sha = self.app.zip_sha256

    def tearDown(self) -> None:
        os.environ.pop("PBD_DOWNLOAD_ATTEMPTS", None)
        self.server.shutdown()
        self.server.server_close()
        self.release_server.shutdown()
        self.release_server.server_close()
        self.app.close()
        self.tmp.cleanup()

    def publish_bytes(self, slice_id: str) -> tuple[bytes, bytes, str]:
        zip_path, manifest_path, digest = _rewrite_bundle(
            self.app.zip_path, self.release_dir, slice_id
        )
        bundle = zip_path.read_bytes()
        manifest = manifest_path.read_bytes()
        with self.release_state.lock:
            self.release_state.fail = False
            self.release_state.bundle = bundle
            self.release_state.manifest = manifest
        return bundle, manifest, digest

    def restart_with_release(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.app.close()
        self.app = CoordinatorApp(
            self.data_dir,
            lease_ttl_sec=30,
            release_manifest_url_override=f"{self.release_base}/boinc-manifest.json",
            release_bundle_url_override=f"{self.release_base}/pale-blue-dot-workloads.zip",
            force_release_bundle=True,
        )
        self.server = serve("127.0.0.1", 0, self.app)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        host, port = self.server.server_address
        self.client = CoordinatorClient(f"http://{host}:{port}")

    def register(self, device_id: str, cause_id: str) -> None:
        status, payload = self.client.request(
            "POST",
            "/api/boinc/register",
            {
                "device_id": device_id,
                "contributor_id": f"contrib-{device_id}",
                "cause_id": cause_id,
                "capabilities": {"cpu": True},
            },
        )
        self.assertEqual(status, 200, payload)

    def test_restart_onto_different_bundle_starts_new_generation(self) -> None:
        self.register("dev-a", "lung-cancer")
        status, lease = self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": "dev-a",
                "causeId": "lung-cancer",
                "bundle_sha256": self.original_sha,
                "bundle_generation": self.app.store.generation,
            },
        )
        self.assertEqual(status, 200, lease)
        old_unit = lease["work_unit_id"]
        _bundle, _manifest, new_sha = self.publish_bytes("restart-slice")
        self.assertNotEqual(new_sha, self.original_sha)
        self.restart_with_release()
        self.assertEqual(self.app.zip_sha256, new_sha)
        status, rejected = self.client.request(
            "POST",
            "/api/boinc/submit",
            {
                "work_unit_id": old_unit,
                "device_id": "dev-a",
                "contributor_id": "contrib-dev-a",
                "result_sha256": DUMMY_A,
                "bundle_sha256": new_sha,
                "bundle_generation": self.app.store.generation,
            },
        )
        self.assertEqual(status, 409, rejected)
        self.register("dev-a", "lung-cancer")
        status, fresh = self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": "dev-a",
                "causeId": "lung-cancer",
                "bundle_sha256": new_sha,
                "bundle_generation": self.app.store.generation,
            },
        )
        self.assertEqual(status, 200, fresh)
        self.assertEqual(fresh["bundle_sha256"], new_sha)
        self.assertEqual(fresh["payload"]["slice"]["id"], "restart-slice")

    def test_pre_pr6_database_stamps_when_disk_bundle_matches(self) -> None:
        self.app.store.close()
        conn = __import__("sqlite3").connect(self.data_dir / "coordinator.sqlite")
        conn.execute("UPDATE work_units SET bundle_sha256 = '' WHERE IFNULL(archived, 0) = 0")
        conn.execute("UPDATE replicas SET bundle_sha256 = ''")
        conn.execute("DELETE FROM coordinator_meta")
        conn.commit()
        conn.close()
        self.store_reopen_same_bundle()
        row = self.app.store._conn.execute(
            "SELECT bundle_sha256 FROM work_units WHERE IFNULL(archived, 0) = 0 LIMIT 1"
        ).fetchone()
        self.assertEqual(row["bundle_sha256"], self.original_sha)
        self.register("dev-a", "lung-cancer")
        status, lease = self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": "dev-a",
                "causeId": "lung-cancer",
                "bundle_sha256": self.original_sha,
                "bundle_generation": self.app.store.generation,
            },
        )
        self.assertEqual(status, 200, lease)

    def store_reopen_same_bundle(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.app.close()
        self.app = CoordinatorApp(self.data_dir, lease_ttl_sec=30)
        self.server = serve("127.0.0.1", 0, self.app)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        host, port = self.server.server_address
        self.client = CoordinatorClient(f"http://{host}:{port}")

    def test_lease_and_submit_require_matching_loaded_bundle(self) -> None:
        self.register("dev-a", "lung-cancer")
        status, missing = self.client.request(
            "POST",
            "/api/boinc/lease",
            {"device_id": "dev-a", "causeId": "lung-cancer"},
        )
        self.assertEqual(status, 409, missing)
        self.assertIn("update the runner", missing["error"])
        status, mismatch = self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": "dev-a",
                "causeId": "lung-cancer",
                "bundle_sha256": "cd" * 32,
            },
        )
        self.assertEqual(status, 409, mismatch)
        self.assertIn("bundle mismatch", mismatch["error"])
        status, lease = self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": "dev-a",
                "causeId": "lung-cancer",
                "bundle_sha256": self.original_sha,
                "bundle_generation": self.app.store.generation,
            },
        )
        self.assertEqual(status, 200, lease)
        status, refused = self.client.request(
            "POST",
            "/api/boinc/submit",
            {
                "work_unit_id": lease["work_unit_id"],
                "device_id": "dev-a",
                "contributor_id": "contrib-dev-a",
                "result_sha256": DUMMY_A,
            },
        )
        self.assertEqual(status, 409, refused)
        self.assertIn("update the runner", refused["error"])
        status, wrong = self.client.request(
            "POST",
            "/api/boinc/submit",
            {
                "work_unit_id": lease["work_unit_id"],
                "device_id": "dev-a",
                "contributor_id": "contrib-dev-a",
                "result_sha256": DUMMY_A,
                "bundle_sha256": "cd" * 32,
            },
        )
        self.assertEqual(status, 409, wrong)
        self.assertIn("bundle mismatch", wrong["error"])
        status, missing_generation = self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": "dev-a",
                "causeId": "lung-cancer",
                "bundle_sha256": self.original_sha,
            },
        )
        self.assertEqual(status, 409, missing_generation)
        self.assertIn("bundle_generation is required", missing_generation["error"])

    def test_retired_planner_thread_cannot_write_new_generation(self) -> None:
        os.environ.pop("PBD_OFFLINE", None)
        started = threading.Event()
        release = threading.Event()

        def slow_count(records, tier):
            started.set()
            release.wait(2)
            return 99

        planner = CatalogPlanner(
            Path(self.tmp.name) / "planner",
            {
                "causes": [{"id": "lung-cancer", "seedOffset": 0}],
                "catalogs": {
                    "lung-cancer": {
                        "maxTier": 2,
                        "tiers": {
                            "1": {"slices": [{"id": "t1"}]},
                            "2": {"records": {"kind": "remote"}, "slices": []},
                        },
                    }
                },
            },
            self.app.store,
        )
        import coordinator.planner as planner_mod

        original = planner_mod.count_remote_catalog
        planner_mod.count_remote_catalog = slow_count
        try:
            planner.seed_startup()
            self.assertTrue(started.wait(2))
            planner.reload_project(
                {
                    "causes": [{"id": "lung-cancer", "seedOffset": 0}],
                    "catalogs": {
                        "lung-cancer": {
                            "maxTier": 1,
                            "tiers": {"1": {"slices": [{"id": "fresh"}]}},
                        }
                    },
                },
                "ef" * 32,
            )
            release.set()
            time.sleep(0.3)
            self.assertNotEqual(planner.tier_counts.get("lung-cancer", {}).get(2), 99)
            self.assertEqual(planner.bundle_sha256, "ef" * 32)
        finally:
            planner_mod.count_remote_catalog = original
            planner.close()
            os.environ["PBD_OFFLINE"] = "1"
            release.set()

    def test_archive_ids_stay_unique_across_repeated_bundle_shas(self) -> None:
        sha_a = self.app.zip_sha256
        bundle_b, manifest_b, sha_b = self.publish_bytes("gen-b")
        self.app.release_manifest_url = f"{self.release_base}/boinc-manifest.json"
        self.app.release_bundle_url = f"{self.release_base}/pale-blue-dot-workloads.zip"
        self.assertTrue(self.app.refresh_bundle()["changed"])
        with self.release_state.lock:
            self.release_state.bundle = self.original_zip
            self.release_state.manifest = self.original_manifest
        result = self.app.refresh_bundle()
        self.assertTrue(result["changed"], result)
        self.assertEqual(self.app.zip_sha256, sha_a)
        _bundle_c, _manifest_c, sha_c = self.publish_bytes("gen-c")
        result = self.app.refresh_bundle()
        self.assertTrue(result["changed"], result)
        self.assertEqual(self.app.zip_sha256, sha_c)
        rows = self.app.store._conn.execute(
            "SELECT work_unit_id FROM work_units WHERE archived = 1"
        ).fetchall()
        ids = [row["work_unit_id"] for row in rows]
        self.assertEqual(len(ids), len(set(ids)))
        self.assertGreaterEqual(len(ids), 3)

    def test_failed_adoption_keeps_current_generation(self) -> None:
        self.app.release_manifest_url = f"{self.release_base}/boinc-manifest.json"
        self.app.release_bundle_url = f"{self.release_base}/pale-blue-dot-workloads.zip"
        _bundle, _manifest, new_sha = self.publish_bytes("fail-slice")
        original = self.app.planner.reload_project
        calls = {"n": 0}

        def boom(project, bundle_sha256):
            calls["n"] += 1
            if calls["n"] == 1:
                raise RuntimeError("planner reload failed")
            return original(project, bundle_sha256)

        self.app.planner.reload_project = boom  # type: ignore[method-assign]
        result = self.app.refresh_bundle()
        self.app.planner.reload_project = original  # type: ignore[method-assign]
        self.assertFalse(result["changed"], result)
        self.assertEqual(self.app.zip_sha256, self.original_sha)
        disk_manifest = json.loads((self.data_dir / "boinc-manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(disk_manifest["sha256"], self.original_sha)
        status, manifest = self.client.request("GET", "/boinc-manifest.json")
        self.assertEqual(manifest["sha256"], self.original_sha)
        self.register("dev-a", "lung-cancer")
        status, lease = self.client.request(
            "POST",
            "/api/boinc/lease",
            {
                "device_id": "dev-a",
                "causeId": "lung-cancer",
                "bundle_sha256": self.original_sha,
                "bundle_generation": self.app.store.generation,
            },
        )
        self.assertEqual(status, 200, lease)
        self.assertNotEqual(new_sha, self.original_sha)
        self.assertFalse((self.data_dir / ".coordinator.sqlite.refresh-backup").exists())

    def test_lease_waits_for_atomic_bundle_switch(self) -> None:
        self.app.release_manifest_url = f"{self.release_base}/boinc-manifest.json"
        self.app.release_bundle_url = f"{self.release_base}/pale-blue-dot-workloads.zip"
        _bundle, _manifest, new_sha = self.publish_bytes("race-slice")
        started = threading.Event()
        release = threading.Event()
        original = self.app.planner.reload_project

        def slow_reload(project, bundle_sha256):
            started.set()
            release.wait(3)
            return original(project, bundle_sha256)

        self.app.planner.reload_project = slow_reload  # type: ignore[method-assign]
        self.register("dev-a", "lung-cancer")
        refresh_result: dict = {}

        def run_refresh() -> None:
            refresh_result.update(self.app.refresh_bundle())

        worker = threading.Thread(target=run_refresh)
        worker.start()
        self.assertTrue(started.wait(3))
        lease_holder: dict = {}

        def run_lease() -> None:
            status, current = self.client.request("GET", "/api/boinc/stats")
            lease_holder["stats_status"] = status
            lease_holder["stats"] = current
            status, payload = self.client.request(
                "POST",
                "/api/boinc/lease",
                {
                    "device_id": "dev-a",
                    "causeId": "lung-cancer",
                    "bundle_sha256": current.get("bundle_sha256"),
                    "bundle_generation": current.get("bundle_generation"),
                },
            )
            lease_holder["status"] = status
            lease_holder["payload"] = payload

        lease_thread = threading.Thread(target=run_lease)
        lease_thread.start()
        time.sleep(0.3)
        self.assertTrue(lease_thread.is_alive())
        release.set()
        worker.join(5)
        lease_thread.join(5)
        self.app.planner.reload_project = original  # type: ignore[method-assign]
        self.assertTrue(refresh_result.get("changed"), refresh_result)
        self.assertEqual(lease_holder.get("status"), 200, lease_holder)
        payload = lease_holder["payload"]
        self.assertEqual(payload["bundle_sha256"], new_sha)
        self.assertEqual(payload["payload"]["slice"]["id"], "race-slice")
        status, manifest = self.client.request("GET", "/boinc-manifest.json")
        self.assertEqual(status, 200)
        self.assertEqual(manifest["sha256"], new_sha)
        self.assertEqual(manifest["bundle_generation"], self.app.store.generation)

    def test_failed_backup_does_not_restore_stale_sqlite(self) -> None:
        self.app.release_manifest_url = f"{self.release_base}/boinc-manifest.json"
        self.app.release_bundle_url = f"{self.release_base}/pale-blue-dot-workloads.zip"
        self.register("dev-keep", "lung-cancer")
        stale = self.data_dir / ".coordinator.sqlite.refresh-backup"
        stale.write_bytes(b"not-a-database")
        _bundle, _manifest, new_sha = self.publish_bytes("backup-slice")

        def boom(dest):
            raise RuntimeError("backup failed")

        self.app.store.backup_sqlite = boom  # type: ignore[method-assign]
        result = self.app.refresh_bundle()
        self.assertFalse(result["changed"], result)
        self.assertEqual(self.app.zip_sha256, self.original_sha)
        self.assertNotEqual(new_sha, self.original_sha)
        row = self.app.store._conn.execute(
            "SELECT device_id FROM volunteers WHERE device_id = ?", ("dev-keep",)
        ).fetchone()
        self.assertIsNotNone(row)
        self.assertFalse(stale.exists())


class DeviceBenchmarkCoordinatorTests(unittest.TestCase):
    def setUp(self) -> None:
        os.environ["PBD_OFFLINE"] = "1"
        self.tmp = tempfile.TemporaryDirectory()
        self.app = CoordinatorApp(Path(self.tmp.name), lease_ttl_sec=1)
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

    def submit(self, device_id: str, score: float, **extra):
        body = {
            "device_id": device_id,
            "score": score,
            "cpuScore": extra.get("cpuScore", score),
            "gpuScore": extra.get("gpuScore", score),
            "cpuModel": extra.get("cpuModel", "Example CPU"),
            "gpuModel": extra.get("gpuModel", "Example GPU"),
            "runnerVersion": extra.get("runnerVersion", "0.1.0"),
            "hostname": extra.get("hostname", "secret-host"),
            "contributor_id": extra.get("contributor_id", "contrib-secret"),
        }
        return self.client.request("POST", "/api/boinc/benchmark", body)

    def test_submit_and_percentile_hide_private_ids(self) -> None:
        status, payload = self.submit("device-aaa", 1000)
        self.assertEqual(status, 200, payload)
        self.assertTrue(payload.get("ok"))
        encoded = json.dumps(payload)
        self.assertNotIn("device-aaa", encoded)
        self.assertNotIn("secret-host", encoded)
        self.assertNotIn("contrib-secret", encoded)
        self.assertNotIn("device_id", payload)
        self.assertNotIn("contributor_id", payload)
        self.assertNotIn("hostname", payload)

        status, few = self.client.request(
            "GET", "/api/boinc/benchmark/percentile?score=1000"
        )
        self.assertEqual(status, 200, few)
        self.assertFalse(few["enoughResults"])
        self.assertIsNone(few["fasterThanPercent"])
        self.assertIn("Not enough device tests", few["message"])
        public = json.dumps(few)
        self.assertNotIn("device-aaa", public)
        self.assertNotIn("secret-host", public)
        self.assertNotIn("contrib-secret", public)

        for index in range(8):
            status, _payload = self.submit(f"device-{index}", 100 + index * 50)
            self.assertEqual(status, 200)
        status, ranked = self.client.request(
            "GET", "/api/boinc/benchmark/percentile?score=1000"
        )
        self.assertEqual(status, 200, ranked)
        self.assertTrue(ranked["enoughResults"])
        self.assertGreaterEqual(ranked["sampleCount"], 8)
        self.assertIsInstance(ranked["fasterThanPercent"], int)
        self.assertIn("Faster than", ranked["message"])
        ranked_text = json.dumps(ranked)
        self.assertNotIn("device-", ranked_text)
        self.assertNotIn("hostname", ranked_text)
        self.assertNotIn("contributor", ranked_text)

    def test_latest_score_replaces_the_same_device(self) -> None:
        self.submit("device-repeat", 200)
        self.submit("device-repeat", 800)
        row = self.app.store._conn.execute(
            "SELECT score FROM device_benchmarks WHERE device_id = ?",
            ("device-repeat",),
        ).fetchone()
        self.assertEqual(float(row["score"]), 800.0)
        count = self.app.store._conn.execute(
            "SELECT COUNT(*) FROM device_benchmarks"
        ).fetchone()[0]
        self.assertEqual(count, 1)

    def test_migration_keeps_existing_volume_rows(self) -> None:
        import sqlite3

        with tempfile.TemporaryDirectory() as raw:
            data_dir = Path(raw)
            db_path = data_dir / "coordinator.sqlite"
            conn = sqlite3.connect(db_path)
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
                ) VALUES (?, ?, ?, ?, ?, ?)
                """,
                ("keep-device", "keep-contrib", "lung-cancer", "{}", 1.0, 1.0),
            )
            conn.commit()
            conn.close()
            store = Store(data_dir, lease_ttl_sec=1, units=[])
            try:
                row = store._conn.execute(
                    "SELECT contributor_id FROM volunteers WHERE device_id = ?",
                    ("keep-device",),
                ).fetchone()
                self.assertEqual(row["contributor_id"], "keep-contrib")
                tables = {
                    item[0]
                    for item in store._conn.execute(
                        "SELECT name FROM sqlite_master WHERE type = 'table'"
                    )
                }
                self.assertIn("device_benchmarks", tables)
                self.assertIn("volunteers", tables)
            finally:
                store.close()

    def test_rejects_invalid_score(self) -> None:
        status, payload = self.client.request(
            "POST",
            "/api/boinc/benchmark",
            {"device_id": "bad-device", "score": -4},
        )
        self.assertEqual(status, 400, payload)


if __name__ == "__main__":
    unittest.main()
