"use strict";

const fs = require("fs");
const path = require("path");
const { spawn, spawnSync } = require("child_process");

const WORKLOAD_SRC = path.join(__dirname, "..", "workload", "heat-diffusion.js");
const DOCKER_IMAGE = process.env.PBD_DOCKER_IMAGE || "node:22-alpine";

function dockerAvailable() {
  const probe = spawnSync("docker", ["info"], {
    encoding: "utf8",
    timeout: 5000,
    windowsHide: true,
  });
  return probe.status === 0;
}

function detectSandbox() {
  if (process.env.PBD_FORCE_LOCAL === "1") {
    return {
      mode: "local",
      label: "Local Process Mode (install Docker for full container isolation)",
      docker: false,
      reason: "forced local mode",
    };
  }
  if (dockerAvailable()) {
    return {
      mode: "docker",
      label: "Docker --network=none",
      docker: true,
      image: DOCKER_IMAGE,
    };
  }
  return {
    mode: "local",
    label: "Local Process Mode (install Docker for full container isolation)",
    docker: false,
    reason: "Docker is not installed or not running",
  };
}

function ensureDockerImage(image) {
  const inspect = spawnSync("docker", ["image", "inspect", image], {
    encoding: "utf8",
    timeout: 8000,
    windowsHide: true,
  });
  if (inspect.status === 0) return true;
  const pull = spawnSync("docker", ["pull", image], {
    encoding: "utf8",
    timeout: 180000,
    windowsHide: true,
  });
  return pull.status === 0;
}

function prepareScratch(scratchDir, input) {
  fs.mkdirSync(scratchDir, { recursive: true });
  fs.copyFileSync(WORKLOAD_SRC, path.join(scratchDir, "heat-diffusion.js"));
  fs.writeFileSync(path.join(scratchDir, "input.json"), JSON.stringify(input, null, 2));
  fs.writeFileSync(
    path.join(scratchDir, "control.json"),
    JSON.stringify({ paused: false, stop: false })
  );
  const outputPath = path.join(scratchDir, "output.json");
  if (fs.existsSync(outputPath)) fs.unlinkSync(outputPath);
}

function writeControl(scratchDir, patch) {
  const controlPath = path.join(scratchDir, "control.json");
  let current = { paused: false, stop: false };
  try {
    current = JSON.parse(fs.readFileSync(controlPath, "utf8"));
  } catch {
    /* first write */
  }
  fs.writeFileSync(controlPath, JSON.stringify({ ...current, ...patch }));
}

function readProgress(scratchDir) {
  try {
    return JSON.parse(fs.readFileSync(path.join(scratchDir, "progress.json"), "utf8"));
  } catch {
    return null;
  }
}

function readOutput(scratchDir) {
  return JSON.parse(fs.readFileSync(path.join(scratchDir, "output.json"), "utf8"));
}

function killPid(pid) {
  if (!pid) return;
  try {
    if (process.platform === "win32") {
      spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"], { windowsHide: true });
    } else {
      process.kill(pid, "SIGKILL");
    }
  } catch {
    /* already gone */
  }
}

function pausePid(pid) {
  if (!pid || process.platform === "win32") return false;
  try {
    process.kill(pid, "SIGSTOP");
    return true;
  } catch {
    return false;
  }
}

function resumePid(pid) {
  if (!pid || process.platform === "win32") return false;
  try {
    process.kill(pid, "SIGCONT");
    return true;
  } catch {
    return false;
  }
}

function memoryWatch(pid, memoryMb, onExceed) {
  if (!pid || !memoryMb) return () => {};
  const limit = memoryMb * 1024 * 1024;
  const timer = setInterval(() => {
    try {
      if (process.platform === "linux") {
        const status = fs.readFileSync("/proc/" + pid + "/status", "utf8");
        const match = status.match(/VmRSS:\s+(\d+)\s+kB/);
        if (match && Number(match[1]) * 1024 > limit) onExceed();
      }
    } catch {
      /* process ended */
    }
  }, 500);
  return () => clearInterval(timer);
}

class JobHandle {
  constructor(opts) {
    this.mode = opts.mode;
    this.scratchDir = opts.scratchDir;
    this.pid = opts.pid || null;
    this.containerName = opts.containerName || null;
    this.child = opts.child || null;
    this.logs = [];
    this.startedAt = Date.now();
    this.paused = false;
    this.exitCode = null;
    this.timedOut = false;
    this._done = new Promise((resolve) => {
      this._resolve = resolve;
    });
    this._stopWatch = opts.stopWatch || (() => {});
    this._timeout = opts.timeout || null;
  }

  appendLog(line) {
    const text = String(line).replace(/\s+$/, "");
    if (!text) return;
    this.logs.push({ t: Date.now(), line: text });
    if (this.logs.length > 400) this.logs.shift();
  }

  pause() {
    this.paused = true;
    writeControl(this.scratchDir, { paused: true });
    if (this.mode === "docker" && this.containerName) {
      spawnSync("docker", ["pause", this.containerName], { windowsHide: true });
    } else {
      pausePid(this.pid);
    }
  }

  resume() {
    this.paused = false;
    writeControl(this.scratchDir, { paused: false });
    if (this.mode === "docker" && this.containerName) {
      spawnSync("docker", ["unpause", this.containerName], { windowsHide: true });
    } else {
      resumePid(this.pid);
    }
  }

  stop() {
    writeControl(this.scratchDir, { stop: true, paused: false });
    if (this.paused) this.resume();
    if (this.mode === "docker" && this.containerName) {
      spawnSync("docker", ["rm", "-f", this.containerName], { windowsHide: true });
    } else if (this.child) {
      try {
        this.child.kill("SIGTERM");
      } catch {
        /* ignore */
      }
      killPid(this.pid);
    }
  }

  wait() {
    return this._done;
  }

  finish(code) {
    if (this.exitCode != null) return;
    this.exitCode = code;
    if (this._timeout) clearTimeout(this._timeout);
    this._stopWatch();
    this._resolve({
      code,
      timedOut: this.timedOut,
      output: code === 0 ? safeReadOutput(this.scratchDir) : null,
      logs: this.logs,
    });
  }
}

function safeReadOutput(scratchDir) {
  try {
    return readOutput(scratchDir);
  } catch {
    return null;
  }
}

function attachStdio(handle, stream) {
  let buf = "";
  stream.on("data", (chunk) => {
    buf += chunk.toString("utf8");
    const parts = buf.split(/\r?\n/);
    buf = parts.pop();
    for (const line of parts) handle.appendLog(line);
  });
  stream.on("end", () => {
    if (buf) handle.appendLog(buf);
  });
}

function runLocal(scratchDir, limits) {
  const child = spawn(
    process.execPath,
    ["heat-diffusion.js", "input.json", "output.json"],
    {
      cwd: scratchDir,
      stdio: ["ignore", "pipe", "pipe"],
      windowsHide: true,
      env: { ...process.env, NODE_OPTIONS: "" },
    }
  );
  const handle = new JobHandle({
    mode: "local",
    scratchDir,
    pid: child.pid,
    child,
  });
  attachStdio(handle, child.stdout);
  attachStdio(handle, child.stderr);
  handle._stopWatch = memoryWatch(child.pid, limits.memoryMb, () => {
    handle.appendLog("memory limit exceeded; killing worker");
    handle.stop();
  });
  handle._timeout = setTimeout(() => {
    handle.timedOut = true;
    handle.appendLog("wall-clock timeout; killing worker");
    handle.stop();
  }, limits.timeoutMs);
  child.on("exit", (code) => handle.finish(code == null ? 1 : code));
  return handle;
}

function runDocker(scratchDir, limits, image) {
  const containerName = "pbd-" + path.basename(scratchDir).replace(/[^a-zA-Z0-9_.-]/g, "");
  spawnSync("docker", ["rm", "-f", containerName], { windowsHide: true });
  const args = [
    "run",
    "--rm",
    "--name",
    containerName,
    "--network=none",
    "--read-only",
    "--cpus=" + String(limits.cpus),
    "--memory=" + String(limits.memoryMb) + "m",
    "--memory-swap=" + String(limits.memoryMb) + "m",
    "--pids-limit=" + String(limits.pidsLimit),
    "--tmpfs",
    "/tmp:rw,noexec,nosuid,size=32m",
    "-v",
    scratchDir + ":/scratch:rw",
    "-w",
    "/scratch",
    image,
    "node",
    "/scratch/heat-diffusion.js",
    "/scratch/input.json",
    "/scratch/output.json",
  ];
  const child = spawn("docker", args, {
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
  });
  const handle = new JobHandle({
    mode: "docker",
    scratchDir,
    pid: child.pid,
    child,
    containerName,
  });
  attachStdio(handle, child.stdout);
  attachStdio(handle, child.stderr);
  handle._timeout = setTimeout(() => {
    handle.timedOut = true;
    handle.appendLog("wall-clock timeout; killing container");
    handle.stop();
  }, limits.timeoutMs);
  child.on("exit", (code) => handle.finish(code == null ? 1 : code));
  // Resolve the actual container PID shortly after start.
  setTimeout(() => {
    const inspect = spawnSync(
      "docker",
      ["inspect", "-f", "{{.State.Pid}}", containerName],
      { encoding: "utf8", windowsHide: true }
    );
    if (inspect.status === 0) {
      const pid = Number(String(inspect.stdout).trim());
      if (pid) handle.pid = pid;
    }
  }, 300);
  return handle;
}

function startJob({ scratchDir, input, sandbox, limits }) {
  prepareScratch(scratchDir, input);
  if (sandbox.mode === "docker") {
    if (!ensureDockerImage(sandbox.image || DOCKER_IMAGE)) {
      const local = detectSandbox();
      local.mode = "local";
      local.label = "Local Process Mode (install Docker for full container isolation)";
      local.docker = false;
      local.reason = "Docker image unavailable";
      return { handle: runLocal(scratchDir, limits), sandbox: local };
    }
    return { handle: runDocker(scratchDir, limits, sandbox.image || DOCKER_IMAGE), sandbox };
  }
  return { handle: runLocal(scratchDir, limits), sandbox };
}

module.exports = {
  detectSandbox,
  startJob,
  readProgress,
  readOutput,
  writeControl,
  DOCKER_IMAGE,
};
