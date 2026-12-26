"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const path = require("path");
const { resolveDataDir } = require("../src/paths");

describe("installed runner paths and process launch", () => {
  it("defaults installed builds to a per-user data directory", () => {
    const localAppData = path.join("Users", "Pat", "AppData", "Local");
    const dir = resolveDataDir({ PBD_INSTALLED: "1", LOCALAPPDATA: localAppData }, "/checkout/runner");
    assert.equal(dir, path.join(localAppData, "PaleBlueDot", "data"));
  });

  it("keeps source checkouts on ./data and honors PBD_DATA_DIR", () => {
    assert.equal(resolveDataDir({}, "/checkout/runner"), path.join("/checkout/runner", "data"));
    assert.equal(resolveDataDir({ PBD_DATA_DIR: "/tmp/custom-data", PBD_INSTALLED: "1" }, "/checkout/runner"), "/tmp/custom-data");
  });

  it("spawns host science workers with process.execPath", () => {
    const sandbox = fs.readFileSync(path.join(__dirname, "..", "src", "sandbox.js"), "utf8");
    assert.match(sandbox, /spawn\(process\.execPath, \[runner, "input\.json", "output\.json"\]/);
    assert.doesNotMatch(sandbox, /spawn\(\s*["']node["']/);
  });

  it("bundles the workload folder and package.json in the Windows installer", () => {
    const build = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "build-windows-installer.ps1"), "utf8");
    const iss = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "pale-blue-dot.iss"), "utf8");
    assert.match(build, /workload/);
    assert.match(build, /package\.json/);
    assert.match(iss, /workload/);
    assert.match(iss, /package\.json/);
    const sandbox = fs.readFileSync(path.join(__dirname, "..", "src", "sandbox.js"), "utf8");
    assert.match(sandbox, /existsSync\(WORKLOAD_SRC\)/);
  });
});
