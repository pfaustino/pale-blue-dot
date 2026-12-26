"use strict";

const fs = require("fs");
const path = require("path");
const { spawn, spawnSync } = require("child_process");

const WORKLOAD_SRC = path.join(__dirname, "..", "workload", "heat-diffusion.js");
const CUDA_SRC = path.join(__dirname, "..", "workload", "heat-diffusion.cu");
const DOCKER_IMAGE = process.env.PBD_DOCKER_IMAGE || "node:22-alpine";
const CUDA_RUNTIME_IMAGE = process.env.PBD_CUDA_IMAGE || "nvidia/cuda:12.4.1-base-ubuntu22.04";
const CUDA_DEVEL_IMAGE = process.env.PBD_CUDA_DEVEL_IMAGE || "nvidia/cuda:12.4.1-devel-ubuntu22.04";

function dockerAvailable() {
  const probe = spawnSync("docker", ["info"], {
    encoding: "utf8",
    timeout: 5000,
    windowsHide: true,
  });
  return probe.status === 0;
}

function detectDockerGpu() {
  if (process.env.PBD_FORCE_LOCAL === "1" || process.env.PBD_SKIP_DOCKER_GPU === "1") {
    return false;
  }
  if (!dockerAvailable()) return false;
  if (process.env.PBD_PROBE_DOCKER_GPU !== "1") {
    const smi = spawnSync("nvidia-smi", ["-L"], {
      encoding: "utf8",
      timeout: 4000,
      windowsHide: true,
    });
    if (smi.status !== 0) return false;
  }
  const probe = spawnSync(
    "docker",
    ["run", "--rm", "--gpus", "all", "--network=none", CUDA_RUNTIME_IMAGE, "nvidia-smi", "-L"],
    { encoding: "utf8", timeout: 20000, windowsHide: true }
  );
  return probe.status === 0;
}

function detectSandbox() {
  if (process.env.PBD_FORCE_LOCAL === "1") {
    return {
      mode: "local",
      label: "Local Process Mode (install Docker for full container isolation)",
      docker: false,
      dockerGpu: false,
      reason: "forced local mode",
    };
  }
  if (dockerAvailable()) {
    return {
      mode: "docker",
      label: "Docker --network=none",
      docker: true,
      dockerGpu: detectDockerGpu(),
      image: DOCKER_IMAGE,
    };
  }
  return {
    mode: "local",
    label: "Local Process Mode (install Docker for full container isolation)",
    docker: false,
    dockerGpu: false,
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

function prepareScratch(scratchDir, input, science) {
  fs.mkdirSync(scratchDir, { recursive: true });
  if (fs.existsSync(WORKLOAD_SRC)) {
    fs.copyFileSync(WORKLOAD_SRC, path.join(scratchDir, "heat-diffusion.js"));
  } else if (!science) {
    throw new Error("Legacy heat-diffusion workload is missing: " + WORKLOAD_SRC);
  }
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
    if ((this.mode === "docker" || this.mode === "docker-gpu") && this.containerName) {
      spawnSync("docker", ["pause", this.containerName], { windowsHide: true });
    } else {
      pausePid(this.pid);
    }
  }

  resume() {
    this.paused = false;
    writeControl(this.scratchDir, { paused: false });
    if ((this.mode === "docker" || this.mode === "docker-gpu") && this.containerName) {
      spawnSync("docker", ["unpause", this.containerName], { windowsHide: true });
    } else {
      resumePid(this.pid);
    }
  }

  stop() {
    writeControl(this.scratchDir, { stop: true, paused: false });
    if (this.paused) this.resume();
    if ((this.mode === "docker" || this.mode === "docker-gpu") && this.containerName) {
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

function ensureCudaBinary(dataDir) {
  const bin = path.join(dataDir, "heat-cuda");
  if (fs.existsSync(bin)) return bin;
  if (!ensureDockerImage(CUDA_DEVEL_IMAGE)) return null;
  fs.mkdirSync(dataDir, { recursive: true });
  const compile = spawnSync(
    "docker",
    [
      "run",
      "--rm",
      "-v",
      path.dirname(CUDA_SRC) + ":/src:ro",
      "-v",
      dataDir + ":/out",
      CUDA_DEVEL_IMAGE,
      "nvcc",
      "-O2",
      "/src/heat-diffusion.cu",
      "-o",
      "/out/heat-cuda",
    ],
    { encoding: "utf8", timeout: 180000, windowsHide: true }
  );
  return compile.status === 0 && fs.existsSync(bin) ? bin : null;
}

function packGpuStdin(input, makeGrid) {
  const n = input.gridSize | 0;
  const header = Buffer.alloc(12);
  header.writeInt32LE(n, 0);
  header.writeInt32LE(input.iterations | 0, 4);
  header.writeInt32LE(input.sweep.length, 8);
  const chunks = [header];
  for (let s = 0; s < input.sweep.length; s++) {
    const diff = Buffer.alloc(4);
    diff.writeInt32LE(input.sweep[s].diffusivityMilli | 0, 0);
    const grid = makeGrid(n, (input.seed + s * 9973) >>> 0, input.hotspots || []);
    chunks.push(diff, Buffer.from(grid.buffer, grid.byteOffset, grid.byteLength));
  }
  return Buffer.concat(chunks);
}

function runDockerGpu(scratchDir, limits, dataDir, input) {
  const { makeGrid, outputFromFields } = require("../workload/heat-kernel");
  const bin = ensureCudaBinary(dataDir);
  if (!bin || !ensureDockerImage(CUDA_RUNTIME_IMAGE)) {
    return null;
  }
  fs.copyFileSync(bin, path.join(scratchDir, "heat-cuda"));
  try {
    fs.chmodSync(path.join(scratchDir, "heat-cuda"), 0o755);
  } catch {
    /* windows */
  }
  const containerName = "pbd-gpu-" + path.basename(scratchDir).replace(/[^a-zA-Z0-9_.-]/g, "");
  spawnSync("docker", ["rm", "-f", containerName], { windowsHide: true });
  const args = [
    "run",
    "--rm",
    "-i",
    "--name",
    containerName,
    "--gpus",
    "all",
    "--network=none",
    "--read-only",
    "--memory=" + String(limits.memoryMb) + "m",
    "--memory-swap=" + String(limits.memoryMb) + "m",
    "--pids-limit=" + String(limits.pidsLimit),
    "--tmpfs",
    "/tmp:rw,noexec,nosuid,size=32m",
    "-v",
    scratchDir + ":/scratch:rw",
    "-w",
    "/scratch",
    CUDA_RUNTIME_IMAGE,
    "/scratch/heat-cuda",
  ];
  const child = spawn("docker", args, {
    stdio: ["pipe", "pipe", "pipe"],
    windowsHide: true,
  });
  const handle = new JobHandle({
    mode: "docker-gpu",
    scratchDir,
    pid: child.pid,
    child,
    containerName,
  });
  attachStdio(handle, child.stderr);
  const stdoutChunks = [];
  child.stdout.on("data", (chunk) => stdoutChunks.push(chunk));
  child.stdin.end(packGpuStdin(input, makeGrid));
  handle._timeout = setTimeout(() => {
    handle.timedOut = true;
    handle.appendLog("wall-clock timeout; killing GPU container");
    handle.stop();
  }, limits.timeoutMs);
  child.on("exit", (code) => {
    if (code === 0) {
      try {
        const raw = Buffer.concat(stdoutChunks);
        const n = input.gridSize | 0;
        const count = n * n;
        const fields = [];
        for (let s = 0; s < input.sweep.length; s++) {
          const start = s * count * 4;
          const slice = raw.subarray(start, start + count * 4);
          const grid = new Int32Array(slice.buffer, slice.byteOffset, count);
          fields.push(new Int32Array(grid));
        }
        const output = outputFromFields(input, fields);
        fs.writeFileSync(path.join(scratchDir, "output.json"), JSON.stringify(output));
        handle.appendLog(JSON.stringify({ event: "done", sha256: output.sha256, lane: "docker-gpu" }));
      } catch (err) {
        handle.appendLog("gpu output assemble failed: " + err.message);
        handle.finish(1);
        return;
      }
    }
    handle.finish(code == null ? 1 : code);
  });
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

function runScience(scratchDir, limits) {
  const runner = path.join(__dirname, "workloads", "run-unit.js");
  const child = spawn(process.execPath, [runner, "input.json", "output.json"], {
    cwd: scratchDir,
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
    env: { ...process.env, NODE_OPTIONS: "" },
  });
  const handle = new JobHandle({
    mode: "local",
    scratchDir,
    pid: child.pid,
    child,
  });
  attachStdio(handle, child.stdout);
  attachStdio(handle, child.stderr);
  handle._timeout = setTimeout(() => {
    handle.timedOut = true;
    handle.appendLog("wall-clock timeout; killing science worker");
    handle.stop();
  }, limits.timeoutMs);
  child.on("exit", (code) => handle.finish(code == null ? 1 : code));
  return handle;
}

function startJob({ scratchDir, input, sandbox, limits, computeLane, dataDir, science }) {
  prepareScratch(scratchDir, input, science);
  if (science) {
    return { handle: runScience(scratchDir, limits), sandbox: { mode: "local", docker: false } };
  }
  if (computeLane === "docker-gpu") {
    const gpuHandle = runDockerGpu(scratchDir, limits, dataDir || path.dirname(scratchDir), input);
    if (gpuHandle) return { handle: gpuHandle, sandbox };
  }
  if (sandbox.mode === "docker" || computeLane === "docker-cpu") {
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
  detectDockerGpu,
  startJob,
  readProgress,
  readOutput,
  writeControl,
  DOCKER_IMAGE,
  CUDA_RUNTIME_IMAGE,
};
