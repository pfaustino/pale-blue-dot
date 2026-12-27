#!/usr/bin/env python3
"""End-to-end tests for the Phase 1 coordinator."""

from __future__ import annotations

import hashlib
import json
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
from coordinator.workloads import sha256_file  # noqa: E402
from experiment.hash_sweep import format_output, sweep_digest  # noqa: E402


def result_sha_for_payload(payload: dict) -> str:
    digest = sweep_digest(payload["seed"], int(payload["start"]), int(payload["count"]))
    text = format_output(payload["seed"], int(payload["start"]), int(payload["count"]), digest)
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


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
            with urllib.request.urlopen(req, timeout=5) as resp:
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
        self.app.store.close()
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

        status, blob = self.client.request("GET", "/workloads/pale-blue-dot-workloads.zip")
        self.assertEqual(status, 200)
        self.assertEqual(hashlib.sha256(blob).hexdigest(), self.app.zip_sha256)

        status, checksum = self.client.request(
            "GET", "/workloads/pale-blue-dot-workloads.zip.sha256"
        )
        self.assertEqual(status, 200)
        self.assertEqual(checksum.decode("utf-8").strip(), self.app.zip_sha256)
        self.assertEqual(sha256_file(self.app.zip_path), self.app.zip_sha256)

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

        digest = result_sha_for_payload(lease_a["payload"])
        status, first = self.submit(lease_a, digest, "contrib-a")
        self.assertEqual(status, 200, first)
        self.assertEqual(first["status"], "awaiting_quorum")
        status, second = self.submit(lease_b, digest, "contrib-b")
        self.assertEqual(status, 200, second)
        self.assertEqual(second["status"], "verified")
        self.assertEqual(second["result_sha256"], digest)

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
        good = result_sha_for_payload(lease_a["payload"])
        bad = "ab" * 32
        self.submit(lease_a, good, "contrib-a")
        status, mismatch = self.submit(lease_b, bad, "contrib-b")
        self.assertEqual(status, 200, mismatch)
        self.assertEqual(mismatch["status"], "tiebreak")

        status, lease_c = self.lease("dev-c", "alzheimers")
        self.assertEqual(status, 200, lease_c)
        self.assertEqual(lease_c["work_unit_id"], lease_a["work_unit_id"])
        self.assertEqual(lease_c["replica_slot"], 3)
        status, verified = self.submit(lease_c, good, "contrib-c")
        self.assertEqual(status, 200, verified)
        self.assertEqual(verified["status"], "verified")
        record = self.app.store.ledger_records()[-1]
        contributors = {row["contributor_id"] for row in record["replicas"]}
        self.assertEqual(contributors, {"contrib-a", "contrib-c"})

    def test_lease_expiry_reassigns_replica(self) -> None:
        self.register("dev-a", "contrib-a", "ocean-modeling")
        self.register("dev-b", "contrib-b", "ocean-modeling")
        status, lease_a = self.lease("dev-a", "ocean-modeling")
        self.assertEqual(status, 200, lease_a)
        time.sleep(1.2)
        status, lease_b = self.lease("dev-b", "ocean-modeling")
        self.assertEqual(status, 200, lease_b)
        self.assertEqual(lease_b["work_unit_id"], lease_a["work_unit_id"])
        self.assertEqual(lease_b["replica_slot"], lease_a["replica_slot"])
        status, expired = self.submit(lease_a, "cd" * 32, "contrib-a")
        self.assertEqual(status, 409, expired)

    def test_stay_on_cause_rejects_other_cause(self) -> None:
        self.register("dev-a", "contrib-a", "lung-cancer")
        status, payload = self.lease("dev-a", "alzheimers")
        self.assertEqual(status, 409, payload)
        self.assertIn("stay-on-cause", payload["error"])
        status, lease = self.lease("dev-a", "lung-cancer")
        self.assertEqual(status, 200, lease)
        self.assertEqual(lease["cause_id"], "lung-cancer")


if __name__ == "__main__":
    unittest.main()
