"use strict";

const PREFERENCES = ["auto", "gpu", "cpu"];

function normalizePreference(value) {
  const pref = String(value || "auto").toLowerCase();
  if (pref === "gpu-only" || pref === "gpu_only") return "gpu";
  if (pref === "cpu-only" || pref === "cpu_only") return "cpu";
  return PREFERENCES.includes(pref) ? pref : "auto";
}

function cpuLane(dockerAvailable) {
  return dockerAvailable ? "docker-cpu" : "local-cpu";
}

function selectComputeLane(input) {
  const preference = normalizePreference(input.preference);
  const docker = Boolean(input.dockerAvailable);
  const dockerGpu = Boolean(input.dockerGpuAvailable);
  const webgpu = Boolean(input.webgpuAvailable);
  const fallbackCpu = cpuLane(docker);

  if (preference === "cpu") {
    return {
      preference,
      lane: fallbackCpu,
      gpu: false,
      waiting: false,
      reason: "CPU Only",
    };
  }

  if (dockerGpu) {
    return {
      preference,
      lane: "docker-gpu",
      gpu: true,
      waiting: false,
      reason: "Docker GPU sandbox",
    };
  }

  if (webgpu) {
    return {
      preference,
      lane: "webgpu",
      gpu: true,
      waiting: false,
      reason: "WebGPU compute shader",
    };
  }

  if (preference === "gpu") {
    return {
      preference,
      lane: null,
      gpu: true,
      waiting: true,
      reason: "GPU Only is waiting for Docker GPU or a WebGPU dashboard",
    };
  }

  return {
    preference,
    lane: fallbackCpu,
    gpu: false,
    waiting: false,
    reason: "Auto fell back to CPU",
  };
}

function isGpuLane(lane) {
  return lane === "docker-gpu" || lane === "webgpu";
}

function isCpuLane(lane) {
  return lane === "docker-cpu" || lane === "local-cpu";
}

module.exports = {
  PREFERENCES,
  normalizePreference,
  selectComputeLane,
  cpuLane,
  isGpuLane,
  isCpuLane,
};
