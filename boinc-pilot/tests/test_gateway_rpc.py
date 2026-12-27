#!/usr/bin/env python3
from __future__ import annotations

import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "gateway"))
sys.path.insert(0, str(ROOT / "tests"))

from boinc_rpc import BoincGateway, quorum_status  # noqa: E402
from mock_boinc_server import AUTH, OUTPUT, start_mock  # noqa: E402


class GatewayRpcTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.server, cls.url = start_mock()

    @classmethod
    def tearDownClass(cls) -> None:
        cls.server.shutdown()
        cls.server.server_close()

    def test_lookup_submit_quorum_and_download(self) -> None:
        gw = BoincGateway(self.url)
        auth = gw.lookup_account("submitter@palebluedot.local", "pilot-submitter")
        self.assertEqual(auth, AUTH)
        batch_id = gw.create_batch("hash_sweep", "unit-test-batch")
        self.assertEqual(batch_id, 7)
        gw.submit_inline_job(
            app_name="hash_sweep",
            batch_id=batch_id,
            job_name="unit-wu",
            files=[("job.xml", "<job_desc/>"), ("in", "seed=x\ncount=1\n")],
            input_template="<input_template/>",
            output_template="<output_template/>",
        )
        batch = gw.query_batch(batch_id, job_details=True)
        status = quorum_status(batch, min_quorum=2)
        self.assertTrue(status["verified"])
        data = gw.download_canonical_output(batch_id)
        self.assertEqual(data.decode("utf-8"), OUTPUT)

    def test_passwd_hash_is_md5_of_password_plus_lower_email(self) -> None:
        from boinc_rpc import passwd_hash
        import hashlib

        email = "Submitter@PaleBlueDot.local"
        password = "pilot-submitter"
        expect = hashlib.md5((password + email.lower()).encode("utf-8")).hexdigest()
        self.assertEqual(passwd_hash(email, password), expect)


if __name__ == "__main__":
    unittest.main()
