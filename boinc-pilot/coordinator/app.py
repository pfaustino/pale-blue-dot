"""HTTP front for the Phase 1 coordinator."""

from __future__ import annotations

import json
import os
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

from coordinator.catalog import (
    apply_cached_catalogs,
    expand_live_catalogs,
    load_cached_catalogs,
    save_cached_catalogs,
)
from coordinator.store import CoordinatorError, Store
from coordinator.workloads import (
    BUNDLE_NAME,
    manifest_dict,
    pack_universal_loader,
    seed_units_from_project,
)


class CoordinatorApp:
    def __init__(
        self,
        data_dir: Path,
        lease_ttl_sec: int = 120,
        public_base_url: str = "",
        upstream_manifest_url: str = "",
    ):
        self.data_dir = data_dir
        self.public_base_url = public_base_url.rstrip("/")
        self.upstream_manifest_url = upstream_manifest_url
        packed = pack_universal_loader(data_dir)
        self.zip_path = packed["bundle_path"]
        self.zip_sha256 = packed["sha256"]
        self.packed_manifest = packed["manifest"]
        self.project = packed["project"]
        cached = load_cached_catalogs(data_dir)
        if cached:
            apply_cached_catalogs(self.project, cached)
            self._mark_cached_tiers(self.project)
        self.units = seed_units_from_project(self.project)
        self.store = Store(
            data_dir,
            lease_ttl_sec=lease_ttl_sec,
            units=self.units,
        )
        (data_dir / f"{BUNDLE_NAME}.sha256").write_text(
            self.zip_sha256 + "\n", encoding="utf-8"
        )
        self._expand_stop = threading.Event()
        self._expand_thread: threading.Thread | None = None
        if os.environ.get("PBD_OFFLINE") != "1":
            self.store.catalog_expanding = True
            self.store.catalog_ready = bool(cached)
            self._expand_thread = threading.Thread(
                target=self._expand_catalogs_forever,
                name="catalog-expand",
                daemon=True,
            )
            self._expand_thread.start()

    def _mark_cached_tiers(self, project: dict[str, Any]) -> None:
        for catalog in (project.get("catalogs") or {}).values():
            if not isinstance(catalog, dict):
                continue
            for spec in (catalog.get("tiers") or {}).values():
                if isinstance(spec, dict) and spec.get("records") and spec.get("slices"):
                    spec["from_cache"] = True

    def _expand_catalogs_forever(self) -> None:
        while not self._expand_stop.is_set():
            try:
                expanded = expand_live_catalogs(json.loads(json.dumps(self.project)))
                errors = expanded.get("catalog_expand_errors") or []
                self._mark_cached_tiers(expanded)
                for catalog in (expanded.get("catalogs") or {}).values():
                    if not isinstance(catalog, dict):
                        continue
                    for spec in (catalog.get("tiers") or {}).values():
                        if isinstance(spec, dict) and spec.get("records") and spec.get("slices"):
                            spec["from_cache"] = True
                units = seed_units_from_project(expanded)
                self.store.add_units(units)
                save_cached_catalogs(self.data_dir, expanded.get("catalogs") or {})
                self.project = expanded
                self.units = units
                self.store.catalog_error = "; ".join(errors) if errors else None
                self.store.catalog_ready = not errors
                self.store.catalog_expanding = bool(errors)
                if not errors:
                    return
            except Exception as exc:  # noqa: BLE001 - keep serving existing units
                self.store.catalog_error = str(exc)
                self.store.catalog_expanding = True
                self.store.catalog_ready = False
            self._expand_stop.wait(15)

    def wait_for_catalog(self, timeout: float = 180) -> bool:
        deadline = time.time() + timeout
        while time.time() < deadline:
            if self.store.catalog_ready and not self.store.catalog_expanding:
                return True
            time.sleep(0.2)
        return self.store.catalog_ready

    def close(self) -> None:
        self._expand_stop.set()
        if self._expand_thread is not None:
            self._expand_thread.join(timeout=2)
        self.store.close()

    def base_url(self, handler: BaseHTTPRequestHandler) -> str:
        if self.public_base_url:
            return self.public_base_url
        host = (
            handler.headers.get("X-Forwarded-Host")
            or handler.headers.get("Host")
            or "127.0.0.1"
        )
        proto = (handler.headers.get("X-Forwarded-Proto") or "http").split(",")[0].strip() or "http"
        if proto not in ("http", "https"):
            proto = "http"
        return f"{proto}://{host}"

    def _upstream_points_at_self(self, handler: BaseHTTPRequestHandler) -> bool:
        raw = (self.upstream_manifest_url or "").strip()
        if not raw:
            return False
        parsed = urlparse(raw)
        host = (parsed.hostname or "").lower()
        self_hosts = {"127.0.0.1", "localhost", "0.0.0.0"}
        request_host = (handler.headers.get("Host") or "").split(":")[0].lower()
        if request_host:
            self_hosts.add(request_host)
        if self.public_base_url:
            public_host = urlparse(self.public_base_url).hostname
            if public_host:
                self_hosts.add(public_host.lower())
        path = parsed.path.rstrip("/") or "/"
        self_paths = {"/boinc-manifest.json", "/api/boinc/manifest"}
        return host in self_hosts and path in self_paths

    def manifest(self, handler: BaseHTTPRequestHandler) -> dict[str, Any]:
        local = manifest_dict(self.base_url(handler), self.zip_sha256, self.packed_manifest)
        if not self.upstream_manifest_url or self._upstream_points_at_self(handler):
            if self.upstream_manifest_url and self._upstream_points_at_self(handler):
                local["upstream_manifest_error"] = "skipped upstream manifest that points at this coordinator"
            return local
        try:
            with urllib.request.urlopen(self.upstream_manifest_url, timeout=10) as resp:
                upstream = json.loads(resp.read().decode("utf-8"))
            if isinstance(upstream, dict):
                merged = dict(local)
                for key in ("releaseNotes", "publishedAt"):
                    if key in upstream and key not in merged:
                        merged[key] = upstream[key]
                return merged
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError, ValueError):
            local["upstream_manifest_error"] = "upstream manifest unavailable"
        return local


def make_handler(app: CoordinatorApp):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args) -> None:  # noqa: A003
            return

        def _send(self, status: int, body: bytes, content_type: str) -> None:
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Access-Control-Allow-Origin", "*")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(body)

        def _json(self, status: int, payload: Any) -> None:
            raw = json.dumps(payload, sort_keys=True).encode("utf-8")
            self._send(status, raw, "application/json")

        def _read_json(self) -> dict[str, Any]:
            length = int(self.headers.get("Content-Length") or "0")
            raw = self.rfile.read(length) if length else b"{}"
            try:
                data = json.loads(raw.decode("utf-8") or "{}")
            except json.JSONDecodeError as exc:
                raise CoordinatorError(400, "invalid JSON") from exc
            if not isinstance(data, dict):
                raise CoordinatorError(400, "JSON body must be an object")
            return data

        def do_OPTIONS(self) -> None:  # noqa: N802
            self.send_response(204)
            self.send_header("Access-Control-Allow-Origin", "*")
            self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
            self.send_header("Access-Control-Allow-Headers", "Content-Type")
            self.end_headers()

        def do_GET(self) -> None:  # noqa: N802
            path = urlparse(self.path).path
            try:
                if path == "/health":
                    self._json(
                        200,
                        {
                            "ok": True,
                            "service": "pbd-boinc-coordinator",
                            "catalog_expanding": app.store.catalog_expanding,
                            "catalog_ready": app.store.catalog_ready,
                        },
                    )
                    return
                if path in ("/boinc-manifest.json", "/api/boinc/manifest"):
                    self._json(200, app.manifest(self))
                    return
                if path in (
                    "/workloads/pale-blue-dot-workloads.zip",
                    "/api/boinc/download/pale-blue-dot-workloads.zip",
                ):
                    data = app.zip_path.read_bytes()
                    self._send(200, data, "application/zip")
                    return
                if path == "/workloads/pale-blue-dot-workloads.zip.sha256":
                    self._send(
                        200,
                        (app.zip_sha256 + "\n").encode("utf-8"),
                        "text/plain; charset=utf-8",
                    )
                    return
                if path == "/api/boinc/stats":
                    self._json(200, app.store.stats())
                    return
                if path.startswith("/api/boinc/unit/"):
                    work_unit_id = path[len("/api/boinc/unit/") :]
                    self._json(200, app.store.unit_status(work_unit_id))
                    return
                self._json(404, {"error": "not found"})
            except CoordinatorError as exc:
                self._json(exc.status, {"error": exc.message})

        def do_POST(self) -> None:  # noqa: N802
            path = urlparse(self.path).path
            try:
                body = self._read_json()
                if path == "/api/boinc/register":
                    self._json(200, app.store.register(body))
                    return
                if path == "/api/boinc/lease":
                    self._json(200, app.store.lease(body))
                    return
                if path == "/api/boinc/renew":
                    self._json(200, app.store.renew(body))
                    return
                if path == "/api/boinc/submit":
                    self._json(200, app.store.submit(body))
                    return
                self._json(404, {"error": "not found"})
            except CoordinatorError as exc:
                self._json(exc.status, {"error": exc.message})

    return Handler


def serve(host: str, port: int, app: CoordinatorApp) -> ThreadingHTTPServer:
    server = ThreadingHTTPServer((host, port), make_handler(app))
    return server


def app_from_env() -> CoordinatorApp:
    data_dir = Path(os.environ.get("PBD_DATA_DIR") or "/data")
    try:
        data_dir.mkdir(parents=True, exist_ok=True)
        probe = data_dir / ".write_test"
        probe.write_text("ok", encoding="utf-8")
        probe.unlink()
    except OSError:
        data_dir = Path(os.environ.get("PBD_DATA_DIR_FALLBACK") or "./data")
        data_dir.mkdir(parents=True, exist_ok=True)
    return CoordinatorApp(
        data_dir=data_dir,
        lease_ttl_sec=int(os.environ.get("PBD_LEASE_TTL_SEC") or "120"),
        public_base_url=os.environ.get("PBD_PUBLIC_BASE_URL") or "",
        upstream_manifest_url=os.environ.get("PBD_UPSTREAM_MANIFEST_URL") or "",
    )
