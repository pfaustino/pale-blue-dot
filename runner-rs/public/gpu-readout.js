(function (root, factory) {
  if (typeof module === "object" && module.exports) module.exports = factory();
  else root.PBDGpuReadout = factory();
})(typeof globalThis !== "undefined" ? globalThis : this, function () {
  const RING_RADIUS = 28;
  const RING_CIRCUMFERENCE = 2 * Math.PI * RING_RADIUS;

  function finiteNumber(value) {
    if (value == null || value === "") return null;
    const n = Number(value);
    return Number.isFinite(n) ? n : null;
  }

  function shortGpuName(name) {
    const raw = String(name || "").trim();
    if (!raw) return "";
    return raw.replace(/^NVIDIA\s+/i, "").replace(/^GeForce\s+/i, "").trim() || raw;
  }

  function laneLabel(status) {
    const lane =
      (status && status.active && status.active.computeLane) ||
      (status && status.computeLane && status.computeLane.active) ||
      "";
    if (lane === "webgpu" || lane === "docker-gpu" || lane === "wgpu") return "GPU";
    if (lane === "local-cpu" || lane === "cpu") return "CPU";
    return lane ? String(lane) : "";
  }

  function gpuReadout(status) {
    const gpu = status && status.gpu;
    const util = gpu ? finiteNumber(gpu.utilizationGpu) : null;
    const lane = laneLabel(status);
    if (!gpu || util == null) {
      return {
        available: false,
        name: "GPU unavailable",
        percentLabel: "—",
        utilization: 0,
        load: "unavailable",
        meta: "",
        lane: lane,
        title: gpu && gpu.name ? String(gpu.name) : "GPU unavailable",
        ringOffset: RING_CIRCUMFERENCE,
      };
    }
    const utilization = Math.max(0, Math.min(100, Math.round(util)));
    const load = utilization > 80 ? "high" : utilization >= 30 ? "active" : "low";
    const metaParts = [];
    const temp = finiteNumber(gpu.temperatureC);
    const used = finiteNumber(gpu.vramUsedMb);
    const total = finiteNumber(gpu.vramTotalMb);
    if (temp != null) metaParts.push(Math.round(temp) + " °C");
    if (used != null && total != null) metaParts.push(Math.round(used) + " / " + Math.round(total) + " MB");
    else if (total != null) metaParts.push(Math.round(total) + " MB VRAM");
    return {
      available: true,
      name: shortGpuName(gpu.name) || "GPU",
      percentLabel: utilization + "%",
      utilization: utilization,
      load: load,
      meta: metaParts.join(" · "),
      lane: lane,
      title: String(gpu.name || ""),
      ringOffset: RING_CIRCUMFERENCE * (1 - utilization / 100),
    };
  }

  return {
    RING_RADIUS: RING_RADIUS,
    RING_CIRCUMFERENCE: RING_CIRCUMFERENCE,
    shortGpuName: shortGpuName,
    laneLabel: laneLabel,
    gpuReadout: gpuReadout,
  };
});
