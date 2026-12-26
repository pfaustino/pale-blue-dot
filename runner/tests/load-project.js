"use strict";

const fs = require("fs");
const os = require("os");
const path = require("path");
const { pack } = require("../../boinc-server/pack");
const { loadProjectFile } = require("../src/project");
const { extractWorkloadBundle } = require("../src/boinc");

function loadProjectForTests() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-project-"));
  const packed = pack(dir);
  const projectDir = path.join(dir, "project");
  fs.mkdirSync(projectDir, { recursive: true });
  extractWorkloadBundle(packed.bundlePath, projectDir);
  loadProjectFile(path.join(projectDir, "project.json"));
  return { dir, projectDir, packed };
}

module.exports = { loadProjectForTests };
