"""Admin authentication and the self-contained /admin dashboard page."""

from __future__ import annotations

import hashlib
import hmac
import os
import threading
import time
from pathlib import Path

ADMIN_HTML_PATH = Path(__file__).with_name("admin.html")
ADMIN_TOKEN_ENV = "PBD_ADMIN_TOKEN"
FAILED_ATTEMPT_LIMIT = 10
FAILED_ATTEMPT_WINDOW_SEC = 60.0


def configured_admin_token() -> str:
    return (os.environ.get(ADMIN_TOKEN_ENV) or "").strip()


def tokens_match(provided: str, expected: str) -> bool:
    left = hashlib.sha256(provided.encode("utf-8")).digest()
    right = hashlib.sha256(expected.encode("utf-8")).digest()
    return hmac.compare_digest(left, right)


def bearer_token(header_value: str | None) -> str:
    raw = (header_value or "").strip()
    if len(raw) < 8 or raw[:7].lower() != "bearer ":
        return ""
    return raw[7:].strip()


class FailedAuthLimiter:
    """In-memory limit on failed admin auth attempts. Does not record client addresses."""

    def __init__(
        self,
        max_failures: int = FAILED_ATTEMPT_LIMIT,
        window_sec: float = FAILED_ATTEMPT_WINDOW_SEC,
    ):
        self.max_failures = max_failures
        self.window_sec = window_sec
        self._lock = threading.Lock()
        self._failures: list[float] = []

    def _prune(self, now: float) -> None:
        cutoff = now - self.window_sec
        self._failures = [stamp for stamp in self._failures if stamp >= cutoff]

    def blocked(self) -> bool:
        now = time.time()
        with self._lock:
            self._prune(now)
            return len(self._failures) >= self.max_failures

    def record_failure(self) -> None:
        now = time.time()
        with self._lock:
            self._prune(now)
            self._failures.append(now)

    def retry_after_sec(self) -> int:
        now = time.time()
        with self._lock:
            self._prune(now)
            if not self._failures:
                return int(self.window_sec)
            oldest = min(self._failures)
            remaining = self.window_sec - (now - oldest)
            return max(1, int(remaining) + 1)


def load_admin_html() -> bytes:
    return ADMIN_HTML_PATH.read_bytes()
