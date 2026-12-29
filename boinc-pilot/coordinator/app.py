"""HTTP front for the Phase 1 coordinator."""

from __future__ import annotations

import json
import logging
import os
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from urllib.parse import parse_qs, unquote, urlparse

from coordinator.admin import (
    FailedAuthLimiter,
    bearer_token,
    configured_admin_token,
    load_admin_html,
    tokens_match,
)
from coordinator.planner import CatalogPlanner
from coordinator.store import CoordinatorError, Store
from coordinator.workloads import (
    BUNDLE_NAME,
    STAGING_DIRNAME,
    fetch_release_bundle,
    fetch_release_manifest,
    install_packed_bundle,
    manifest_dict,
    compute_fingerprints_from_zip,
    pack_universal_loader,
    refresh_from_release_enabled,
    release_bundle_url,
    release_manifest_url,
    sha256_file,
    enrich_lease,
    unit_labels,
)

LOGGER = logging.getLogger("pbd.coordinator")


class CoordinatorApp:
    def __init__(
        self,
        data_dir: Path,
        lease_ttl_sec: int = 120,
        public_base_url: str = "",
        upstream_manifest_url: str = "",
        refresh_interval_sec: float = 0,
        release_manifest_url_override: str = "",
        release_bundle_url_override: str = "",
        force_release_bundle: bool = False,
        lease_audit_interval_sec: float | None = None,
        lease_audit_max_per_device: int | None = None,
    ):
        self.data_dir = data_dir
        self.public_base_url = public_base_url.rstrip("/")
        self.upstream_manifest_url = upstream_manifest_url
        self.release_manifest_url = release_manifest_url_override or release_manifest_url()
        self.release_bundle_url = release_bundle_url_override or release_bundle_url()
        self.refresh_interval_sec = refresh_interval_sec
        self.force_release_bundle = force_release_bundle
        self.bundle_refresh_error: str | None = None
        self.admin_auth_limiter = FailedAuthLimiter()
        self._bundle_lock = threading.RLock()
        self._refresh_stop = threading.Event()
        self._refresh_thread: threading.Thread | None = None
        self.lease_audit_interval_sec = (
            float(lease_audit_interval_sec)
            if lease_audit_interval_sec is not None
            else _env_float("PBD_LEASE_AUDIT_SEC", 0.0)
        )
        self.lease_audit_max_per_device = (
            int(lease_audit_max_per_device)
            if lease_audit_max_per_device is not None
            else _env_int("PBD_LEASE_AUDIT_MAX_PER_DEVICE", 2)
        )
        self._audit_stop = threading.Event()
        self._audit_thread: threading.Thread | None = None
        previous_disk_sha = self._previous_disk_sha(data_dir)
        previous_zip = data_dir / BUNDLE_NAME
        previous_fingerprints = (
            compute_fingerprints_from_zip(previous_zip) if previous_zip.is_file() else {}
        )
        packed = pack_universal_loader(
            data_dir,
            force_release=force_release_bundle,
            manifest_url=self.release_manifest_url,
            bundle_url=self.release_bundle_url,
        )
        self.zip_path = packed["bundle_path"]
        self.zip_sha256 = packed["sha256"]
        self.packed_manifest = packed["manifest"]
        self.project = packed["project"]
        self.zip_bytes = self.zip_path.read_bytes()
        self.store = Store(
            data_dir,
            lease_ttl_sec=lease_ttl_sec,
            units=[],
        )
        next_fingerprints = compute_fingerprints_from_zip(self.zip_path)
        if not previous_fingerprints:
            previous_fingerprints = dict(next_fingerprints) if previous_disk_sha == self.zip_sha256 else {}
        self.store.set_fingerprint_context(previous_fingerprints, next_fingerprints)
        self.store.reconcile_bundle(self.zip_sha256, previous_disk_sha)
        self.store.save_compute_fingerprints(next_fingerprints)
        self.planner = CatalogPlanner(
            data_dir, self.project, self.store, bundle_sha256=self.zip_sha256
        )
        self.planner.seed_startup()
        (data_dir / f"{BUNDLE_NAME}.sha256").write_text(
            self.zip_sha256 + "\n", encoding="utf-8"
        )
        if self.refresh_interval_sec > 0:
            self.start_bundle_refresh()
        self.store.refresh_lease_metrics()
        if self.lease_audit_interval_sec > 0:
            self.start_lease_audit()

    def _previous_disk_sha(self, data_dir: Path) -> str:
        sha_path = data_dir / f"{BUNDLE_NAME}.sha256"
        zip_path = data_dir / BUNDLE_NAME
        if sha_path.is_file():
            text = sha_path.read_text(encoding="utf-8").strip().lower()
            if text:
                return text
        if zip_path.is_file():
            try:
                return sha256_file(zip_path)
            except OSError:
                return ""
        return ""

    def wait_for_catalog(self, timeout: float = 180) -> bool:
        return self.planner.wait_ready(timeout)

    def start_bundle_refresh(self) -> None:
        if self._refresh_thread is not None:
            return
        self._refresh_stop.clear()
        self._refresh_thread = threading.Thread(
            target=self._refresh_loop, name="bundle-refresh", daemon=True
        )
        self._refresh_thread.start()

    def _refresh_loop(self) -> None:
        while not self._refresh_stop.wait(self.refresh_interval_sec):
            try:
                self.refresh_bundle()
            except Exception as exc:  # noqa: BLE001 - keep serving the current bundle
                self.bundle_refresh_error = str(exc)

    def refresh_bundle(self) -> dict[str, Any]:
        """Fetch the published release and adopt it only when the pair is consistent."""
        try:
            remote_manifest = fetch_release_manifest(self.release_manifest_url)
        except Exception as exc:  # noqa: BLE001 - failed refresh keeps the working bundle
            self.bundle_refresh_error = str(exc)
            return {
                "changed": False,
                "sha256": self.zip_sha256,
                "error": self.bundle_refresh_error,
            }
        if remote_manifest["sha256"] == self.zip_sha256:
            with self._bundle_lock:
                self.packed_manifest = dict(remote_manifest)
                self.bundle_refresh_error = None
            return {
                "changed": False,
                "sha256": self.zip_sha256,
                "metadata_updated": True,
            }
        staging = self.data_dir / STAGING_DIRNAME
        try:
            packed = fetch_release_bundle(
                staging,
                manifest_url=self.release_manifest_url,
                bundle_url=self.release_bundle_url,
            )
        except Exception as exc:  # noqa: BLE001 - failed refresh keeps the working bundle
            self.bundle_refresh_error = str(exc)
            return {
                "changed": False,
                "sha256": self.zip_sha256,
                "error": self.bundle_refresh_error,
            }
        if packed["sha256"] == self.zip_sha256:
            self.bundle_refresh_error = None
            return {"changed": False, "sha256": self.zip_sha256}
        backup_db = self.data_dir / ".coordinator.sqlite.refresh-backup"
        with self._bundle_lock:
            previous_sha = self.zip_sha256
            previous_manifest = dict(self.packed_manifest)
            previous_project = self.project
            previous_bytes = self.zip_bytes
            previous_path = self.zip_path
            previous_manifest_path = self.data_dir / "boinc-manifest.json"
            previous_manifest_bytes = (
                previous_manifest_path.read_bytes() if previous_manifest_path.is_file() else b""
            )
            backup_ok = False
            try:
                if backup_db.exists():
                    backup_db.unlink()
                self.store.backup_sqlite(backup_db)
                backup_ok = True
                previous_fingerprints = compute_fingerprints_from_zip(previous_path) if previous_path.is_file() else {}
                installed = install_packed_bundle(packed, self.data_dir)
                next_fingerprints = compute_fingerprints_from_zip(installed["bundle_path"])
                self.store.set_fingerprint_context(previous_fingerprints, next_fingerprints)
                self.store.adopt_bundle(installed["sha256"])
                self.store.save_compute_fingerprints(next_fingerprints)
                self.planner.reload_project(installed["project"], installed["sha256"])
                self.zip_path = installed["bundle_path"]
                self.zip_sha256 = installed["sha256"]
                self.packed_manifest = installed["manifest"]
                self.project = installed["project"]
                self.zip_bytes = self.zip_path.read_bytes()
                self.bundle_refresh_error = None
            except Exception as exc:  # noqa: BLE001 - restore the working generation
                self.bundle_refresh_error = str(exc)
                self._restore_bundle_files(
                    previous_path,
                    previous_bytes,
                    previous_manifest_path,
                    previous_manifest_bytes,
                    previous_sha,
                )
                if backup_ok:
                    try:
                        self.store.restore_sqlite(backup_db)
                        self.planner.reload_project(previous_project, previous_sha)
                    except Exception as restore_exc:  # noqa: BLE001
                        self.bundle_refresh_error = f"{exc}; restore failed: {restore_exc}"
                self.zip_path = previous_path
                self.zip_sha256 = previous_sha
                self.packed_manifest = previous_manifest
                self.project = previous_project
                self.zip_bytes = previous_bytes
                return {
                    "changed": False,
                    "sha256": self.zip_sha256,
                    "error": self.bundle_refresh_error,
                }
            finally:
                if backup_db.exists():
                    try:
                        backup_db.unlink()
                    except OSError:
                        pass
        return {"changed": True, "sha256": self.zip_sha256}

    def _restore_bundle_files(
        self,
        zip_path: Path,
        zip_bytes: bytes,
        manifest_path: Path,
        manifest_bytes: bytes,
        sha256: str,
    ) -> None:
        try:
            zip_path.write_bytes(zip_bytes)
            if manifest_bytes:
                manifest_path.write_bytes(manifest_bytes)
            (self.data_dir / f"{BUNDLE_NAME}.sha256").write_text(sha256 + "\n", encoding="utf-8")
        except OSError:
            pass

    def bundle_snapshot(self) -> tuple[str, bytes, dict[str, Any]]:
        with self._bundle_lock:
            manifest = dict(self.packed_manifest)
            manifest["bundle_generation"] = self.store.generation
            return self.zip_sha256, self.zip_bytes, manifest

    def start_lease_audit(self) -> None:
        if self._audit_thread is not None:
            return
        self._audit_stop.clear()
        self._audit_thread = threading.Thread(
            target=self._audit_loop, name="lease-audit", daemon=True
        )
        self._audit_thread.start()

    def _audit_loop(self) -> None:
        while not self._audit_stop.wait(self.lease_audit_interval_sec):
            try:
                self.run_lease_audit()
            except Exception as exc:  # noqa: BLE001 - audit must not take down the coordinator
                LOGGER.warning("lease audit failed: %s", exc)

    def run_lease_audit(self) -> dict[str, Any]:
        report = self.store.audit_leases(self.lease_audit_max_per_device)
        LOGGER.info(
            "lease audit: live_leases=%s devices=%s avg=%.2f max=%s threshold=%s",
            report["live_leases"],
            report["devices_with_leases"],
            report["active_leases_per_device_avg"],
            report["active_leases_per_device_max"],
            report["threshold"],
        )
        for offender in report["offenders"]:
            LOGGER.warning(
                "lease audit WARNING: device %s holds %s active leases (threshold %s)",
                offender["device_id"],
                offender["active_leases"],
                report["threshold"],
            )
        return report

    def close(self) -> None:
        self._refresh_stop.set()
        self._audit_stop.set()
        if self._refresh_thread is not None:
            self._refresh_thread.join(timeout=2)
            self._refresh_thread = None
        if self._audit_thread is not None:
            self._audit_thread.join(timeout=2)
            self._audit_thread = None
        self.planner.close()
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
        zip_sha256, _zip_bytes, packed_manifest = self.bundle_snapshot()
        local = manifest_dict(self.base_url(handler), zip_sha256, packed_manifest)
        local["bundle_generation"] = packed_manifest["bundle_generation"]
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
        timeout = 30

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

        def _send_admin(
            self,
            status: int,
            body: bytes,
            content_type: str,
            extra_headers: dict[str, str] | None = None,
        ) -> None:
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("X-Content-Type-Options", "nosniff")
            if extra_headers:
                for key, value in extra_headers.items():
                    self.send_header(key, value)
            self.end_headers()
            self.wfile.write(body)

        def _admin_json(
            self,
            status: int,
            payload: Any,
            extra_headers: dict[str, str] | None = None,
        ) -> None:
            raw = json.dumps(payload, sort_keys=True).encode("utf-8")
            self._send_admin(status, raw, "application/json", extra_headers)

        def _is_admin_path(self, path: str) -> bool:
            return path == "/admin" or path == "/admin/" or path.startswith("/admin/")

        def _require_admin(self) -> bool:
            if app.admin_auth_limiter.blocked():
                self._admin_json(
                    429,
                    {"error": "too many failed admin authentication attempts"},
                    {"Retry-After": str(app.admin_auth_limiter.retry_after_sec())},
                )
                return False
            expected = configured_admin_token()
            if not expected:
                self._admin_json(503, {"error": "admin token is not configured"})
                return False
            provided = bearer_token(self.headers.get("Authorization"))
            if not provided or not tokens_match(provided, expected):
                app.admin_auth_limiter.record_failure()
                self._admin_json(401, {"error": "unauthorized"})
                return False
            return True

        def _query_flag(self, values: list[str]) -> bool | None:
            if not values:
                return None
            raw = values[0].strip().lower()
            if raw in ("1", "true", "yes", "online"):
                return True
            if raw in ("0", "false", "no", "offline"):
                return False
            raise CoordinatorError(400, "online must be 1 or 0")

        def _query_int(self, values: list[str], default: int, name: str) -> int:
            if not values or values[0].strip() == "":
                return default
            try:
                return int(values[0])
            except ValueError as exc:
                raise CoordinatorError(400, f"{name} must be an integer") from exc

        def _handle_admin_get(self, path: str, query: dict[str, list[str]]) -> None:
            if path in ("/admin", "/admin/"):
                self._send_admin(200, load_admin_html(), "text/html; charset=utf-8")
                return
            if not self._require_admin():
                return
            try:
                if path == "/admin/api/clients":
                    page = self._query_int(query.get("page") or [], 1, "page")
                    page_size = self._query_int(query.get("page_size") or [], 50, "page_size")
                    online = self._query_flag(query.get("online") or [])
                    cause_id = (query.get("cause") or [""])[0]
                    lane = (query.get("lane") or [""])[0]
                    with app._bundle_lock:
                        payload = app.store.admin_list_clients(
                            online=online,
                            cause_id=cause_id,
                            lane=lane,
                            page=page,
                            page_size=page_size,
                        )
                    self._admin_json(200, payload)
                    return
                if path.startswith("/admin/api/clients/"):
                    device_id = unquote(path[len("/admin/api/clients/") :]).strip()
                    if not device_id or "/" in device_id:
                        raise CoordinatorError(404, "not found")
                    with app._bundle_lock:
                        payload = app.store.admin_client_detail(device_id)
                    self._admin_json(200, payload)
                    return
                if path == "/admin/api/leases":
                    cause_id = (query.get("cause") or [""])[0]
                    with app._bundle_lock:
                        payload = app.store.admin_live_leases(cause_id)
                    self._admin_json(200, payload)
                    return
                self._admin_json(404, {"error": "not found"})
            except CoordinatorError as exc:
                self._admin_json(exc.status, {"error": exc.message})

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
            path = urlparse(self.path).path
            if self._is_admin_path(path):
                self.send_response(204)
                self.send_header("Cache-Control", "no-store")
                self.send_header("Allow", "GET, OPTIONS")
                self.end_headers()
                return
            self.send_response(204)
            self.send_header("Access-Control-Allow-Origin", "*")
            self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
            self.send_header("Access-Control-Allow-Headers", "Content-Type")
            self.end_headers()

        def do_GET(self) -> None:  # noqa: N802
            parsed = urlparse(self.path)
            path = parsed.path
            try:
                if self._is_admin_path(path):
                    self._handle_admin_get(path, parse_qs(parsed.query))
                    return
                if path == "/health":
                    # Keep the Railway probe independent of catalog expansion and
                    # of lease/stats work that may hold the bundle or store lock.
                    metrics = app.store.lease_metrics_snapshot()
                    health = {
                        "ok": True,
                        "service": "pbd-boinc-coordinator",
                        "catalog_expanding": bool(app.store.catalog_expanding),
                        "catalog_ready": bool(app.store.catalog_ready),
                        "live_leases": metrics["live_leases"],
                        "active_leases_per_device_avg": metrics["active_leases_per_device_avg"],
                        "active_leases_per_device_max": metrics["active_leases_per_device_max"],
                    }
                    self._json(200, health)
                    return
                if path in ("/boinc-manifest.json", "/api/boinc/manifest"):
                    self._json(200, app.manifest(self))
                    return
                if path in (
                    "/workloads/pale-blue-dot-workloads.zip",
                    "/api/boinc/download/pale-blue-dot-workloads.zip",
                ):
                    _sha, data, _manifest = app.bundle_snapshot()
                    self._send(200, data, "application/zip")
                    return
                if path == "/workloads/pale-blue-dot-workloads.zip.sha256":
                    sha, _data, _manifest = app.bundle_snapshot()
                    self._send(
                        200,
                        (sha + "\n").encode("utf-8"),
                        "text/plain; charset=utf-8",
                    )
                    return
                if path == "/api/boinc/stats":
                    with app._bundle_lock:
                        stats = app.store.stats()
                        stats["causes"] = app.planner.stats_overlay(stats.get("causes") or [])
                        stats["bundle_refresh_error"] = app.bundle_refresh_error
                        stats["bundle_generation"] = app.store.generation
                        stats["total_work_units"] = sum(int(row.get("total") or 0) for row in stats["causes"])
                        stats["materialized_work_units"] = sum(int(row.get("materialized") or 0) for row in stats["causes"])
                    self._json(200, stats)
                    return
                if path.startswith("/api/boinc/unit/"):
                    work_unit_id = path[len("/api/boinc/unit/") :]
                    with app._bundle_lock:
                        status = app.store.unit_status(work_unit_id)
                        payload = status.get("payload") if isinstance(status.get("payload"), dict) else {}
                        labels = unit_labels(
                            app.project,
                            str(status.get("cause_id") or ""),
                            {
                                "work_unit_id": status.get("work_unit_id"),
                                "slice": payload.get("slice"),
                                "tier": payload.get("tier"),
                                "dataset": payload.get("dataset"),
                                "license": payload.get("license"),
                                "studyTitle": payload.get("studyTitle"),
                            },
                        )
                        status.update(labels)
                    self._json(200, status)
                    return
                self._json(404, {"error": "not found"})
            except CoordinatorError as exc:
                self._json(exc.status, {"error": exc.message})

        def do_POST(self) -> None:  # noqa: N802
            path = urlparse(self.path).path
            if self._is_admin_path(path):
                if path in ("/admin", "/admin/"):
                    self._admin_json(405, {"error": "method not allowed"})
                    return
                if not self._require_admin():
                    return
                self._admin_json(405, {"error": "admin API is read-only"})
                return
            try:
                body = self._read_json()
                if path == "/api/boinc/register":
                    with app._bundle_lock:
                        registered = app.store.register(body)
                    self._json(200, registered)
                    return
                if path == "/api/boinc/lease":
                    cause_id = body.get("causeId") or body.get("cause_id")
                    device_id = body.get("device_id")
                    with app._bundle_lock:
                        if cause_id and device_id:
                            app.planner.ensure_cause_work(str(cause_id), str(device_id))
                        leased = enrich_lease(app.project, app.store.lease(body))
                    self._json(200, leased)
                    return
                if path == "/api/boinc/renew":
                    with app._bundle_lock:
                        renewed = app.store.renew(body)
                    self._json(200, renewed)
                    return
                if path == "/api/boinc/submit":
                    with app._bundle_lock:
                        submitted = app.store.submit(body)
                    self._json(200, submitted)
                    return
                if path == "/api/boinc/fail":
                    with app._bundle_lock:
                        failed = app.store.fail(body)
                    self._json(200, failed)
                    return
                self._json(404, {"error": "not found"})
            except CoordinatorError as exc:
                self._json(exc.status, {"error": exc.message})

    return Handler


def serve(host: str, port: int, app: CoordinatorApp) -> ThreadingHTTPServer:
    server = ThreadingHTTPServer((host, port), make_handler(app))
    server.daemon_threads = True
    server.request_queue_size = 64
    return server


def _env_float(name: str, default: float) -> float:
    raw = os.environ.get(name)
    if raw is None or str(raw).strip() == "":
        return default
    try:
        return float(raw)
    except ValueError:
        return default


def _env_int(name: str, default: int) -> int:
    raw = os.environ.get(name)
    if raw is None or str(raw).strip() == "":
        return default
    try:
        return int(raw)
    except ValueError:
        return default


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
    refresh_interval = 0.0
    if refresh_from_release_enabled():
        refresh_interval = float(os.environ.get("PBD_BUNDLE_REFRESH_SEC") or "60")
    return CoordinatorApp(
        data_dir=data_dir,
        lease_ttl_sec=int(os.environ.get("PBD_LEASE_TTL_SEC") or "120"),
        public_base_url=os.environ.get("PBD_PUBLIC_BASE_URL") or "",
        upstream_manifest_url=os.environ.get("PBD_UPSTREAM_MANIFEST_URL") or "",
        refresh_interval_sec=refresh_interval,
        lease_audit_interval_sec=_env_float("PBD_LEASE_AUDIT_SEC", 60.0),
        lease_audit_max_per_device=_env_int("PBD_LEASE_AUDIT_MAX_PER_DEVICE", 2),
    )
