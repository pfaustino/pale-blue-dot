"use strict";

const fs = require("fs");
const http = require("http");
const path = require("path");
const { pack, BUNDLE_NAME } = require("./pack");

const PORT = Number(process.env.PBD_BOINC_PORT || 4190);
const HOST = process.env.PBD_BOINC_HOST || "127.0.0.1";
const OUT = process.env.PBD_BOINC_DIST || path.join(__dirname, "..", "dist", "boinc");

function ensurePacked() {
  const manifestPath = path.join(OUT, "boinc-manifest.json");
  const bundlePath = path.join(OUT, BUNDLE_NAME);
  if (!fs.existsSync(manifestPath) || !fs.existsSync(bundlePath)) pack(OUT);
  return {
    manifest: JSON.parse(fs.readFileSync(manifestPath, "utf8")),
    bundlePath,
  };
}

function send(res, status, body, type) {
  const payload = Buffer.isBuffer(body) ? body : Buffer.from(typeof body === "string" ? body : JSON.stringify(body));
  res.writeHead(status, {
    "Content-Type": type || (Buffer.isBuffer(body) ? "application/zip" : "application/json; charset=utf-8"),
    "Cache-Control": "no-store",
    "Content-Length": payload.length,
  });
  res.end(payload);
}

function readBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    req.on("data", (chunk) => chunks.push(chunk));
    req.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    req.on("error", reject);
  });
}

const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, "http://" + (req.headers.host || "127.0.0.1"));
    const packed = ensurePacked();
    if (req.method === "GET" && (url.pathname === "/api/boinc/manifest" || url.pathname === "/boinc-manifest.json")) {
      send(res, 200, packed.manifest);
      return;
    }
    if (req.method === "GET" && url.pathname === "/api/boinc/get_work") {
      const cause = url.searchParams.get("cause") || "lung-cancer";
      send(res, 200, {
        project: packed.manifest.project,
        researchCause: cause,
        entry: packed.manifest.entry,
        bundle: packed.manifest.bundle,
        sha256: packed.manifest.sha256,
      });
      return;
    }
    if (req.method === "GET" && url.pathname.startsWith("/api/boinc/download/")) {
      const name = decodeURIComponent(url.pathname.slice("/api/boinc/download/".length));
      if (name !== BUNDLE_NAME) {
        send(res, 404, { error: "unknown bundle" });
        return;
      }
      send(res, 200, fs.readFileSync(packed.bundlePath), "application/zip");
      return;
    }
    if (req.method === "POST" && url.pathname === "/api/boinc/report_result") {
      const body = await readBody(req);
      const report = body ? JSON.parse(body) : {};
      fs.mkdirSync(OUT, { recursive: true });
      fs.appendFileSync(path.join(OUT, "results.jsonl"), JSON.stringify({ ...report, receivedAt: new Date().toISOString() }) + "\n");
      send(res, 200, { ok: true });
      return;
    }
    send(res, 404, { error: "not found" });
  } catch (err) {
    send(res, 500, { error: err && err.message ? err.message : String(err) });
  }
});

if (require.main === module) {
  ensurePacked();
  server.listen(PORT, HOST, () => {
    console.log("Pale Blue Dot BOINC server http://" + HOST + ":" + PORT);
  });
}

module.exports = { server, ensurePacked };
