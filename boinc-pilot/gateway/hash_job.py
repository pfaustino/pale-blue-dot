"""Local reference implementation of the hash-sweep work unit."""

from __future__ import annotations

import hashlib
from pathlib import Path


def parse_kv(text: str) -> dict[str, str]:
    values: dict[str, str] = {}
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if "=" not in line:
            raise ValueError(f"bad line: {raw!r}")
        key, value = line.split("=", 1)
        values[key.strip()] = value.strip()
    return values


def sweep_digest(seed: str, start: int, count: int) -> str:
    if count < 1:
        raise ValueError("count must be >= 1")
    acc = hashlib.sha256()
    acc.update(seed.encode("utf-8"))
    for i in range(start, start + count):
        step = hashlib.sha256(f"{seed}:{i}".encode("utf-8")).digest()
        acc.update(b"|")
        acc.update(str(i).encode("ascii"))
        acc.update(b":")
        acc.update(step)
    return acc.hexdigest()


def expected_from_input(text: str) -> dict[str, str]:
    values = parse_kv(text)
    seed = values["seed"]
    start = int(values.get("start", "0"))
    count = int(values["count"])
    digest = sweep_digest(seed, start, count)
    return {
        "seed": seed,
        "start": str(start),
        "count": str(count),
        "digest": digest,
    }


def result_sha256(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def load_input(path: Path) -> str:
    return path.read_text(encoding="utf-8")
