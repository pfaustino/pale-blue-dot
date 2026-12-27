#!/usr/bin/env python3
"""End-to-end tests for the Phase 1 coordinator."""

from __future__ import annotations

import hashlib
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
from coordinator.workloads import CAUSE_IDS, seed_units_from_project, sha256_file  # noqa: E402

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

    def lease(self, device_id: str, cause_id: str):
        return self.client.request(
            "POST",
            "/api/boinc/lease",
            {"device_id": device_id, "causeId": cause_id},
        )

    def submit(self, lease: dict, digest: str, contributor_id: str):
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
        self.assertNotEqual(first["work_unit_id"], second["work_unit_id"])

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
        self.assertGreaterEqual(len(leased), 1)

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

        store = Store(Path(self.tmp.name), lease_ttl_sec=1, units=self.app.units + [extra])
        after = store.stats()["total_work_units"]
        store.close()
        self.assertEqual(after, before + 1)
        self.app.store = Store(Path(self.tmp.name), lease_ttl_sec=1, units=self.app.units)


class OnlineCoordinatorTests(unittest.TestCase):
    def test_live_catalog_seeds_online_slices_for_all_causes(self) -> None:
        os.environ.pop("PBD_OFFLINE", None)
        tmp = tempfile.TemporaryDirectory()
        started = time.time()
        app = CoordinatorApp(Path(tmp.name), lease_ttl_sec=120)
        startup = time.time() - started
        try:
            self.assertLess(startup, 20, f"coordinator init took {startup:.2f}s")
            self.assertTrue(app.wait_for_catalog(180), app.store.catalog_error)
            stats = app.store.stats()
            by_cause = {row["cause_id"]: row["total"] for row in stats["causes"]}
            for cause_id in CAUSE_IDS:
                self.assertGreater(by_cause.get(cause_id, 0), 0, cause_id)
            self.assertGreater(by_cause["epilepsy"], 831)
            self.assertFalse(stats["catalog_expanding"])
            self.assertTrue(stats["catalog_ready"])
            self.assertGreaterEqual(by_cause["lung-cancer"], 20)
            self.assertGreaterEqual(by_cause["parkinsons"], 471)
            # Production must not silently substitute offline fixture slices.
            lease_units = seed_units_from_project(app.project, offline=False)
            epilepsy = [unit for unit in lease_units if unit["cause_id"] == "epilepsy"]
            self.assertTrue(any(unit["payload"]["tier"] >= 3 for unit in epilepsy))
            offline_ids = {
                "chb01/chb01_03.edf",
                "chb01/chb01_04.edf",
            }
            live_ids = {unit["payload"]["slice_id"] for unit in epilepsy if unit["payload"]["tier"] == 1}
            self.assertGreater(len(live_ids), len(offline_ids))
            print("online leasable units:", json.dumps(by_cause, sort_keys=True))
        finally:
            app.close()
            tmp.cleanup()
            os.environ["PBD_OFFLINE"] = "1"


if __name__ == "__main__":
    unittest.main()
