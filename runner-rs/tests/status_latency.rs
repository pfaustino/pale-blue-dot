mod common;

use serde_json::{json, Value};
use std::fs;
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn python_bin() -> &'static str {
    if Command::new("python3")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        "python3"
    } else {
        "python"
    }
}

fn wait_http(url: &str, timeout: Duration) -> bool {
    let start = Instant::now();
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    while start.elapsed() < timeout {
        if client
            .get(url)
            .send()
            .map(|r| r.status().is_success())
            .unwrap_or(false)
        {
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }
    false
}

#[test]
fn status_stays_fast_while_many_units_wait_for_confirmation() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let manifest: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("projects/pale-blue-dot/boinc-manifest.json")).unwrap(),
    )
    .unwrap();
    let sha = manifest["sha256"].as_str().unwrap().to_string();
    let generation = manifest
        .get("bundle_generation")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let mut units = Vec::new();
    for i in 0..800 {
        units.push(json!({
            "unitId": format!("wu-{i:04}"),
            "researchCause": "epilepsy",
            "status": "verified",
            "slice": {"index": i, "id": format!("legacy-{i}")},
            "compute": {"elapsedMs": 2100, "computeLane": "local-cpu"},
            "sweep": [{"diffusivityMilli": 70}],
            "hotspots": [{"x": 1, "y": 2, "r": 3, "temp": 4}]
        }));
    }
    for i in 1..=40 {
        units.push(json!({
            "unitId": format!("epilepsy-t2-{i:04}"),
            "researchCause": "epilepsy",
            "researchLabel": "Epilepsy",
            "status": "awaiting_quorum",
            "remote": true,
            "slice": {
                "index": i - 1,
                "id": format!("pending-{i}"),
                "label": format!("pending-{i}"),
                "progress": format!("Slice {i} of 686"),
                "total": 686,
                "tier": 2
            },
            "compute": {"elapsedMs": 2100, "computeLane": "wgpu"},
            "bundleSha256": sha,
            "bundleGeneration": generation
        }));
    }
    fs::write(
        dir.path().join("state.json"),
        serde_json::to_string(&json!({
            "units": units,
            "researchCause": "epilepsy",
            "continuous": true,
            "preference": "cpu",
            "bundleSha256": sha,
            "bundleGeneration": generation
        }))
        .unwrap(),
    )
    .unwrap();

    let mock_port = free_port();
    let runner_port = free_port();
    let mock_script = dir.path().join("slow_coord.py");
    fs::write(
        &mock_script,
        format!(
            r#"
from http.server import BaseHTTPRequestHandler, HTTPServer
import json, time
SHA = {sha:?}
GEN = {generation}
class H(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass
    def _send(self, code, payload):
        body = json.dumps(payload).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        if self.path == "/health":
            self._send(200, {{"ok": True}})
        elif self.path == "/api/boinc/stats":
            self._send(200, {{"causes":[{{"cause_id":"epilepsy","total":361844,"verified":0}}], "bundle_sha256": SHA, "bundle_generation": GEN}})
        elif self.path.startswith("/api/boinc/unit/"):
            time.sleep(0.05)
            self._send(200, {{"status":"awaiting_quorum","bundle_sha256": SHA, "bundle_generation": GEN}})
        else:
            self._send(503, {{"error":"offline mock"}})
    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        self.rfile.read(length)
        if self.path.endswith("/register"):
            self._send(200, {{"ok": True}})
        elif self.path.endswith("/lease"):
            self._send(404, {{"error":"no work available"}})
        else:
            self._send(404, {{"error":"missing"}})
HTTPServer(("127.0.0.1", {mock_port}), H).serve_forever()
"#,
            sha = sha,
            generation = generation,
            mock_port = mock_port
        ),
    )
    .unwrap();

    let mock_log = fs::File::create(dir.path().join("mock.log")).unwrap();
    let mock = Command::new(python_bin())
        .arg(&mock_script)
        .stdout(Stdio::from(mock_log.try_clone().unwrap()))
        .stderr(Stdio::from(mock_log))
        .spawn()
        .unwrap();
    let _mock = ChildGuard(mock);
    assert!(
        wait_http(&format!("http://127.0.0.1:{mock_port}/health"), Duration::from_secs(10)),
        "mock coordinator did not start"
    );

    let bin = env!("CARGO_BIN_EXE_pale-blue-dot-rs");
    let log = fs::File::create(dir.path().join("runner.log")).unwrap();
    let runner = Command::new(bin)
        .args(["run", "--port", &runner_port.to_string(), "--host", "127.0.0.1"])
        .env("PBD_DATA_DIR", dir.path())
        .env("PBD_OFFLINE", "1")
        .env("PBD_BOINC_SERVER_URL", format!("http://127.0.0.1:{mock_port}"))
        .env("PBD_FIXTURE_DIR", common::repo_root().join("runner").join("fixtures"))
        .env("PBD_RESEARCH_CAUSE", "epilepsy")
        .env("PBD_COMPUTE_LANE", "cpu")
        .env("PBD_CONTINUOUS", "1")
        .env("PBD_DASHBOARD_DIR", common::repo_root().join("runner-rs").join("public"))
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log))
        .spawn()
        .unwrap();
    let _runner = ChildGuard(runner);

    let status_url = format!("http://127.0.0.1:{runner_port}/api/status");
    assert!(
        wait_http(&status_url, Duration::from_secs(25)),
        "runner did not start: {}",
        fs::read_to_string(dir.path().join("runner.log")).unwrap_or_default()
    );

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let mut times = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        let t = Instant::now();
        let response = client.get(&status_url).send().expect("status request");
        let elapsed = t.elapsed();
        assert!(response.status().is_success());
        let body: Value = response.json().unwrap();
        assert_eq!(body["coordinatorCatalog"], true);
        times.push(elapsed);
        thread::sleep(Duration::from_millis(150));
    }
    assert!(times.len() >= 8, "status polling stalled: {} samples", times.len());
    let max = times.iter().copied().max().unwrap();
    let mut ordered = times.clone();
    ordered.sort();
    let median = ordered[ordered.len() / 2];
    assert!(
        max.as_millis() < 1500,
        "slow /api/status max={max:?} median={median:?} samples={}",
        times.len()
    );
    assert!(
        median.as_millis() < 750,
        "median /api/status {median:?} max={max:?}"
    );

    let html = client
        .get(format!("http://127.0.0.1:{runner_port}/"))
        .send()
        .unwrap()
        .text()
        .unwrap();
    assert!(html.contains("Waiting for confirmation"));
    assert!(html.contains("Recent compute times"));
    assert!(html.contains("data-count=\"pending\""));
}
