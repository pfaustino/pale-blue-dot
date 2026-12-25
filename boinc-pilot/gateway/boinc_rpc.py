"""BOINC science-gateway client.

Talks only to public project HTTP endpoints:
  lookup_account.php, create_account.php, submit_rpc_handler.php, get_output.php

Does not SSH, does not open the project database, and does not run server
binaries. That is the path ARCHITECTURE.md section 5 requires.
"""

from __future__ import annotations

import hashlib
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
from typing import Any
from xml.sax.saxutils import escape


class BoincRpcError(RuntimeError):
    def __init__(self, message: str, payload: Any = None):
        super().__init__(message)
        self.payload = payload


def passwd_hash(email: str, password: str) -> str:
    return hashlib.md5((password + email.lower()).encode("utf-8")).hexdigest()


def xml_to_obj(element: ET.Element) -> Any:
    children = list(element)
    if not children:
        return (element.text or "").strip()
    grouped: dict[str, Any] = {}
    for child in children:
        value = xml_to_obj(child)
        if child.tag in grouped:
            existing = grouped[child.tag]
            if not isinstance(existing, list):
                grouped[child.tag] = [existing]
            grouped[child.tag].append(value)
        else:
            grouped[child.tag] = value
    return grouped


def parse_xml(text: str) -> Any:
    try:
        root = ET.fromstring(text)
    except ET.ParseError as exc:
        raise BoincRpcError(f"server returned non-XML: {text[:300]!r}") from exc
    parsed = xml_to_obj(root)
    if isinstance(parsed, dict) and "error" in parsed:
        err = parsed["error"]
        if isinstance(err, dict):
            msg = err.get("error_msg") or err.get("error_num") or err
        else:
            msg = err
        raise BoincRpcError(f"BOINC RPC error: {msg}", parsed)
    if isinstance(parsed, dict) and parsed.get("error_msg"):
        raise BoincRpcError(f"BOINC RPC error: {parsed['error_msg']}", parsed)
    return parsed


def _as_list(value: Any) -> list[Any]:
    if value is None:
        return []
    if isinstance(value, list):
        return value
    return [value]


class BoincGateway:
    def __init__(self, project_url: str, authenticator: str = "", timeout: int = 30):
        self.project_url = project_url.rstrip("/") + "/"
        self.authenticator = authenticator
        self.timeout = timeout

    def _get(self, path: str, params: dict[str, str]) -> str:
        url = self.project_url + path + "?" + urllib.parse.urlencode(params)
        try:
            with urllib.request.urlopen(url, timeout=self.timeout) as resp:
                return resp.read().decode("utf-8", errors="replace")
        except urllib.error.URLError as exc:
            raise BoincRpcError(f"GET {path} failed: {exc}") from exc

    def _post_rpc(self, xml: str) -> Any:
        url = self.project_url + "submit_rpc_handler.php"
        data = urllib.parse.urlencode({"request": xml}).encode("utf-8")
        req = urllib.request.Request(url, data=data, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                body = resp.read().decode("utf-8", errors="replace")
        except urllib.error.URLError as exc:
            raise BoincRpcError(f"POST submit_rpc_handler.php failed: {exc}") from exc
        return parse_xml(body)

    def lookup_account(self, email: str, password: str) -> str:
        body = self._get(
            "lookup_account.php",
            {"email_addr": email, "passwd_hash": passwd_hash(email, password)},
        )
        parsed = parse_xml(body)
        auth = parsed.get("authenticator") if isinstance(parsed, dict) else None
        if not auth:
            raise BoincRpcError("lookup_account returned no authenticator", parsed)
        self.authenticator = auth
        return auth

    def create_account(self, email: str, password: str, user_name: str) -> str:
        body = self._get(
            "create_account.php",
            {
                "email_addr": email,
                "passwd_hash": passwd_hash(email, password),
                "user_name": user_name,
            },
        )
        parsed = parse_xml(body)
        auth = parsed.get("authenticator") if isinstance(parsed, dict) else None
        if not auth:
            raise BoincRpcError("create_account returned no authenticator", parsed)
        self.authenticator = auth
        return auth

    def ping(self) -> Any:
        return self._post_rpc("<ping/>\n")

    def create_batch(self, app_name: str, batch_name: str) -> int:
        xml = (
            "<create_batch>\n"
            f"<authenticator>{escape(self.authenticator)}</authenticator>\n"
            f"<app_name>{escape(app_name)}</app_name>\n"
            f"<batch_name>{escape(batch_name)}</batch_name>\n"
            "<expire_time>0</expire_time>\n"
            "</create_batch>\n"
        )
        reply = self._post_rpc(xml)
        batch_id = reply.get("batch_id") if isinstance(reply, dict) else None
        if not batch_id:
            raise BoincRpcError("create_batch returned no batch_id", reply)
        return int(batch_id)

    def submit_inline_job(
        self,
        app_name: str,
        batch_id: int,
        job_name: str,
        files: list[tuple[str, str]],
        input_template: str,
        output_template: str,
    ) -> int:
        job_xml = [
            "<submit_batch>\n",
            f"<authenticator>{escape(self.authenticator)}</authenticator>\n",
            "<batch>\n",
            f"<app_name>{escape(app_name)}</app_name>\n",
            f"<batch_id>{batch_id}</batch_id>\n",
            "<job>\n",
            f"<name>{escape(job_name)}</name>\n",
            "<rsc_fpops_est>1000000000</rsc_fpops_est>\n",
            input_template.rstrip() + "\n",
            output_template.rstrip() + "\n",
        ]
        for _logical, contents in files:
            job_xml.append("<input_file>\n")
            job_xml.append("<mode>inline</mode>\n")
            job_xml.append(f"<source>{escape(contents)}</source>\n")
            job_xml.append("</input_file>\n")
        job_xml.append("</job>\n</batch>\n</submit_batch>\n")
        reply = self._post_rpc("".join(job_xml))
        returned = reply.get("batch_id") if isinstance(reply, dict) else None
        if not returned:
            raise BoincRpcError("submit_batch returned no batch_id", reply)
        return int(returned)

    def query_batch(self, batch_id: int, job_details: bool = True) -> dict[str, Any]:
        xml = (
            "<query_batch>\n"
            f"<authenticator>{escape(self.authenticator)}</authenticator>\n"
            f"<batch_id>{batch_id}</batch_id>\n"
            "<get_cpu_time>1</get_cpu_time>\n"
            f"<get_job_details>{1 if job_details else 0}</get_job_details>\n"
            "</query_batch>\n"
        )
        reply = self._post_rpc(xml)
        if not isinstance(reply, dict):
            raise BoincRpcError("query_batch returned unexpected payload", reply)
        return reply

    def query_job(self, job_id: int) -> dict[str, Any]:
        xml = (
            "<query_job>\n"
            f"<authenticator>{escape(self.authenticator)}</authenticator>\n"
            f"<job_id>{job_id}</job_id>\n"
            "</query_job>\n"
        )
        reply = self._post_rpc(xml)
        if not isinstance(reply, dict):
            raise BoincRpcError("query_job returned unexpected payload", reply)
        return reply

    def query_completed_job(self, job_name: str) -> dict[str, Any]:
        xml = (
            "<query_completed_job>\n"
            f"<authenticator>{escape(self.authenticator)}</authenticator>\n"
            f"<job_name>{escape(job_name)}</job_name>\n"
            "</query_completed_job>\n"
        )
        reply = self._post_rpc(xml)
        if not isinstance(reply, dict):
            raise BoincRpcError("query_completed_job returned unexpected payload", reply)
        return reply

    def download_canonical_output(self, batch_id: int) -> bytes:
        job = first_job(self.query_batch(batch_id, job_details=True))
        canonical_id = str(job.get("canonical_instance_id") or "0")
        if canonical_id in ("", "0"):
            raise BoincRpcError("job has no canonical instance yet", job)
        instances = _as_list(self.query_job(int(job["id"])).get("instance"))
        match = None
        for inst in instances:
            if str(inst.get("id")) == canonical_id:
                match = inst
                break
        if match is None:
            # Fall back to the first completed instance name if ids differ in type.
            for inst in instances:
                if inst.get("outfile"):
                    match = inst
                    break
        if match is None:
            raise BoincRpcError("canonical instance has no downloadable output", instances)
        result_name = match["name"]
        auth_str = hashlib.md5(
            (self.authenticator + result_name).encode("utf-8")
        ).hexdigest()
        params = urllib.parse.urlencode(
            {
                "cmd": "result_file",
                "result_name": result_name,
                "file_num": "0",
                "auth_str": auth_str,
            }
        )
        url = self.project_url + "get_output.php?" + params
        try:
            with urllib.request.urlopen(url, timeout=self.timeout) as resp:
                data = resp.read()
        except urllib.error.URLError as exc:
            raise BoincRpcError(f"download failed: {exc}") from exc
        if data.startswith(b"ERROR"):
            raise BoincRpcError(data.decode("utf-8", errors="replace"))
        return data


def first_job(batch: dict[str, Any]) -> dict[str, Any]:
    jobs = _as_list(batch.get("job"))
    if not jobs:
        raise BoincRpcError("batch has no jobs", batch)
    job = jobs[0]
    if not isinstance(job, dict):
        raise BoincRpcError("unexpected job payload", job)
    return job


def quorum_status(batch: dict[str, Any], min_quorum: int = 2) -> dict[str, Any]:
    job = first_job(batch)
    status = str(job.get("status") or "")
    canonical = str(job.get("canonical_instance_id") or "0")
    done = status == "done" and canonical not in ("", "0")
    return {
        "batch_id": batch.get("id"),
        "batch_state": batch.get("state"),
        "fraction_done": batch.get("fraction_done"),
        "njobs": batch.get("njobs"),
        "nerror_jobs": batch.get("nerror_jobs"),
        "job_id": job.get("id"),
        "job_name": job.get("name"),
        "job_status": status,
        "canonical_instance_id": canonical,
        "min_quorum": min_quorum,
        "verified": done,
    }
