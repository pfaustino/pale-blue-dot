"""In-process stand-in for BOINC's public science-gateway endpoints."""

from __future__ import annotations

import hashlib
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse
from xml.etree import ElementTree as ET


AUTH = "a" * 32
RESULT_NAME = "pbd_wu0_0"
OUTPUT = "seed=pale-blue-dot\nstart=0\ncount=1000\ndigest=deadbeef\n"


class MockState:
    def __init__(self) -> None:
        self.batch_id = 7
        self.job_id = 11
        self.submitted = False
        self.verified = False


STATE = MockState()


def _xml_reply(handler: BaseHTTPRequestHandler, body: str) -> None:
    data = body.encode("utf-8")
    handler.send_response(200)
    handler.send_header("Content-Type", "text/xml")
    handler.send_header("Content-Length", str(len(data)))
    handler.end_headers()
    handler.wfile.write(data)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format: str, *args) -> None:  # noqa: A003
        return

    def do_GET(self) -> None:  # noqa: N802
        parsed = urlparse(self.path)
        qs = parse_qs(parsed.query)
        if parsed.path.endswith("lookup_account.php"):
            _xml_reply(
                self,
                f"<account_out><authenticator>{AUTH}</authenticator></account_out>",
            )
            return
        if parsed.path.endswith("get_output.php"):
            auth_str = qs.get("auth_str", [""])[0]
            name = qs.get("result_name", [""])[0]
            expect = hashlib.md5((AUTH + name).encode("utf-8")).hexdigest()
            if auth_str != expect or name != RESULT_NAME:
                body = b"ERROR: bad authenticator"
            else:
                body = OUTPUT.encode("utf-8")
            self.send_response(200)
            handler_len = len(body)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(handler_len))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_error(404)

    def do_POST(self) -> None:  # noqa: N802
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length).decode("utf-8")
        request = parse_qs(raw).get("request", [""])[0]
        root = ET.fromstring(request)
        cmd = root.tag
        if cmd == "create_batch":
            _xml_reply(self, f"<create_batch><batch_id>{STATE.batch_id}</batch_id></create_batch>")
            return
        if cmd == "submit_batch":
            STATE.submitted = True
            STATE.verified = True
            _xml_reply(self, f"<submit_batch><batch_id>{STATE.batch_id}</batch_id></submit_batch>")
            return
        if cmd == "query_batch":
            status = "done" if STATE.verified else "queued"
            canonical = "21" if STATE.verified else "0"
            _xml_reply(
                self,
                "<query_batch>"
                f"<id>{STATE.batch_id}</id>"
                "<state>2</state>"
                "<njobs>1</njobs>"
                "<nerror_jobs>0</nerror_jobs>"
                "<fraction_done>1</fraction_done>"
                "<job>"
                f"<id>{STATE.job_id}</id>"
                "<name>pbd_wu0</name>"
                f"<canonical_instance_id>{canonical}</canonical_instance_id>"
                f"<status>{status}</status>"
                "</job>"
                "</query_batch>",
            )
            return
        if cmd == "query_job":
            _xml_reply(
                self,
                "<query_job>"
                "<instance>"
                f"<name>{RESULT_NAME}</name>"
                "<id>21</id>"
                "<state>over</state>"
                "<outfile><size>64</size></outfile>"
                "</instance>"
                "</query_job>",
            )
            return
        _xml_reply(self, "<error><error_num>-1</error_num><error_msg>bad command</error_msg></error>")


def start_mock(host: str = "127.0.0.1", port: int = 0) -> tuple[ThreadingHTTPServer, str]:
    server = ThreadingHTTPServer((host, port), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    bound = server.server_address[1]
    return server, f"http://{host}:{bound}/pbd/"
