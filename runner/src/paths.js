"use strict";

const os = require("os");
const path = require("path");

function resolveDataDir(env, dirname) {
  const vars = env || process.env;
  if (vars.PBD_DATA_DIR) return vars.PBD_DATA_DIR;
  if (vars.PBD_INSTALLED === "1") {
    const base =
      vars.LOCALAPPDATA ||
      (process.platform === "win32"
        ? path.join(os.homedir(), "AppData", "Local")
        : path.join(os.homedir(), ".local", "share"));
    return path.join(base, "PaleBlueDot", "data");
  }
  return path.join(dirname || path.join(__dirname, ".."), "data");
}

module.exports = { resolveDataDir };
