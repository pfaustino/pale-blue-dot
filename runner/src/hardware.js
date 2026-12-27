"use strict";

const os = require("os");

function hardwareProfile() {
  const cpus = os.cpus() || [];
  const model = cpus[0] && cpus[0].model ? cpus[0].model.trim() : "unknown CPU";
  return {
    hostname: os.hostname(),
    platform: os.platform(),
    platformLabel:
      os.platform() === "win32"
        ? "Windows"
        : os.platform() === "darwin"
          ? "macOS"
          : os.platform() === "linux"
            ? "Linux"
            : os.platform(),
    osType: os.type(),
    osRelease: os.release(),
    arch: os.arch(),
    cpuModel: model,
    cpuCores: cpus.length,
    ramBytes: os.totalmem(),
    ramGb: Math.round((os.totalmem() / 1024 / 1024 / 1024) * 10) / 10,
    freeRamGb: Math.round((os.freemem() / 1024 / 1024 / 1024) * 10) / 10,
    node: process.version,
  };
}

module.exports = { hardwareProfile };
