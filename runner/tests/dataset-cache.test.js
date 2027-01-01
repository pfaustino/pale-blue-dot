"use strict";

const { describe, it, beforeEach, afterEach } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const cache = require("../src/dataset-cache");
const { getDataset } = require("../src/datasets");

function tempDir() {
  return fs.mkdtempSync(path.join(os.tmpdir(), "pbd-cache-"));
}

describe("dataset cache config and eviction", () => {
  const saved = {};
  const keys = ["PBD_DATASET_CACHE_DIR", "PBD_DATASET_CACHE_GB", "PBD_DATASET_MIN_FREE_GB", "PBD_OFFLINE"];

  beforeEach(() => {
    for (const key of keys) saved[key] = process.env[key];
    cache.releaseProcessPins();
  });

  afterEach(() => {
    for (const key of keys) {
      if (saved[key] == null) delete process.env[key];
      else process.env[key] = saved[key];
    }
    cache.releaseProcessPins();
  });

  it("parses cache size config", () => {
    assert.equal(cache.parseGb("20"), 20);
    assert.equal(cache.parseGb("5GB"), 5);
    assert.equal(cache.parseGb("nope"), null);
  });

  it("defaults to dataDir/datasets and honors a shared cache dir", () => {
    delete process.env.PBD_DATASET_CACHE_DIR;
    assert.equal(cache.cacheDir("/tmp/pbd-data"), path.join("/tmp/pbd-data", "datasets"));
    process.env.PBD_DATASET_CACHE_DIR = "/tmp/shared-cache";
    assert.equal(cache.cacheDir("/tmp/pbd-data"), "/tmp/shared-cache");
  });

  it("evicts least recently used files and keeps pinned files", () => {
    const dir = tempDir();
    process.env.PBD_DATASET_CACHE_GB = "0.00001";
    process.env.PBD_DATASET_MIN_FREE_GB = "0";
    const cause = path.join(dir, "datasets", "epilepsy");
    fs.mkdirSync(cause, { recursive: true });
    const oldFile = path.join(cause, "old.edf");
    const keepFile = path.join(cause, "keep.edf");
    fs.writeFileSync(oldFile, Buffer.alloc(8000, 1));
    const past = new Date(Date.now() - 60_000);
    fs.utimesSync(oldFile, past, past);
    fs.writeFileSync(keepFile, Buffer.alloc(8000, 2));
    cache.pinFile(keepFile);
    cache.maintain(dir, 0);
    assert.equal(fs.existsSync(keepFile), true);
    assert.equal(fs.existsSync(oldFile), false);
  });

  it("deletes exhausted-cause downloads and keeps active or open-unit files", () => {
    const dir = tempDir();
    process.env.PBD_DATASET_CACHE_GB = "20";
    process.env.PBD_DATASET_MIN_FREE_GB = "0";
    const epilepsy = path.join(dir, "datasets", "epilepsy");
    const parkinsons = path.join(dir, "datasets", "parkinsons");
    const lung = path.join(dir, "datasets", "lung-cancer");
    fs.mkdirSync(epilepsy, { recursive: true });
    fs.mkdirSync(parkinsons, { recursive: true });
    fs.mkdirSync(lung, { recursive: true });
    const active = path.join(epilepsy, "still-needed.edf");
    const finished = path.join(parkinsons, "parkinsons.data");
    const openUnit = path.join(lung, "chembl-egfr-ic50.json");
    fs.writeFileSync(active, Buffer.alloc(2000, 1));
    fs.writeFileSync(finished, Buffer.alloc(2000, 2));
    fs.writeFileSync(openUnit, Buffer.alloc(2000, 3));
    cache.protectUnits(dir, [{
      status: "queued",
      researchCause: "lung-cancer",
      slice: { file: "chembl-egfr-ic50.json", id: "egfr" },
    }]);
    cache.cleanupFinishedCauses(dir, ["parkinsons", "lung-cancer"]);
    assert.equal(fs.existsSync(active), true);
    assert.equal(fs.existsSync(finished), false);
    assert.equal(fs.existsSync(openUnit), true);
  });

  it("shares one cache across two data dirs", async () => {
    const root = tempDir();
    const shared = path.join(root, "shared");
    process.env.PBD_DATASET_CACHE_DIR = shared;
    process.env.PBD_OFFLINE = "1";
    const fixture = path.join(__dirname, "..", "fixtures", "epilepsy", "chb01_03.edf");
    const a = await getDataset({
      dataDir: path.join(root, "a"),
      causeId: "epilepsy",
      fileName: "chb01_03.edf",
      offline: true,
      fixturePath: fixture,
    });
    const b = await getDataset({
      dataDir: path.join(root, "b"),
      causeId: "epilepsy",
      fileName: "chb01_03.edf",
      offline: true,
      fixturePath: fixture,
    });
    assert.equal(a.path, b.path);
    assert.equal(a.path.startsWith(shared), true);
  });
});
