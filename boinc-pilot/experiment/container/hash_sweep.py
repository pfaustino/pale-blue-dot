#!/usr/bin/env python3
"""Deterministic hash-sweep work unit.

Reads a small key=value input file, walks a bounded integer range, and writes
a SHA-256 digest. Same input always produces the same output, so BOINC's
bitwise validator can compare replicas exactly.
"""

from __future__ import annotations

import argparse
import hashlib
import sys
from pathlib import Path


def parse_input(text: str) -> dict[str, str]:
    values: dict[str, str] = {}
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if "=" not in line:
            raise ValueError(f"bad input line: {raw!r}")
        key, value = line.split("=", 1)
        values[key.strip()] = value.strip()
    return values


def sweep_digest(seed: str, start: int, count: int) -> str:
    if count < 1:
        raise ValueError("count must be >= 1")
    if start < 0:
        raise ValueError("start must be >= 0")
    acc = hashlib.sha256()
    acc.update(seed.encode("utf-8"))
    for i in range(start, start + count):
        step = hashlib.sha256(f"{seed}:{i}".encode("utf-8")).digest()
        acc.update(b"|")
        acc.update(str(i).encode("ascii"))
        acc.update(b":")
        acc.update(step)
    return acc.hexdigest()


def format_output(seed: str, start: int, count: int, digest: str) -> str:
    return (
        f"seed={seed}\n"
        f"start={start}\n"
        f"count={count}\n"
        f"digest={digest}\n"
    )


def run_files(in_path: Path, out_path: Path) -> str:
    values = parse_input(in_path.read_text(encoding="utf-8"))
    seed = values["seed"]
    start = int(values.get("start", "0"))
    count = int(values["count"])
    digest = sweep_digest(seed, start, count)
    out_path.write_text(format_output(seed, start, count, digest), encoding="utf-8")
    return digest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--in", dest="in_path", default="in")
    parser.add_argument("--out", dest="out_path", default="out")
    args = parser.parse_args(argv)
    try:
        run_files(Path(args.in_path), Path(args.out_path))
    except Exception as exc:  # noqa: BLE001 — work unit must fail loudly
        print(f"hash_sweep failed: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
