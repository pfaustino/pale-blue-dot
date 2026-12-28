"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const {
  parseOpenNeuroPage,
  parseOpenNeuroKeys,
  parseNemarManifest,
  parsePhysionetRecords,
  sweepConfigs,
  buildSweepSlices,
} = require("../../boinc-server/lib/remote-catalog");
const { readEdf, lineLengthJob, sliceUrl } = require("../../boinc-server/workloads/epilepsy");
const catalog = require("../../boinc-server/catalog");
const { RESEARCH_CAUSES } = require("../../boinc-server/causes");
const { selectChannels, cpuLineSums } = require("../../boinc-server/lib/line-length");

function pad(text, width) {
  return String(text).padEnd(width, " ").slice(0, width);
}

function makeEdf(channels) {
  const ns = channels.length;
  const headerBytes = 256 + ns * 256;
  const header = Buffer.alloc(headerBytes, 0x20);
  header.write(pad("0", 8), 0);
  header.write(pad("test", 80), 8);
  header.write(pad("startdate", 80), 88);
  header.write(pad("01.01.01", 8), 168);
  header.write(pad("00.00.00", 8), 176);
  header.write(pad(String(headerBytes), 8), 184);
  header.write(pad("1", 8), 236);
  header.write(pad("4", 8), 244);
  header.write(pad(String(ns), 4), 252);
  let off = 256;
  for (let i = 0; i < ns; i++) header.write(pad(channels[i].label, 16), off + i * 16);
  off += ns * 16 + ns * 80 + ns * 8;
  for (let i = 0; i < ns; i++) header.write(pad("-100", 8), off + i * 8);
  off += ns * 8;
  for (let i = 0; i < ns; i++) header.write(pad("100", 8), off + i * 8);
  off += ns * 8;
  for (let i = 0; i < ns; i++) header.write(pad("-32768", 8), off + i * 8);
  off += ns * 8;
  for (let i = 0; i < ns; i++) header.write(pad("32767", 8), off + i * 8);
  off += ns * 8 + ns * 80;
  for (let i = 0; i < ns; i++) header.write(pad(String(channels[i].samples.length), 8), off + i * 8);
  const data = [];
  for (const channel of channels) {
    for (const sample of channel.samples) {
      const buf = Buffer.alloc(2);
      buf.writeInt16LE(sample, 0);
      data.push(buf);
    }
  }
  return Buffer.concat([header, ...data]);
}

describe("epilepsy remote catalogs and EDF generalization", () => {
  it("paginates OpenNeuro S3 listings and keeps only raw EEG/iEEG files", () => {
    const page1 = `<?xml version="1.0"?><ListBucketResult>
      <IsTruncated>true</IsTruncated>
      <NextContinuationToken>abc&amp;123</NextContinuationToken>
      <Contents><Key>ds005873/sub-001/eeg/sub-001_eeg.edf</Key></Contents>
      <Contents><Key>ds005873/derivatives/sub-001_eeg.edf</Key></Contents>
    </ListBucketResult>`;
    const page2 = `<?xml version="1.0"?><ListBucketResult>
      <IsTruncated>false</IsTruncated>
      <Contents><Key>ds005873/sub-002/eeg/sub-002_eeg.edf</Key></Contents>
      <Contents><Key>ds005873/sourcedata/sub-002_eeg.edf</Key></Contents>
      <Contents><Key>ds005873/sub-002/ieeg/sub-002_ieeg.edf</Key></Contents>
    </ListBucketResult>`;
    const first = parseOpenNeuroPage(page1);
    assert.equal(first.truncated, true);
    assert.equal(first.nextToken, "abc&123");
    const second = parseOpenNeuroPage(page2);
    const slices = parseOpenNeuroKeys(first.keys.concat(second.keys), {
      datasetId: "ds005873",
      prefix: "ds005873/",
      filterRegex: "_eeg\\.edf$",
      license: "CC0",
      source: "OpenNeuro ds005873",
      baseUrl: "https://s3.amazonaws.com/openneuro.org",
    });
    assert.deepEqual(slices.map((slice) => slice.file), [
      "ds005873/sub-001/eeg/sub-001_eeg.edf",
      "ds005873/sub-002/eeg/sub-002_eeg.edf",
    ]);
    assert.equal(slices[0].url, "https://s3.amazonaws.com/openneuro.org/ds005873/sub-001/eeg/sub-001_eeg.edf");
  });

  it("builds SeizeIT2 and later-tier download URLs from the slice instead of CHB-MIT", () => {
    assert.equal(
      sliceUrl(
        {
          file: "ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf",
          datasetId: "ds005873",
          url: "https://s3.amazonaws.com/openneuro.org/ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf",
        },
        "sub-005_ses-01_task-szMonitoring_run-24_eeg.edf",
        "ds005873"
      ),
      "https://s3.amazonaws.com/openneuro.org/ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf"
    );
    assert.equal(
      sliceUrl(
        {
          file: "ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf",
          datasetId: "ds005873",
        },
        "sub-005_ses-01_task-szMonitoring_run-24_eeg.edf",
        "ds005873"
      ),
      "https://s3.amazonaws.com/openneuro.org/ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf"
    );
    assert.equal(
      sliceUrl({ file: "PN00/PN00-1.edf", datasetId: "siena" }, "PN00-1.edf", "PN00"),
      "https://physionet.org/files/siena-scalp-eeg/1.0.0/PN00/PN00-1.edf"
    );
    assert.throws(() => sliceUrl({ file: "sub-01_ieeg.edf", datasetId: "nm000454" }, "sub-01_ieeg.edf", "nm000454"));
  });

  it("publishes per-tier mission metadata for the active mission card", () => {
    const epilepsy = RESEARCH_CAUSES.find((cause) => cause.id === "epilepsy");
    const tier3 = catalog.tierMission("epilepsy", 3, epilepsy);
    assert.equal(tier3.dataset, "OpenNeuro ds005873");
    assert.equal(tier3.license, "CC0");
    assert.match(tier3.studyTitle, /SeizeIT2/);
    const tier1 = catalog.tierMission("epilepsy", 1, epilepsy);
    assert.equal(tier1.dataset, "PhysioNet CHB-MIT");
    const packed = require("../../boinc-server/pack");
    assert.equal(typeof packed.pack, "function");
  });

  it("labels work units with the dataset for their own tier", () => {
    const epilepsy = RESEARCH_CAUSES.find((cause) => cause.id === "epilepsy");
    const alzheimers = RESEARCH_CAUSES.find((cause) => cause.id === "alzheimers");
    const staleTier3 = catalog.unitMission(
      "epilepsy",
      {
        unitId: "epilepsy-t3-0000",
        dataset: "PhysioNet CHB-MIT",
        slice: { id: "ds005873/sub-001_eeg.edf", datasetId: "ds005873", tier: 3 },
      },
      epilepsy
    );
    assert.equal(staleTier3.dataset, "OpenNeuro ds005873");
    assert.equal(staleTier3.license, "CC0");
    assert.match(staleTier3.studyTitle, /SeizeIT2/);

    const tier3Slice = catalog.expansionSlices("epilepsy", 3, "")[0];
    assert.equal(tier3Slice.source, "OpenNeuro ds005873");
    assert.equal(
      catalog.unitMission("epilepsy", { dataset: "PhysioNet CHB-MIT", slice: tier3Slice }, epilepsy).dataset,
      "OpenNeuro ds005873"
    );

    const adTier2 = catalog.expansionSlices("alzheimers", 2, "")[0];
    assert.equal(adTier2.source, "OpenNeuro ds004504 raw");
    assert.equal(
      catalog.unitMission(
        "alzheimers",
        { dataset: "OpenNeuro ds004504", slice: { subject: "sub-001", subset: "raw", tier: 2 } },
        alzheimers
      ).dataset,
      "OpenNeuro ds004504 raw"
    );
  });

  it("filters NEMAR manifests and builds a 32-config parameter sweep", () => {
    const slices = parseNemarManifest(
      [
        { path: "sub-01/eeg/sub-01_eeg.edf", url: "https://data.nemar.org/nm001121/v1.0.1/sub-01/eeg/sub-01_eeg.edf" },
        { path: "derivatives/sub-01_eeg.edf", url: "https://example.invalid/derivatives" },
        { path: "sub-01/eeg/sub-01_events.tsv", url: "https://example.invalid/events" },
      ],
      { datasetId: "nm001121", filterRegex: "_(eeg|ieeg)\\.edf$", license: "CC BY 4.0", source: "NEMAR nm001121" }
    );
    assert.equal(slices.length, 1);
    assert.equal(slices[0].url.includes("nm001121"), true);
    const configs = sweepConfigs({});
    assert.equal(configs.length, 32);
    const sweep = buildSweepSlices(
      parsePhysionetRecords("chb01/chb01_03.edf\n", {
        datasetId: "chbmit",
        baseUrl: "https://physionet.org/files/chbmit/1.0.0",
        filterSuffix: ".edf",
        idPrefix: false,
      }),
      { tier: 8 }
    );
    assert.equal(sweep.length, 32);
    assert.equal(sweep[0].sweepConfig.windowSec, 2);
    assert.equal(sweep[0].sweepConfig.stepSec, 1);
  });

  it("reads headerBytes, skips ECG and annotations, and keeps sweepConfig CPU parity", () => {
    const samples = Array.from({ length: 1024 }, (_, i) => (i % 40) - 20);
    const edf = readEdf(
      makeEdf([
        { label: "FP1-F7", samples },
        { label: "ECG", samples },
        { label: "EDF Annotations", samples: [0, 0, 0, 0] },
        { label: "F7-T7", samples: samples.map((v) => v + 1) },
      ])
    );
    assert.equal(edf.headerBytes, 256 + 4 * 256);
    const used = selectChannels(edf);
    assert.deepEqual(used.map((channel) => channel.label), ["FP1-F7", "F7-T7"]);
    const sweep = { windowSec: 2, stepSec: 1, thresholdMultiplier: 3.0 };
    const job = lineLengthJob(edf, sweep);
    assert.equal(job.plan.windowSec, 2);
    assert.equal(job.plan.stepSec, 1);
    assert.equal(job.plan.srate, 256);
    assert.equal(job.plan.window, 512);
    assert.equal(job.plan.step, 256);
    const again = cpuLineSums(job.packed, job.plan);
    assert.deepEqual(Array.from(again), Array.from(job.lineSums));
  });
});
