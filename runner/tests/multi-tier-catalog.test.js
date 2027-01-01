"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const path = require("path");
const catalog = require("../../boinc-server/catalog");
const { pack } = require("../../boinc-server/pack");
const {
  parsePhysionetRecords,
  parseOpenNeuroKeys,
  parseNdbcIndex,
  uniqueChemblLigands,
  uniqueAssayMolecules,
} = require("../../boinc-server/lib/remote-catalog");
const { parseStrideSeries } = require("../../boinc-server/workloads/parkinsons");
const os = require("os");

describe("multi-tier catalogs for every cause", () => {
  it("raises maxTier above the old two-tier pilot for all seven causes", () => {
    assert.equal(catalog.maxTier("epilepsy"), 8);
    assert.equal(catalog.maxTier("lung-cancer"), 5);
    assert.equal(catalog.maxTier("parkinsons"), 5);
    assert.equal(catalog.maxTier("alzheimers"), 4);
    assert.equal(catalog.maxTier("climate-oceans"), 3);
    assert.equal(catalog.maxTier("antimicrobial-resistance"), 5);
    assert.equal(catalog.maxTier("clean-energy"), 4);
    assert.equal(catalog.maxTier("neglected-diseases"), 2);
  });

  it("packs record-backed runtime tiers without putting datasets in the runner tree", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-pack-"));
    const packed = pack(dir);
    const project = JSON.parse(
      require("../src/datasets").extractZipEntry(packed.bundlePath, "project.json").toString("utf8")
    );
    for (const causeId of [
      "lung-cancer",
      "parkinsons",
      "alzheimers",
      "climate-oceans",
      "antimicrobial-resistance",
      "clean-energy",
    ]) {
      const entry = project.catalogs[causeId];
      assert.ok(entry.maxTier > 2, causeId);
      const runtime = entry.tiers[String(entry.maxTier)];
      assert.ok(runtime.records, causeId + " runtime records");
      assert.ok((runtime.offlineSlices || []).length > 0, causeId + " offline slices");
    }
    assert.equal(project.catalogs.epilepsy.maxTier, 8);
    assert.equal(fs.existsSync(path.join(__dirname, "..", "src", "public", "lung-cancer-docking.wgsl")), false);
  });

  it("builds ChEMBL, NDBC, gaitndd, and windowed EEG slices from real record shapes", async () => {
    const { loadRemoteCatalog } = require("../../boinc-server/lib/remote-catalog");
    const ligands = uniqueChemblLigands([
      {
        molecule_chembl_id: "CHEMBL1",
        canonical_smiles: "CCO",
        standard_relation: "=",
        pchembl_value: "7.1",
      },
      {
        molecule_chembl_id: "CHEMBL1",
        canonical_smiles: "CCO",
        standard_relation: "=",
        pchembl_value: "6.1",
      },
      {
        molecule_chembl_id: "CHEMBL2",
        canonical_smiles: "CCN",
        standard_relation: "=",
        pchembl_value: "5.2",
      },
    ]);
    assert.equal(ligands.length, 2);

    const mols = uniqueAssayMolecules([
      { molecule_chembl_id: "CHEMBL9", canonical_smiles: "CCO", standard_type: "MIC", standard_units: "nM", standard_value: "16000" },
      { molecule_chembl_id: "CHEMBL8", canonical_smiles: "CCN", standard_type: "Inhibition", standard_units: "%", standard_value: "44" },
    ]);
    assert.equal(mols.length, 2);
    assert.equal(mols.find((row) => row.id === "CHEMBL9").vals[0], 100);

    const gait = parsePhysionetRecords("park1\ncontrol1\n", {
      datasetId: "gaitndd",
      baseUrl: "https://physionet.org/files/gaitndd/1.0.0",
      recordSuffix: ".ts",
      filterSuffix: ".ts",
      license: "ODC-BY 1.0",
      source: "PhysioNet gaitndd",
    });
    assert.equal(gait.length, 2);
    assert.equal(gait[0].url, "https://physionet.org/files/gaitndd/1.0.0/park1.ts");

    const ndbc = parseNdbcIndex(fs.readFileSync(path.join(__dirname, "..", "fixtures", "climate-oceans", "stdmet-index.html"), "utf8"), {
      year: 2023,
    });
    assert.deepEqual(ndbc.map((slice) => slice.station), ["46026", "46042"]);

    const windows = parseOpenNeuroKeys(
      [
        "ds004504/derivatives/sub-001/eeg/sub-001_task-eyesclosed_eeg.set",
        "ds004504/sub-001/eeg/sub-001_task-eyesclosed_eeg.set",
      ],
      {
        datasetId: "ds004504",
        prefix: "ds004504/",
        filterRegex: "_eeg\\.set$",
        derivativesOnly: true,
        windowStarts: [0, 60],
        windowSec: 60,
        license: "CC0",
        source: "OpenNeuro ds004504",
      }
    );
    assert.equal(windows.length, 2);
    assert.equal(windows[0].windowStart, 0);
    assert.match(windows[0].file, /derivatives/);

    const strides = parseStrideSeries(fs.readFileSync(path.join(__dirname, "..", "fixtures", "parkinsons", "park1.ts"), "utf8"));
    assert.ok(strides.length >= 16);

    const batches = await loadRemoteCatalog(
      {
        kind: "chembl-ligand-batches",
        targetChemblId: "CHEMBL203",
        standardType: "IC50",
        batchSize: 32,
        pdbId: "1M17",
      },
      async () => JSON.stringify({ activities: [{}], page_meta: { total_count: 64 } }),
      { tier: 3 }
    );
    assert.equal(batches.length, 2);
    assert.equal(batches[0].activityStart, 0);
    assert.equal(batches[1].activityCount, 32);
  });

  it("labels higher-tier units with the dataset for that tier", () => {
    const prev = process.env.PBD_OFFLINE;
    process.env.PBD_OFFLINE = "1";
    const lung = catalog.expansionSlices("lung-cancer", 3, "")[0];
    assert.equal(lung.source, "ChEMBL CHEMBL203 · RCSB PDB 1M17");
    const park = catalog.expansionSlices("parkinsons", 3, "")[0];
    assert.equal(park.source, "PhysioNet gaitndd");
    const climate = catalog.expansionSlices("climate-oceans", 3, "")[0];
    assert.equal(climate.source, "NOAA NDBC");
    const amr = catalog.expansionSlices("antimicrobial-resistance", 3, "")[0];
    assert.equal(amr.assayChemblId, "CHEMBL4296187");
    const energy = catalog.expansionSlices("clean-energy", 3, "")[0];
    assert.equal(energy.snapshot, "jdft_3d-9-24-2025");
    if (prev == null) delete process.env.PBD_OFFLINE;
    else process.env.PBD_OFFLINE = prev;
  });
});
