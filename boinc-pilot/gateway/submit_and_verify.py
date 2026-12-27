#!/usr/bin/env python3
"""Submit one hash-sweep unit through BOINC's science-gateway RPCs and verify it.

The script authenticates as a submitter, creates a batch, submits an inline
job, polls until the bitwise validator records a canonical instance, downloads
that output, and checks the digest against a local recomputation.
"""

from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path

from boinc_rpc import BoincGateway, BoincRpcError, first_job, quorum_status
from hash_job import expected_from_input, parse_kv, result_sha256

HERE = Path(__file__).resolve().parent
EXPERIMENT = HERE.parent / "experiment"


def wait_for_quorum(
    gateway: BoincGateway,
    batch_id: int,
    timeout_s: int,
    poll_s: float,
    min_quorum: int,
) -> dict:
    deadline = time.time() + timeout_s
    last = {}
    while time.time() < deadline:
        batch = gateway.query_batch(batch_id, job_details=True)
        last = quorum_status(batch, min_quorum=min_quorum)
        print(json.dumps({"poll": last}, sort_keys=True), flush=True)
        if last["verified"]:
            return last
        if last["job_status"] == "error":
            raise BoincRpcError("job entered error state", last)
        time.sleep(poll_s)
    raise BoincRpcError(f"timed out after {timeout_s}s waiting for quorum", last)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--url", default="http://boinc.local/pbd/")
    parser.add_argument("--email", default="submitter@palebluedot.local")
    parser.add_argument("--password", default="pilot-submitter")
    parser.add_argument("--app", default="hash_sweep")
    parser.add_argument("--input", type=Path, default=EXPERIMENT / "sample-input.txt")
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--poll", type=float, default=5.0)
    parser.add_argument("--min-quorum", type=int, default=2)
    parser.add_argument("--out", type=Path, default=None)
    args = parser.parse_args(argv)

    input_text = args.input.read_text(encoding="utf-8")
    expected = expected_from_input(input_text)
    job_xml = (EXPERIMENT / "job.xml").read_text(encoding="utf-8")
    wu_template = (EXPERIMENT / "hash_sweep_in").read_text(encoding="utf-8")
    result_template = (EXPERIMENT / "hash_sweep_out").read_text(encoding="utf-8")

    gateway = BoincGateway(args.url)
    try:
        gateway.lookup_account(args.email, args.password)
        batch_name = f"pbd-pilot-{int(time.time())}"
        batch_id = gateway.create_batch(args.app, batch_name)
        job_name = f"{batch_name}-wu0"
        gateway.submit_inline_job(
            app_name=args.app,
            batch_id=batch_id,
            job_name=job_name,
            files=[("job.xml", job_xml), ("in", input_text)],
            input_template=wu_template,
            output_template=result_template,
        )
        status = wait_for_quorum(
            gateway, batch_id, args.timeout, args.poll, args.min_quorum
        )
        raw = gateway.download_canonical_output(batch_id)
        text = raw.decode("utf-8")
        got = parse_kv(text)
        digest_ok = got.get("digest") == expected["digest"]
        report = {
            "project_url": args.url,
            "batch_id": batch_id,
            "job_name": first_job(gateway.query_batch(batch_id)).get("name"),
            "quorum": status,
            "expected_digest": expected["digest"],
            "returned_digest": got.get("digest"),
            "result_sha256": result_sha256(text),
            "match": digest_ok,
            "output": text,
        }
        rendered = json.dumps(report, indent=2, sort_keys=True)
        print(rendered)
        if args.out:
            args.out.write_text(rendered + "\n", encoding="utf-8")
        return 0 if digest_ok else 1
    except BoincRpcError as exc:
        print(f"science-gateway failed: {exc}", file=sys.stderr)
        if exc.payload is not None:
            print(json.dumps(exc.payload, indent=2, default=str), file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
