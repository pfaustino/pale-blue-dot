"use strict";

const { spawnSync } = require("child_process");

const NVIDIA_QUERY =
  "name,memory.total,memory.used,utilization.gpu,temperature.gpu";

function parseNvidiaSmi(text) {
  const gpus = [];
  const lines = String(text || "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  for (const line of lines) {
    if (/failed|not found|n\/a/i.test(line) && !/,/.test(line)) continue;
    const parts = line.split(",").map((p) => p.trim());
    if (parts.length < 2) continue;
    const name = parts[0];
    if (!name || /^name$/i.test(name)) continue;
    gpus.push({
      name,
      vramTotalMb: numOrNull(parts[1]),
      vramUsedMb: numOrNull(parts[2]),
      utilizationGpu: numOrNull(parts[3]),
      temperatureC: numOrNull(parts[4]),
      source: "nvidia-smi",
    });
  }
  return gpus;
}

function parseWindowsCim(payload) {
  const rows = Array.isArray(payload) ? payload : payload ? [payload] : [];
  const gpus = [];
  for (const row of rows) {
    const name = row && (row.Name || row.name);
    if (!name) continue;
    const ram = row.AdapterRAM != null ? row.AdapterRAM : row.adapterRAM;
    gpus.push({
      name: String(name),
      vramTotalMb: ram != null && Number(ram) > 0 ? Math.round(Number(ram) / 1024 / 1024) : null,
      vramUsedMb: null,
      utilizationGpu: null,
      temperatureC: null,
      source: "win32_videocontroller",
    });
  }
  return gpus;
}

function parseMacSystemProfiler(payload) {
  const displays =
    (payload && (payload.SPDisplaysDataType || payload.spdisplays_data_type)) || [];
  const gpus = [];
  for (const row of displays) {
    const name = row.sppci_model || row._name || row.spdisplays_vendor;
    if (!name) continue;
    const vramRaw = row.spdisplays_vram || row.spdisplays_vram_shared || "";
    gpus.push({
      name: String(name),
      vramTotalMb: parseVramToMb(vramRaw),
      vramUsedMb: null,
      utilizationGpu: null,
      temperatureC: null,
      source: "system_profiler",
    });
  }
  return gpus;
}

function parseVramToMb(text) {
  const s = String(text || "");
  const match = s.match(/([\d.]+)\s*(GB|MB)/i);
  if (!match) return null;
  const n = Number(match[1]);
  return match[2].toUpperCase() === "GB" ? Math.round(n * 1024) : Math.round(n);
}

function numOrNull(value) {
  if (value == null || value === "" || /n\/a/i.test(String(value))) return null;
  const n = Number(value);
  return Number.isFinite(n) ? n : null;
}

function run(cmd, args, timeoutMs) {
  return spawnSync(cmd, args, {
    encoding: "utf8",
    timeout: timeoutMs || 4000,
    windowsHide: true,
  });
}

function probeNvidiaSmi(exec) {
  const runner = exec || run;
  const result = runner(
    "nvidia-smi",
    ["--query-gpu=" + NVIDIA_QUERY, "--format=csv,noheader,nounits"],
    4000
  );
  if (!result || result.status !== 0) return [];
  return parseNvidiaSmi(result.stdout);
}

function probeWindowsCim(exec) {
  const runner = exec || run;
  const result = runner(
    "powershell.exe",
    [
      "-NoProfile",
      "-Command",
      "Get-CimInstance Win32_VideoController | Select-Object Name,AdapterRAM | ConvertTo-Json -Compress",
    ],
    6000
  );
  if (!result || result.status !== 0 || !result.stdout) return [];
  try {
    return parseWindowsCim(JSON.parse(result.stdout));
  } catch {
    return [];
  }
}

function probeMacSystemProfiler(exec) {
  const runner = exec || run;
  const result = runner("system_profiler", ["SPDisplaysDataType", "-json"], 8000);
  if (!result || result.status !== 0 || !result.stdout) return [];
  try {
    return parseMacSystemProfiler(JSON.parse(result.stdout));
  } catch {
    return [];
  }
}

function detectGpus(options) {
  const opts = options || {};
  const platform = opts.platform || process.platform;
  const nvidia = probeNvidiaSmi(opts.exec);
  if (nvidia.length) return nvidia;
  if (platform === "win32") return probeWindowsCim(opts.exec);
  if (platform === "darwin") return probeMacSystemProfiler(opts.exec);
  return [];
}

function primaryGpu(gpus) {
  return gpus && gpus.length ? gpus[0] : null;
}

module.exports = {
  NVIDIA_QUERY,
  parseNvidiaSmi,
  parseWindowsCim,
  parseMacSystemProfiler,
  detectGpus,
  probeNvidiaSmi,
  primaryGpu,
};
