#!/usr/bin/env python3
from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "gateway"))

from hash_job import expected_from_input, sweep_digest  # noqa: E402


SAMPLE = (ROOT / "experiment" / "sample-input.txt").read_text(encoding="utf-8")


class HashJobTests(unittest.TestCase):
    def test_digest_is_stable(self) -> None:
        a = sweep_digest("pale-blue-dot", 0, 1000)
        b = sweep_digest("pale-blue-dot", 0, 1000)
        self.assertEqual(a, b)
        self.assertEqual(len(a), 64)

    def test_digest_changes_with_seed(self) -> None:
        a = sweep_digest("pale-blue-dot", 0, 10)
        b = sweep_digest("other", 0, 10)
        self.assertNotEqual(a, b)

    def test_native_app_matches_reference(self) -> None:
        expected = expected_from_input(SAMPLE)
        with tempfile.TemporaryDirectory() as tmp:
            in_path = Path(tmp) / "in"
            out_path = Path(tmp) / "out"
            in_path.write_text(SAMPLE, encoding="utf-8")
            subprocess.check_call(
                [
                    sys.executable,
                    str(ROOT / "experiment" / "hash_sweep.py"),
                    "--in",
                    str(in_path),
                    "--out",
                    str(out_path),
                ]
            )
            text = out_path.read_text(encoding="utf-8")
        self.assertIn(f"digest={expected['digest']}", text)

    def test_container_copy_matches_native(self) -> None:
        native = (ROOT / "experiment" / "hash_sweep.py").read_text(encoding="utf-8")
        packaged = (ROOT / "experiment" / "container" / "hash_sweep.py").read_text(
            encoding="utf-8"
        )
        self.assertEqual(native, packaged)


if __name__ == "__main__":
    unittest.main()
