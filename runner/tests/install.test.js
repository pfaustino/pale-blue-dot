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
    assert.match(sandbox, /spawn\(process\.execPath, \[workloadRunner, "input\.json", "output\.json"\]/);
    assert.doesNotMatch(sandbox, /spawn\(\s*["']node["']/);
  });

  it("excludes research workloads from the Windows installer", () => {
    const build = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "build-windows-installer.ps1"), "utf8");
    const iss = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "pale-blue-dot.iss"), "utf8");
    assert.match(build, /pale-blue-dot-rs\.exe/);
    assert.match(build, /Installer stage contains research workload, dataset, or shader files/);
    assert.match(build, /Join-Path \$Stage "runtime"/);
    assert.match(build, /Join-Path \$Stage "fixtures"/);
    assert.doesNotMatch(build, /Copy-Item \(Join-Path \$Runner "workload"\)/);
    assert.doesNotMatch(build, /node\.exe|nodejs|Node\.js/);
    assert.match(iss, /Excludes: "workload\\\*,src\\\*,runtime\\\*,fixtures\\\*,\*\.wgsl"/);
    const sandbox = fs.readFileSync(path.join(__dirname, "..", "src", "sandbox.js"), "utf8");
    assert.doesNotMatch(sandbox, /copyFileSync\(WORKLOAD_SRC/);
    assert.equal(fs.existsSync(path.join(__dirname, "..", "src", "workloads")), false);
    assert.equal(fs.existsSync(path.join(__dirname, "..", "src", "catalog.js")) && fs.readFileSync(path.join(__dirname, "..", "src", "catalog.js"), "utf8").includes("chb01_03.edf"), false);
    assert.equal(fs.existsSync(path.join(__dirname, "..", "src", "public", "heat-diffusion.wgsl")), false);
    assert.match(build, /\.wgsl/);
    assert.match(build, /client-identity\.json/);
    const workflow = fs.readFileSync(path.join(__dirname, "..", "..", ".github", "workflows", "build-windows-installer.yml"), "utf8");
    assert.match(workflow, /client-update\.json/);
    assert.match(workflow, /PaleBlueDot-Setup\.exe/);
    assert.match(workflow, /PaleBlueDot-Setup-\$\{GITHUB_SHA\}\.exe/);
    assert.match(workflow, /sha256/);
    const updateUpload = workflow.lastIndexOf('gh release upload pilot-latest "$UPDATE" --clobber');
    const commitUpload = workflow.indexOf('gh release upload pilot-latest "$COMMIT_EXE" --clobber');
    const createRelease = workflow.indexOf('gh release create pilot-latest "$COMMIT_EXE"');
    assert.ok(commitUpload > 0 && updateUpload > commitUpload, "publish the commit installer before client-update.json");
    assert.ok(createRelease > 0 && !workflow.includes('gh release create pilot-latest "$EXE" "$BUNDLE" "$MANIFEST" "$UPDATE"'));
    assert.match(iss, /Launch-PaleBlueDot\.ps1/);
    assert.match(iss, /PrivilegesRequired=lowest/);
    assert.doesNotMatch(iss, /skipifsilent/);
    const launch = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "Launch-PaleBlueDot.ps1"), "utf8");
    assert.match(launch, /schtasks\.exe/);
    assert.match(launch, /explorer\.exe/);
    assert.doesNotMatch(launch, /Win32_Process/);
    assert.match(launch, /GetProcessMitigationPolicy/);
  });

  it("restarts an unexpectedly exited desktop runner with backoff", () => {
    const host = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "desktop-host", "MainForm.cs"), "utf8");
    assert.match(host, /SuperviseRunner/);
    assert.match(host, /runner-supervisor\.json/);
    assert.match(host, /Math\.Min\(backoffMs \* 2, 30000\)/);
    assert.match(host, /The local runner exited unexpectedly and is restarting/);
    assert.match(host, /updateHandoff \|\| UpdaterIsRunning\(\)/);
    const program = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "desktop-host", "Program.cs"), "utf8");
    assert.match(program, /PaleBlueDotDesktopHost/);
    assert.match(program, /RelaunchCurrentProcessIfGuarded/);
    const clean = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "desktop-host", "CleanLaunch.cs"), "utf8");
    assert.match(clean, /GetProcessMitigationPolicy/);
    assert.match(clean, /schtasks\.exe/);
    assert.doesNotMatch(clean, /Win32_Process/);
    assert.match(clean, /RecentMarker/);
    const hostForm = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "desktop-host", "MainForm.cs"), "utf8");
    assert.match(hostForm, /FolderBrowserDialog/);
    assert.match(hostForm, /pickFolder/);
  });

  it("lets the desktop host keep PBD_DATA_DIR when the user already set it", () => {
    const host = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "desktop-host", "MainForm.cs"), "utf8");
    assert.match(host, /GetEnvironmentVariable\("PBD_DATA_DIR"\)/);
    assert.match(host, /PaleBlueDot/);
  });
});
