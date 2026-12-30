"""Verified result documents: upload decoding, public rows, and the /results page."""

from __future__ import annotations

import base64
import csv
import gzip
import hashlib
import io
import json
import threading
import time
from pathlib import Path
from typing import Any, Iterable

from coordinator.store import CoordinatorError
from coordinator.workloads import record_tier, unit_labels

RESULT_MAX_BYTES = 2 * 1024 * 1024
JSON_BODY_MAX_BYTES = 4 * 1024 * 1024
NEEDED_BATCH_MAX = 200
RESULT_UPLOAD_MAX_PER_SEC = 20
RESULT_NEEDED_MAX_PER_SEC = 30
LIST_DEFAULT_LIMIT = 50
LIST_MAX_LIMIT = 200
EXPORT_PAGE_SIZE = 100
CAUSES_CACHE_SEC = 5.0
EXPORT_WINDOW_SEC = 600.0
EXPORT_MAX_PER_CLIENT = 6
EXPORT_MAX_CONCURRENT = 2

RESULTS_HTML_PATH = Path(__file__).with_name("results.html")

PUBLIC_ROW_KEYS = (
    "work_unit_id",
    "cause",
    "tier",
    "dataset",
    "study_title",
    "license",
    "slice_id",
    "slice_range",
    "verified_sha256",
    "verified_at",
    "agreeing_devices",
    "compute_lanes",
    "result_url",
)

PII_KEYS = (
    "device_id",
    "contributor_id",
    "hostname",
    "gpu_name",
    "client_id",
    "clientId",
)


def load_results_html() -> bytes:
    return RESULTS_HTML_PATH.read_bytes()


def decode_result_upload(body: dict[str, Any]) -> bytes | None:
    """Return uncompressed result bytes, or None when the client sent only a hash."""
    gzip_b64 = body.get("result_gzip_b64")
    raw_b64 = body.get("result_b64")
    if gzip_b64 in (None, "") and raw_b64 in (None, ""):
        return None
    encoding = str(body.get("result_encoding") or "").strip().lower()
    if gzip_b64 not in (None, ""):
        blob_b64 = gzip_b64
        if not encoding:
            encoding = "gzip+base64"
    else:
        blob_b64 = raw_b64
        if not encoding:
            encoding = "base64"
    if not isinstance(blob_b64, str):
        raise CoordinatorError(400, "result upload must be a base64 string")
    if len(blob_b64) > JSON_BODY_MAX_BYTES:
        raise CoordinatorError(
            413,
            f"result upload exceeds the {RESULT_MAX_BYTES} byte limit",
        )
    try:
        blob = base64.b64decode(blob_b64.encode("ascii"), validate=True)
    except (ValueError, UnicodeEncodeError) as exc:
        raise CoordinatorError(400, "result upload is not valid base64") from exc
    if encoding in ("gzip", "gzip+base64"):
        try:
            data = gzip.decompress(blob)
        except OSError as exc:
            raise CoordinatorError(400, "result upload is not valid gzip") from exc
    elif encoding in ("base64", "identity", "raw"):
        data = blob
    else:
        raise CoordinatorError(400, "unsupported result_encoding")
    if len(data) > RESULT_MAX_BYTES:
        raise CoordinatorError(
            413,
            f"result document exceeds the {RESULT_MAX_BYTES} byte limit",
        )
    if not data:
        raise CoordinatorError(400, "result document is empty")
    return data


def verify_result_bytes(data: bytes, expected_sha256: str) -> str:
    digest = hashlib.sha256(data).hexdigest()
    expected = (expected_sha256 or "").strip().lower()
    if digest != expected:
        raise CoordinatorError(400, "uploaded result bytes do not match result_sha256")
    return digest


def compress_result(data: bytes) -> bytes:
    return gzip.compress(data, compresslevel=6)


def decompress_result(blob: bytes, encoding: str) -> bytes:
    kind = (encoding or "gzip").strip().lower()
    if kind in ("gzip", "gzip+base64"):
        return gzip.decompress(blob)
    return blob


def parse_result_document(data: bytes) -> Any:
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        return {"encoding": "binary", "bytes": len(data)}
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        return text


def slice_fields(payload: dict[str, Any]) -> tuple[str, str]:
    slice_obj = payload.get("slice") if isinstance(payload.get("slice"), dict) else {}
    slice_id = str(payload.get("slice_id") or slice_obj.get("id") or "").strip()
    slice_range = ""
    start = slice_obj.get("start", payload.get("start"))
    end = slice_obj.get("end", payload.get("end"))
    if start is not None or end is not None:
        slice_range = f"{start if start is not None else ''}-{end if end is not None else ''}"
    elif slice_obj.get("index") is not None and slice_obj.get("total") is not None:
        slice_range = f"{slice_obj.get('index')}/{slice_obj.get('total')}"
    elif slice_obj.get("progress"):
        slice_range = str(slice_obj.get("progress"))
    elif slice_obj.get("label"):
        slice_range = str(slice_obj.get("label"))
    return slice_id, slice_range


def public_result_row(
    *,
    project: dict[str, Any],
    work_unit_id: str,
    cause_id: str,
    payload: dict[str, Any],
    verified_sha256: str,
    verified_at: float | None,
    agreeing_devices: int,
    compute_lanes: list[str],
    result_url: str,
    result: Any | None = None,
    include_result: bool = False,
) -> dict[str, Any]:
    labels = unit_labels(
        project,
        cause_id,
        {
            "work_unit_id": work_unit_id,
            "slice": payload.get("slice"),
            "tier": payload.get("tier"),
            "dataset": payload.get("dataset"),
            "license": payload.get("license"),
            "studyTitle": payload.get("studyTitle"),
        },
    )
    slice_id, slice_range = slice_fields(payload)
    row = {
        "work_unit_id": work_unit_id,
        "cause": cause_id,
        "tier": labels.get("tier") or record_tier(payload),
        "dataset": labels.get("dataset") or "",
        "study_title": labels.get("studyTitle") or "",
        "license": labels.get("license") or "",
        "slice_id": slice_id,
        "slice_range": slice_range,
        "verified_sha256": verified_sha256,
        "verified_at": verified_at,
        "agreeing_devices": int(agreeing_devices),
        "compute_lanes": list(compute_lanes),
        "result_url": result_url,
    }
    if include_result:
        row["result"] = result
    return row


def csv_header() -> str:
    buf = io.StringIO()
    writer = csv.writer(buf, lineterminator="\n")
    writer.writerow(
        [
            "work_unit_id",
            "cause",
            "tier",
            "dataset",
            "study_title",
            "license",
            "slice_id",
            "slice_range",
            "verified_sha256",
            "verified_at",
            "agreeing_devices",
            "compute_lanes",
            "result_url",
            "result_json",
        ]
    )
    return buf.getvalue()


def csv_row(row: dict[str, Any], include_result: bool) -> str:
    buf = io.StringIO()
    writer = csv.writer(buf, lineterminator="\n")
    result_json = ""
    if include_result and "result" in row:
        result_json = json.dumps(row["result"], sort_keys=True, separators=(",", ":"))
    writer.writerow(
        [
            row.get("work_unit_id") or "",
            row.get("cause") or "",
            row.get("tier") if row.get("tier") is not None else "",
            row.get("dataset") or "",
            row.get("study_title") or "",
            row.get("license") or "",
            row.get("slice_id") or "",
            row.get("slice_range") or "",
            row.get("verified_sha256") or "",
            row.get("verified_at") if row.get("verified_at") is not None else "",
            row.get("agreeing_devices") if row.get("agreeing_devices") is not None else "",
            " ".join(row.get("compute_lanes") or []),
            row.get("result_url") or "",
            result_json,
        ]
    )
    return buf.getvalue()


def ndjson_row(row: dict[str, Any]) -> str:
    return json.dumps(row, sort_keys=True, separators=(",", ":")) + "\n"


def contains_pii(payload: Any) -> bool:
    raw = json.dumps(payload, sort_keys=True)
    for key in PII_KEYS:
        if f'"{key}"' in raw:
            return True
    return False


class ResultsCache:
    def __init__(self, ttl_sec: float = CAUSES_CACHE_SEC):
        self.ttl_sec = ttl_sec
        self._lock = threading.Lock()
        self._value: dict[str, Any] | None = None
        self._at = 0.0

    def get(self) -> dict[str, Any] | None:
        with self._lock:
            if self._value is None:
                return None
            if time.time() - self._at >= self.ttl_sec:
                return None
            return dict(self._value)

    def set(self, value: dict[str, Any]) -> None:
        with self._lock:
            self._value = dict(value)
            self._at = time.time()

    def invalidate(self) -> None:
        with self._lock:
            self._value = None
            self._at = 0.0


class RateLimiter:
    """Simple sliding-window limiter for backfill uploads and needed queries."""

    def __init__(self, max_per_sec: int):
        self.max_per_sec = max(1, int(max_per_sec))
        self._lock = threading.Lock()
        self._hits: list[float] = []

    def check(self) -> None:
        now = time.time()
        with self._lock:
            self._hits = [stamp for stamp in self._hits if now - stamp < 1.0]
            if len(self._hits) >= self.max_per_sec:
                raise CoordinatorError(429, "result upload rate limit exceeded")
            self._hits.append(now)


class ExportLimiter:
    """Cap concurrent and per-client result exports so they cannot pin the coordinator."""

    def __init__(
        self,
        max_concurrent: int = EXPORT_MAX_CONCURRENT,
        max_per_client: int = EXPORT_MAX_PER_CLIENT,
        window_sec: float = EXPORT_WINDOW_SEC,
    ):
        self.max_concurrent = max_concurrent
        self.max_per_client = max_per_client
        self.window_sec = window_sec
        self._lock = threading.Lock()
        self._active = 0
        self._hits: dict[str, list[float]] = {}

    def acquire(self, client_key: str) -> None:
        now = time.time()
        key = (client_key or "unknown").strip() or "unknown"
        with self._lock:
            if self._active >= self.max_concurrent:
                raise CoordinatorError(429, "too many result exports in progress")
            stamps = [stamp for stamp in self._hits.get(key, []) if now - stamp < self.window_sec]
            if len(stamps) >= self.max_per_client:
                raise CoordinatorError(429, "result export rate limit exceeded")
            stamps.append(now)
            self._hits[key] = stamps
            self._active += 1

    def release(self) -> None:
        with self._lock:
            self._active = max(0, self._active - 1)


def client_key_from_handler(handler: Any) -> str:
    forwarded = (handler.headers.get("X-Forwarded-For") or "").split(",")[0].strip()
    if forwarded:
        return forwarded
    host = handler.client_address[0] if getattr(handler, "client_address", None) else ""
    return str(host or "unknown")


def iter_export_chunks(rows: Iterable[dict[str, Any]], fmt: str, include_result: bool) -> Iterable[bytes]:
    if fmt == "csv":
        yield csv_header().encode("utf-8")
        for row in rows:
            yield csv_row(row, include_result).encode("utf-8")
        return
    for row in rows:
        yield ndjson_row(row).encode("utf-8")
