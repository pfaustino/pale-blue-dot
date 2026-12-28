"use strict";

const fs = require("fs");
const http = require("http");
const path = require("path");
const { spawn } = require("child_process");
const { Coordinator } = require("./coordinator");
const { acquireLock } = require("./lock");
const { resolveDataDir } = require("./paths");

const PORT = Number(process.env.PBD_PORT || 4180);
const HOST = process.env.PBD_HOST || "127.0.0.1";
const DATA_DIR = resolveDataDir(process.env, path.join(__dirname, ".."));
const PUBLIC_DIR = path.join(__dirname, "public");

fs.mkdirSync(DATA_DIR, { recursive: true });

let lock;
try {
  lock = acquireLock(DATA_DIR, { port: PORT });
} catch (err) {
  if (err && err.code === "RUNNER_LOCKED") {
    const port = err.lock && err.lock.port ? err.lock.port : PORT;
    const url = "http://localhost:" + port;
    console.log("Pale Blue Dot Runner is already running. Opening " + url);
    openBrowser(url);
    process.exit(0);
  }
  console.error(err && err.message ? err.message : String(err));
  process.exit(1);
}

let coordinator;
try {
  coordinator = new Coordinator({ dataDir: DATA_DIR, recoverCorrupt: true });
} catch (err) {
  if (lock) lock.release();
  console.error(err && err.stack ? err.stack : String(err));
  process.exit(1);
}

function allowedOrigin(origin) {
  if (!origin) return false;
  if (origin === "https://pale-blue-dot.apps.grok.bot") return true;
  if (origin === "https://pfaustino.github.io") return true;
  if (/^https:\/\/[a-z0-9-]+\.apps\.grok\.bot$/i.test(origin)) return true;
  if (/^http:\/\/localhost(?::\d+)?$/i.test(origin)) return true;
  if (/^http:\/\/127\.0\.0\.1(?::\d+)?$/i.test(origin)) return true;
  return false;
}

function corsHeaders(req) {
  const origin = req.headers.origin;
  if (!allowedOrigin(origin)) return {};
  return {
    "Access-Control-Allow-Origin": origin,
    Vary: "Origin",
    "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
    "Access-Control-Allow-Headers": "Content-Type",
    "Access-Control-Allow-Private-Network": "true",
  };
}

function send(res, status, body, headers) {
  const payload = typeof body === "string" || Buffer.isBuffer(body) ? body : JSON.stringify(body);
  res.writeHead(status, {
    "Content-Type":
      typeof body === "string" || Buffer.isBuffer(body)
        ? headers && headers["Content-Type"]
          ? headers["Content-Type"]
          : "text/plain; charset=utf-8"
        : "application/json; charset=utf-8",
    "Cache-Control": "no-store",
    ...(res.corsHeaders || {}),
    ...(headers || {}),
  });
  res.end(payload);
}

function readBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      const raw = Buffer.concat(chunks).toString("utf8");
      if (!raw) return resolve({});
      try {
        resolve(JSON.parse(raw));
      } catch (err) {
        reject(err);
      }
    });
    req.on("error", reject);
  });
}

function contentType(file) {
  if (file.endsWith(".html")) return "text/html; charset=utf-8";
  if (file.endsWith(".js")) return "text/javascript; charset=utf-8";
  if (file.endsWith(".css")) return "text/css; charset=utf-8";
  if (file.endsWith(".svg")) return "image/svg+xml";
  return "application/octet-stream";
}

const server = http.createServer(async (req, res) => {
  try {
    res.corsHeaders = corsHeaders(req);
    if (req.method === "OPTIONS") {
      res.writeHead(204, {
        "Cache-Control": "no-store",
        ...res.corsHeaders,
      });
      res.end();
      return;
    }
    const url = new URL(req.url, "http://" + HOST + ":" + PORT);
    if (req.method === "GET" && url.pathname === "/api/status") {
      return send(res, 200, coordinator.status());
    }
    const shaderMatch = url.pathname.match(/^\/api\/boinc\/shaders\/([^/]+)$/);
    if (req.method === "GET" && shaderMatch) {
      const shader = coordinator.readShader(decodeURIComponent(shaderMatch[1]));
      if (!shader) return send(res, 404, { error: "shader not found" });
      return send(res, 200, shader.source, { "Content-Type": "text/plain; charset=utf-8" });
    }
    if (req.method === "POST" && url.pathname === "/api/pause") {
      coordinator.pause();
      return send(res, 200, coordinator.status());
    }
    if (req.method === "POST" && url.pathname === "/api/resume") {
      coordinator.resume();
      return send(res, 200, coordinator.status());
    }
    if (req.method === "POST" && url.pathname === "/api/limits") {
      const body = await readBody(req);
      coordinator.setLimits(body);
      return send(res, 200, coordinator.status());
    }
    if (req.method === "POST" && url.pathname === "/api/queue") {
      const body = await readBody(req);
      const queued = coordinator.queueUnits(body.count == null ? 3 : body.count);
      return send(res, 200, { queued, status: coordinator.status() });
    }
    if (req.method === "POST" && url.pathname === "/api/research-cause") {
      const body = await readBody(req);
      coordinator.setResearchCause(body.causeId || body.researchCause || body.cause || body.id);
      return send(res, 200, coordinator.status());
    }
    if (req.method === "POST" && url.pathname === "/api/continuous") {
      const body = await readBody(req);
      coordinator.setContinuous(body.continuous);
      return send(res, 200, coordinator.status());
    }
    if (req.method === "POST" && url.pathname === "/api/compute-lane") {
      const body = await readBody(req);
      coordinator.setPreference(body.preference || body.lane);
      return send(res, 200, coordinator.status());
    }
    if (req.method === "POST" && url.pathname === "/api/webgpu/hello") {
      const body = await readBody(req);
      coordinator.noteWebgpu(body);
      return send(res, 200, { ok: true, webgpu: coordinator.webgpuReady() });
    }
    if (req.method === "GET" && url.pathname === "/api/work-units/next") {
      const active = coordinator.active;
      if (!active || active.computeLane !== "webgpu") {
        return send(res, 200, { unit: null });
      }
      return send(res, 200, { unit: coordinator.workUnitPayload(active.unitId) });
    }
    if (req.method === "GET" && (url.pathname.startsWith("/api/webgpu-input/") || /^\/api\/work-units\/[^/]+\/eeg$/.test(url.pathname))) {
      const unitId = url.pathname.startsWith("/api/webgpu-input/")
        ? decodeURIComponent(url.pathname.slice("/api/webgpu-input/".length))
        : decodeURIComponent(url.pathname.split("/")[3]);
      const packed = coordinator.webgpuInputBuffer(unitId);
      if (!packed) return send(res, 404, { error: "webgpu input buffer not found" });
      return send(res, 200, Buffer.from(packed.buffer, packed.byteOffset, packed.byteLength), {
        "Content-Type": "application/octet-stream",
      });
    }
    const workUnitMatch = url.pathname.match(/^\/api\/work-units\/([^/]+)(?:\/(progress|result))?$/);
    if (workUnitMatch) {
      const unitId = decodeURIComponent(workUnitMatch[1]);
      const action = workUnitMatch[2];
      if (req.method === "GET" && !action) {
        const payload = coordinator.workUnitPayload(unitId);
        if (!payload) return send(res, 404, { error: "unknown unit" });
        return send(res, 200, payload);
      }
      if (req.method === "POST" && action === "progress") {
        const body = await readBody(req);
        const ok = coordinator.updateWebgpuProgress(unitId, body);
        return send(res, ok ? 200 : 409, { ok });
      }
      if (req.method === "POST" && action === "result") {
        const body = await readBody(req);
        const result = coordinator.submitWebgpuResult(unitId, body);
        return send(res, result.ok ? 200 : 409, result);
      }
    }
    const resultMatch = url.pathname.match(/^\/api\/results\/([^/]+)$/);
    if (req.method === "GET" && resultMatch) {
      const unitId = decodeURIComponent(resultMatch[1]);
      const result = coordinator.readResult(unitId);
      if (!result) return send(res, 404, { error: "result not found" });
      return send(res, 200, result, {
        "Content-Disposition": "inline; filename=" + unitId + ".json",
      });
    }
    if (req.method === "GET" && url.pathname === "/api/ledger") {
      return send(res, 200, coordinator.ledger.toJSON());
    }
    if (req.method === "GET" && url.pathname === "/api/export.json") {
      return send(res, 200, coordinator.ledger.toJSON(), {
        "Content-Disposition": "attachment; filename=pale-blue-dot-ledger.json",
      });
    }
    if (req.method === "GET" && url.pathname === "/api/export.csv") {
      return send(res, 200, coordinator.ledger.toCSV(), {
        "Content-Type": "text/csv; charset=utf-8",
        "Content-Disposition": "attachment; filename=pale-blue-dot-ledger.csv",
      });
    }
    if (req.method === "GET" && url.pathname === "/favicon.ico") {
      const svg = fs.readFileSync(path.join(PUBLIC_DIR, "favicon.svg"));
      return send(res, 200, svg, { "Content-Type": "image/svg+xml" });
    }
    if (req.method === "GET" && (url.pathname === "/" || url.pathname === "/index.html")) {
      const html = fs.readFileSync(path.join(PUBLIC_DIR, "index.html"));
      return send(res, 200, html, { "Content-Type": "text/html; charset=utf-8" });
    }
    const safe = path.normalize(url.pathname).replace(/^(\.\.[/\\])+/, "");
    const file = path.join(PUBLIC_DIR, safe);
    if (file.startsWith(PUBLIC_DIR) && fs.existsSync(file) && fs.statSync(file).isFile()) {
      return send(res, 200, fs.readFileSync(file), { "Content-Type": contentType(file) });
    }
    send(res, 404, { error: "not found" });
  } catch (err) {
    send(res, 500, { error: String(err && err.message ? err.message : err) });
  }
});

function openBrowser(url) {
  if (process.env.PBD_NO_OPEN === "1") return;
  try {
    if (process.platform === "win32") {
      spawn("cmd", ["/c", "start", "", url], { detached: true, stdio: "ignore" }).unref();
    } else if (process.platform === "darwin") {
      spawn("open", [url], { detached: true, stdio: "ignore" }).unref();
    } else {
      spawn("xdg-open", [url], { detached: true, stdio: "ignore" }).unref();
    }
  } catch {
    /* dashboard is still served */
  }
}

server.listen(PORT, HOST, () => {
  const url = "http://localhost:" + PORT;
  console.log("Pale Blue Dot Runner");
  console.log("Dashboard: " + url);
  console.log("Sandbox:   " + coordinator.sandbox.label);
  console.log("Data:      " + DATA_DIR);
  if (coordinator.recoveryNotice) {
    console.log(coordinator.recoveryNotice.message);
  }
  openBrowser(url);
});

async function loop() {
  for (;;) {
    try {
      await coordinator.tick();
    } catch (err) {
      coordinator.pushLog("tick error: " + err.message);
    }
    await new Promise((r) => setTimeout(r, 250));
  }
}

loop();

function releaseLock() {
  if (lock) lock.release();
}

function shutdown() {
  if (coordinator.active && coordinator.active.handle) {
    coordinator.active.handle.stop();
  }
  releaseLock();
  server.close(() => process.exit(0));
  setTimeout(() => process.exit(0), 1000);
}

process.on("SIGINT", shutdown);
process.on("SIGTERM", shutdown);
process.on("exit", releaseLock);
