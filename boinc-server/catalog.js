"use strict";

const EPILEPSY_FILES = [
  "chb01/chb01_03.edf",
  "chb01/chb01_04.edf",
  "chb01/chb01_15.edf",
  "chb01/chb01_16.edf",
  "chb01/chb01_18.edf",
  "chb01/chb01_21.edf",
  "chb01/chb01_26.edf",
  "chb02/chb02_16.edf",
  "chb02/chb02_16+.edf",
  "chb02/chb02_19.edf",
  "chb03/chb03_01.edf",
  "chb03/chb03_02.edf",
  "chb03/chb03_03.edf",
  "chb03/chb03_04.edf",
  "chb03/chb03_34.edf",
  "chb03/chb03_35.edf",
  "chb03/chb03_36.edf",
  "chb04/chb04_05.edf",
  "chb04/chb04_08.edf",
  "chb04/chb04_28.edf",
  "chb05/chb05_06.edf",
  "chb05/chb05_13.edf",
  "chb05/chb05_16.edf",
  "chb05/chb05_17.edf",
  "chb05/chb05_22.edf",
  "chb06/chb06_01.edf",
  "chb06/chb06_04.edf",
  "chb06/chb06_09.edf",
  "chb06/chb06_10.edf",
  "chb06/chb06_13.edf",
  "chb06/chb06_18.edf",
  "chb06/chb06_24.edf",
  "chb07/chb07_12.edf",
  "chb07/chb07_13.edf",
  "chb07/chb07_18.edf",
  "chb08/chb08_02.edf",
  "chb08/chb08_05.edf",
  "chb08/chb08_11.edf",
  "chb08/chb08_13.edf",
  "chb08/chb08_21.edf",
  "chb09/chb09_06.edf",
  "chb09/chb09_08.edf",
  "chb09/chb09_19.edf",
  "chb10/chb10_12.edf",
  "chb10/chb10_20.edf",
  "chb10/chb10_27.edf",
  "chb10/chb10_30.edf",
  "chb10/chb10_31.edf",
  "chb10/chb10_38.edf",
  "chb10/chb10_89.edf",
  "chb11/chb11_82.edf",
  "chb11/chb11_92.edf",
  "chb11/chb11_99.edf",
  "chb12/chb12_06.edf",
  "chb12/chb12_08.edf",
  "chb12/chb12_09.edf",
  "chb12/chb12_10.edf",
  "chb12/chb12_11.edf",
  "chb12/chb12_23.edf",
  "chb12/chb12_27.edf",
  "chb12/chb12_28.edf",
  "chb12/chb12_29.edf",
  "chb12/chb12_33.edf",
  "chb12/chb12_36.edf",
  "chb12/chb12_38.edf",
  "chb12/chb12_42.edf",
  "chb13/chb13_19.edf",
  "chb13/chb13_21.edf",
  "chb13/chb13_40.edf",
  "chb13/chb13_55.edf",
  "chb13/chb13_58.edf",
  "chb13/chb13_59.edf",
  "chb13/chb13_60.edf",
  "chb13/chb13_62.edf",
  "chb14/chb14_03.edf",
  "chb14/chb14_04.edf",
  "chb14/chb14_06.edf",
  "chb14/chb14_11.edf",
  "chb14/chb14_17.edf",
  "chb14/chb14_18.edf",
  "chb14/chb14_27.edf",
  "chb15/chb15_06.edf",
  "chb15/chb15_10.edf",
  "chb15/chb15_15.edf",
  "chb15/chb15_17.edf",
  "chb15/chb15_20.edf",
  "chb15/chb15_22.edf",
  "chb15/chb15_28.edf",
  "chb15/chb15_31.edf",
  "chb15/chb15_40.edf",
  "chb15/chb15_46.edf",
  "chb15/chb15_49.edf",
  "chb15/chb15_52.edf",
  "chb15/chb15_54.edf",
  "chb15/chb15_62.edf",
  "chb16/chb16_10.edf",
  "chb16/chb16_11.edf",
  "chb16/chb16_14.edf",
  "chb16/chb16_16.edf",
  "chb16/chb16_17.edf",
  "chb16/chb16_18.edf",
  "chb17/chb17a_03.edf",
  "chb17/chb17a_04.edf",
  "chb17/chb17b_63.edf",
  "chb18/chb18_29.edf",
  "chb18/chb18_30.edf",
  "chb18/chb18_31.edf",
  "chb18/chb18_32.edf",
  "chb18/chb18_35.edf",
  "chb18/chb18_36.edf",
  "chb19/chb19_28.edf",
  "chb19/chb19_29.edf",
  "chb19/chb19_30.edf",
  "chb20/chb20_12.edf",
  "chb20/chb20_13.edf",
  "chb20/chb20_14.edf",
  "chb20/chb20_15.edf",
  "chb20/chb20_16.edf",
  "chb20/chb20_68.edf",
  "chb21/chb21_19.edf",
  "chb21/chb21_20.edf",
  "chb21/chb21_21.edf",
  "chb21/chb21_22.edf",
  "chb22/chb22_20.edf",
  "chb22/chb22_25.edf",
  "chb22/chb22_38.edf",
  "chb23/chb23_06.edf",
  "chb23/chb23_08.edf",
  "chb23/chb23_09.edf",
  "chb24/chb24_01.edf",
  "chb24/chb24_03.edf",
  "chb24/chb24_04.edf",
  "chb24/chb24_06.edf",
  "chb24/chb24_07.edf",
  "chb24/chb24_09.edf",
  "chb24/chb24_11.edf",
  "chb24/chb24_13.edf",
  "chb24/chb24_14.edf",
  "chb24/chb24_15.edf",
  "chb24/chb24_17.edf",
  "chb24/chb24_21.edf"
];
const GAIT_FILES = [
  "GaCo01_01.txt",
  "GaCo02_01.txt",
  "GaCo02_02.txt",
  "GaCo03_01.txt",
  "GaCo03_02.txt",
  "GaCo04_01.txt",
  "GaCo04_02.txt",
  "GaCo05_01.txt",
  "GaCo05_02.txt",
  "GaCo06_01.txt",
  "GaCo06_02.txt",
  "GaCo07_01.txt",
  "GaCo07_02.txt",
  "GaCo08_01.txt",
  "GaCo08_02.txt",
  "GaCo09_01.txt",
  "GaCo09_02.txt",
  "GaCo10_01.txt",
  "GaCo10_02.txt",
  "GaCo11_01.txt",
  "GaCo12_01.txt",
  "GaCo13_01.txt",
  "GaCo13_02.txt",
  "GaCo13_10.txt",
  "GaCo14_01.txt",
  "GaCo14_02.txt",
  "GaCo14_10.txt",
  "GaCo15_01.txt",
  "GaCo15_02.txt",
  "GaCo15_10.txt",
  "GaCo16_01.txt",
  "GaCo16_02.txt",
  "GaCo16_10.txt",
  "GaCo17_01.txt",
  "GaCo17_02.txt",
  "GaCo17_10.txt",
  "GaCo22_01.txt",
  "GaCo22_10.txt",
  "GaPt03_01.txt",
  "GaPt04_01.txt",
  "GaPt05_01.txt",
  "GaPt06_01.txt",
  "GaPt07_01.txt",
  "GaPt07_02.txt",
  "GaPt08_01.txt",
  "GaPt08_02.txt",
  "GaPt09_01.txt",
  "GaPt09_02.txt",
  "GaPt12_01.txt",
  "GaPt12_02.txt",
  "GaPt13_01.txt",
  "GaPt13_02.txt",
  "GaPt13_10.txt",
  "GaPt14_01.txt",
  "GaPt14_02.txt",
  "GaPt14_10.txt",
  "GaPt15_01.txt",
  "GaPt15_02.txt",
  "GaPt15_10.txt",
  "GaPt16_01.txt",
  "GaPt16_02.txt",
  "GaPt16_10.txt",
  "GaPt17_01.txt",
  "GaPt17_02.txt",
  "GaPt17_10.txt",
  "GaPt18_01.txt",
  "GaPt18_02.txt",
  "GaPt18_10.txt",
  "GaPt19_01.txt",
  "GaPt19_02.txt",
  "GaPt19_10.txt",
  "GaPt20_01.txt",
  "GaPt20_02.txt",
  "GaPt20_10.txt",
  "GaPt21_01.txt",
  "GaPt21_02.txt",
  "GaPt21_10.txt",
  "GaPt22_01.txt",
  "GaPt22_02.txt",
  "GaPt22_10.txt",
  "GaPt23_01.txt",
  "GaPt23_02.txt",
  "GaPt23_10.txt",
  "GaPt24_01.txt",
  "GaPt24_02.txt",
  "GaPt24_10.txt",
  "GaPt25_01.txt",
  "GaPt25_02.txt",
  "GaPt25_10.txt",
  "GaPt26_01.txt",
  "GaPt26_02.txt",
  "GaPt26_10.txt",
  "GaPt27_01.txt",
  "GaPt27_02.txt",
  "GaPt27_10.txt",
  "GaPt28_01.txt",
  "GaPt28_02.txt",
  "GaPt28_10.txt",
  "GaPt29_01.txt",
  "GaPt29_02.txt",
  "GaPt29_10.txt",
  "GaPt30_01.txt",
  "GaPt30_02.txt",
  "GaPt30_10.txt",
  "GaPt31_01.txt",
  "GaPt31_02.txt",
  "GaPt31_10.txt",
  "GaPt32_01.txt",
  "GaPt32_02.txt",
  "GaPt32_10.txt",
  "GaPt33_01.txt",
  "GaPt33_02.txt",
  "GaPt33_10.txt",
  "JuCo01_01.txt",
  "JuCo02_01.txt",
  "JuCo03_01.txt",
  "JuCo04_01.txt",
  "JuCo05_01.txt",
  "JuCo06_01.txt",
  "JuCo07_01.txt",
  "JuCo08_01.txt",
  "JuCo09_01.txt",
  "JuCo11_01.txt",
  "JuCo12_01.txt",
  "JuCo13_01.txt",
  "JuCo14_01.txt",
  "JuCo15_01.txt",
  "JuCo16_01.txt",
  "JuCo17_01.txt",
  "JuCo18_01.txt",
  "JuCo19_01.txt",
  "JuCo20_01.txt",
  "JuCo21_01.txt",
  "JuCo22_01.txt",
  "JuCo23_01.txt",
  "JuCo24_01.txt",
  "JuCo25_01.txt",
  "JuCo26_01.txt",
  "JuPt01_01.txt",
  "JuPt01_02.txt",
  "JuPt01_03.txt",
  "JuPt01_04.txt",
  "JuPt01_05.txt",
  "JuPt01_06.txt",
  "JuPt02_01.txt",
  "JuPt03_01.txt",
  "JuPt03_02.txt",
  "JuPt03_03.txt",
  "JuPt03_04.txt",
  "JuPt03_05.txt",
  "JuPt03_06.txt",
  "JuPt03_07.txt",
  "JuPt04_01.txt",
  "JuPt05_01.txt",
  "JuPt06_01.txt",
  "JuPt06_02.txt",
  "JuPt06_03.txt",
  "JuPt06_04.txt",
  "JuPt06_05.txt",
  "JuPt06_06.txt",
  "JuPt06_07.txt",
  "JuPt07_01.txt",
  "JuPt08_01.txt",
  "JuPt09_01.txt",
  "JuPt09_02.txt",
  "JuPt09_03.txt",
  "JuPt09_04.txt",
  "JuPt09_05.txt",
  "JuPt10_01.txt",
  "JuPt10_02.txt",
  "JuPt10_03.txt",
  "JuPt10_04.txt",
  "JuPt10_05.txt",
  "JuPt10_06.txt",
  "JuPt10_07.txt",
  "JuPt11_01.txt",
  "JuPt11_02.txt",
  "JuPt11_03.txt",
  "JuPt11_04.txt",
  "JuPt11_05.txt",
  "JuPt11_06.txt",
  "JuPt11_07.txt",
  "JuPt12_01.txt",
  "JuPt13_01.txt",
  "JuPt14_01.txt",
  "JuPt15_01.txt",
  "JuPt15_02.txt",
  "JuPt15_03.txt",
  "JuPt15_04.txt",
  "JuPt15_05.txt",
  "JuPt15_06.txt",
  "JuPt15_07.txt",
  "JuPt16_01.txt",
  "JuPt17_01.txt",
  "JuPt18_01.txt",
  "JuPt19_01.txt",
  "JuPt20_01.txt",
  "JuPt20_02.txt",
  "JuPt20_03.txt",
  "JuPt20_04.txt",
  "JuPt20_05.txt",
  "JuPt20_06.txt",
  "JuPt20_07.txt",
  "JuPt21_01.txt",
  "JuPt21_02.txt",
  "JuPt21_03.txt",
  "JuPt21_04.txt",
  "JuPt21_05.txt",
  "JuPt21_06.txt",
  "JuPt21_07.txt",
  "JuPt22_01.txt",
  "JuPt23_01.txt",
  "JuPt23_02.txt",
  "JuPt23_03.txt",
  "JuPt23_04.txt",
  "JuPt23_05.txt",
  "JuPt23_06.txt",
  "JuPt23_07.txt",
  "JuPt24_01.txt",
  "JuPt24_02.txt",
  "JuPt25_01.txt",
  "JuPt26_01.txt",
  "JuPt26_03.txt",
  "JuPt26_04.txt",
  "JuPt26_05.txt",
  "JuPt26_06.txt",
  "JuPt26_07.txt",
  "JuPt27_01.txt",
  "JuPt28_01.txt",
  "JuPt28_02.txt",
  "JuPt28_03.txt",
  "JuPt28_04.txt",
  "JuPt28_05.txt",
  "JuPt28_06.txt",
  "JuPt28_07.txt",
  "JuPt29_01.txt",
  "JuPt29_02.txt",
  "JuPt29_03.txt",
  "JuPt29_04.txt",
  "JuPt29_05.txt",
  "JuPt29_06.txt",
  "JuPt29_07.txt",
  "SiCo01_01.txt",
  "SiCo03_01.txt",
  "SiCo04_01.txt",
  "SiCo05_01.txt",
  "SiCo06_01.txt",
  "SiCo07_01.txt",
  "SiCo08_01.txt",
  "SiCo09_01.txt",
  "SiCo10_01.txt",
  "SiCo11_01.txt",
  "SiCo12_01.txt",
  "SiCo13_01.txt",
  "SiCo14_01.txt",
  "SiCo15_01.txt",
  "SiCo16_01.txt",
  "SiCo17_01.txt",
  "SiCo18_01.txt",
  "SiCo19_01.txt",
  "SiCo20_01.txt",
  "SiCo21_01.txt",
  "SiCo22_01.txt",
  "SiCo23_01.txt",
  "SiCo24_01.txt",
  "SiCo25_01.txt",
  "SiCo26_01.txt",
  "SiCo27_01.txt",
  "SiCo28_01.txt",
  "SiCo29_01.txt",
  "SiCo30_01.txt",
  "SiPt02_01.txt",
  "SiPt04_01.txt",
  "SiPt05_01.txt",
  "SiPt07_01.txt",
  "SiPt08_01.txt",
  "SiPt09_01.txt",
  "SiPt10_01.txt",
  "SiPt12_01.txt",
  "SiPt13_01.txt",
  "SiPt14_01.txt",
  "SiPt15_01.txt",
  "SiPt16_01.txt",
  "SiPt17_01.txt",
  "SiPt18_01.txt",
  "SiPt19_01.txt",
  "SiPt20_01.txt",
  "SiPt21_01.txt",
  "SiPt22_01.txt",
  "SiPt23_01.txt",
  "SiPt24_01.txt",
  "SiPt25_01.txt",
  "SiPt27_01.txt",
  "SiPt28_01.txt",
  "SiPt29_01.txt",
  "SiPt30_01.txt",
  "SiPt31_01.txt",
  "SiPt32_01.txt",
  "SiPt33_01.txt",
  "SiPt34_01.txt",
  "SiPt35_01.txt",
  "SiPt36_01.txt",
  "SiPt37_01.txt",
  "SiPt38_01.txt",
  "SiPt39_01.txt",
  "SiPt40_01.txt"
];
const AD_SUBJECTS = ["sub-001","sub-002","sub-003","sub-004","sub-005","sub-006","sub-007","sub-008","sub-009","sub-010","sub-011","sub-012","sub-013","sub-014","sub-015","sub-016","sub-017","sub-018","sub-019","sub-020","sub-021","sub-022","sub-023","sub-024","sub-025","sub-026","sub-027","sub-028","sub-029","sub-030","sub-031","sub-032","sub-033","sub-034","sub-035","sub-036","sub-037","sub-038","sub-039","sub-040","sub-041","sub-042","sub-043","sub-044","sub-045","sub-046","sub-047","sub-048","sub-049","sub-050","sub-051","sub-052","sub-053","sub-054","sub-055","sub-056","sub-057","sub-058","sub-059","sub-060","sub-061","sub-062","sub-063","sub-064","sub-065","sub-066","sub-067","sub-068","sub-069","sub-070","sub-071","sub-072","sub-073","sub-074","sub-075","sub-076","sub-077","sub-078","sub-079","sub-080","sub-081","sub-082","sub-083","sub-084","sub-085","sub-086","sub-087","sub-088"];
const BUOYS = ["46042","46026","46011","46025","41002","42001","44013","51001","46001","46002","46005","46006","44025","41010"];

function offline() {
  return process.env.PBD_OFFLINE === "1";
}

function slicesFor(causeId) {
  const off = offline();
  if (causeId === "epilepsy") {
    const files = off ? ["chb01/chb01_03.edf", "chb01/chb01_04.edf"] : EPILEPSY_FILES;
    return files.map((file, index) =>
      slice(index, files.length, file, file.split("/").pop(), {
        file,
        caseId: file.split("/")[0],
        datasetId: "chbmit",
        license: "ODC-BY 1.0",
        source: "PhysioNet CHB-MIT",
        tier: 1,
      })
    );
  }
  if (causeId === "parkinsons") {
    const files = off ? ["GaCo01_01.txt", "GaPt03_01.txt", "GaCo02_01.txt", "GaPt04_01.txt"] : GAIT_FILES.filter((file) => /_01\.txt$/.test(file));
    return files.map((file, index) => slice(index, files.length, file, file, { file }));
  }
  if (causeId === "alzheimers") {
    const subjects = off ? ["sub-001", "sub-002", "sub-003", "sub-004"] : AD_SUBJECTS;
    return subjects.map((id, index) =>
      slice(index, subjects.length, id, id, {
        subject: id,
        subset: "derivatives",
        tier: 1,
        datasetId: "ds004504",
        source: "OpenNeuro ds004504",
        license: "CC0",
      })
    );
  }
  if (causeId === "climate-oceans") {
    const stations = off ? ["46042", "46025", "44025", "41010"] : BUOYS;
    return stations.map((station, index) => slice(index, stations.length, station, "NOAA buoy " + station, { station }));
  }
  if (causeId === "lung-cancer") {
    const ligandTotal = off ? 8 : 100;
    const batch = off ? 4 : 32;
    const total = Math.ceil(ligandTotal / batch);
    return Array.from({ length: total }, (_, index) => {
      const ligandStart = index * batch;
      const ligandCount = Math.min(batch, ligandTotal - ligandStart);
      return slice(index, total, "ligands-" + ligandStart, "EGFR ligands " + (ligandStart + 1) + "–" + (ligandStart + ligandCount), {
        ligandIndex: ligandStart,
        ligandStart,
        ligandCount,
      });
    });
  }
  if (causeId === "antimicrobial-resistance") {
    const size = off ? 5 : 1000;
    const totalMols = off ? 20 : 21505;
    const total = Math.ceil(totalMols / size);
    return Array.from({ length: total }, (_, index) => {
      const start = index * size;
      const end = Math.min(totalMols, start + size);
      return slice(index, total, "mols-" + start + "-" + end, "molecules " + start + "–" + end, { start, end, size });
    });
  }
  if (causeId === "clean-energy") {
    const size = off ? 4 : 2000;
    const totalMats = off ? 12 : 75993;
    const total = Math.ceil(totalMats / size);
    return Array.from({ length: total }, (_, index) => {
      const start = index * size;
      const end = Math.min(totalMats, start + size);
      return slice(index, total, "jarvis-" + start + "-" + end, "JARVIS-DFT batch #" + (index + 1), { start, end, size });
    });
  }
  if (causeId === "neglected-diseases") {
    return vinaSlices(1, off);
  }
  return [];
}

const VINA_LIGAND_COUNT = 8;

function vinaSlices(tier, off) {
  const ligandTotal = off ? 2 : VINA_LIGAND_COUNT;
  const batch = off ? 1 : VINA_LIGAND_COUNT;
  const exhaustiveness = off ? 1 : tier === 2 ? 32 : 16;
  const total = Math.ceil(ligandTotal / batch);
  return Array.from({ length: total }, (_, index) => {
    const ligandStart = index * batch;
    const ligandCount = Math.min(batch, ligandTotal - ligandStart);
    return slice(index, total, "vina-t" + tier + "-" + ligandStart, "Zika NS5 ligands " + (ligandStart + 1) + "–" + (ligandStart + ligandCount), {
      ligandStart,
      ligandCount,
      exhaustiveness,
      seed: 1701,
      pdbId: "5U04",
      tier,
      datasetId: "5U04",
      source: "RCSB PDB 5U04 · PubChem 3D",
      license: "CC0 1.0 / NCBI PubChem public data",
    });
  });
}

function slice(index, total, id, label, extra) {
  return {
    index,
    total,
    id,
    label,
    progress: "Slice " + (index + 1) + " of " + total + " · " + label,
    ...extra,
  };
}

function catalogSize(causeId) {
  return slicesFor(causeId).length;
}

function sliceAt(causeId, index) {
  return slicesFor(causeId)[index] || null;
}

const EPILEPSY_TIER_LABELS = {
  1: "Tier 1 · Seizure-annotated CHB-MIT (141 recordings)",
  2: "Tier 2 · Full CHB-MIT (686 recordings)",
  3: "Tier 3 · OpenNeuro ds005873 SeizeIT2 wearable EEG",
  4: "Tier 4 · OpenNeuro ds007095 RNS epilepsy iEEG",
  5: "Tier 5 · NEMAR nm000454 Penn 3T-7T epilepsy iEEG",
  6: "Tier 6 · Helsinki neonatal seizures and Siena scalp EEG",
  7: "Tier 7 · Additional CC0/CC-BY OpenNeuro and NEMAR epilepsy corpora",
  8: "Tier 8 · 32-configuration line-length parameter sweep",
};

function epilepsyRecords(tier) {
  const n = Number(tier) || 1;
  if (n === 2) {
    return {
      kind: "physionet-records",
      datasetId: "chbmit",
      url: "https://physionet.org/files/chbmit/1.0.0/RECORDS",
      baseUrl: "https://physionet.org/files/chbmit/1.0.0",
      filterSuffix: ".edf",
      license: "ODC-BY 1.0",
      source: "PhysioNet CHB-MIT",
      idPrefix: false,
      fixture: "epilepsy/RECORDS",
    };
  }
  if (n === 3) {
    return {
      kind: "openneuro-s3",
      datasetId: "ds005873",
      prefix: "ds005873/",
      url: "https://s3.amazonaws.com/openneuro.org/?list-type=2&prefix=ds005873/",
      baseUrl: "https://s3.amazonaws.com/openneuro.org",
      filterRegex: "_eeg\\.edf$",
      license: "CC0",
      source: "OpenNeuro ds005873",
      fixture: "epilepsy/s3-ds005873.xml",
    };
  }
  if (n === 4) {
    return {
      kind: "openneuro-s3",
      datasetId: "ds007095",
      prefix: "ds007095/",
      url: "https://s3.amazonaws.com/openneuro.org/?list-type=2&prefix=ds007095/",
      baseUrl: "https://s3.amazonaws.com/openneuro.org",
      filterRegex: "_ieeg\\.edf$",
      license: "CC0",
      source: "OpenNeuro ds007095",
      fixture: "epilepsy/s3-ds007095.xml",
    };
  }
  if (n === 5) {
    return {
      kind: "nemar-manifest",
      datasetId: "nm000454",
      url: "https://data.nemar.org/nm000454/v1.0.2/manifest.json",
      filterRegex: "_(eeg|ieeg)\\.edf$",
      license: "CC BY 4.0",
      source: "NEMAR nm000454",
      fixture: "epilepsy/nemar-nm000454.json",
    };
  }
  if (n === 6) {
    return [
      {
        kind: "nemar-manifest",
        datasetId: "nm001121",
        url: "https://data.nemar.org/nm001121/v1.0.1/manifest.json",
        filterRegex: "_(eeg|ieeg)\\.edf$",
        license: "CC BY 4.0",
        source: "NEMAR nm001121",
        fixture: "epilepsy/nemar-nm001121.json",
      },
      {
        kind: "physionet-records",
        datasetId: "siena",
        url: "https://physionet.org/files/siena-scalp-eeg/1.0.0/RECORDS",
        baseUrl: "https://physionet.org/files/siena-scalp-eeg/1.0.0",
        filterSuffix: ".edf",
        license: "CC BY 4.0",
        source: "PhysioNet Siena Scalp EEG",
        fixture: "epilepsy/SIENA-RECORDS",
      },
    ];
  }
  if (n === 7) {
    const openneuro = [
      ["ds004100", "_ieeg\\.edf$"],
      ["ds004752", "_eeg\\.edf$"],
      ["ds003876", "_ieeg\\.edf$"],
      ["ds005398", "_ieeg\\.edf$"],
      ["ds003555", "_eeg\\.edf$"],
      ["ds004944", "_ieeg\\.edf$"],
    ].map(([datasetId, filterRegex]) => ({
      kind: "openneuro-s3",
      datasetId,
      prefix: datasetId + "/",
      url: "https://s3.amazonaws.com/openneuro.org/?list-type=2&prefix=" + datasetId + "/",
      baseUrl: "https://s3.amazonaws.com/openneuro.org",
      filterRegex,
      license: "CC0",
      source: "OpenNeuro " + datasetId,
      fixture: "epilepsy/s3-" + datasetId + ".xml",
    }));
    const nemar = ["nm000402", "nm000373"].map((datasetId) => ({
      kind: "nemar-manifest",
      datasetId,
      url: "https://data.nemar.org/" + datasetId + "/v1.0.0/manifest.json",
      filterRegex: "_(eeg|ieeg)\\.edf$",
      license: "CC BY 4.0",
      source: "NEMAR " + datasetId,
      fixture: "epilepsy/nemar-" + datasetId + ".json",
    }));
    return openneuro.concat(nemar);
  }
  if (n === 8) {
    return {
      kind: "parameter-sweep",
      windows: [2, 4, 8, 16],
      stepRatios: [0.5, 1.0],
      thresholds: [2.0, 2.5, 3.0, 3.5],
      sources: [epilepsyRecords(2), epilepsyRecords(3), epilepsyRecords(4), epilepsyRecords(5), epilepsyRecords(6)],
      license: "mixed",
      source: "CHB-MIT + SeizeIT2 + RNS + Penn + Helsinki + Siena",
    };
  }
  return null;
}

const CAUSE_TIER_LABELS = {
  "lung-cancer": {
    1: "Tier 1 · First ChEMBL EGFR ligands",
    2: "Tier 2 · Deeper ChEMBL_37 EGFR compounds",
    3: "Tier 3 · Full ChEMBL CHEMBL203 IC50 ligands vs PDB 1M17",
    4: "Tier 4 · Related EGFR-family ChEMBL targets",
    5: "Tier 5 · Additional RCSB EGFR structures",
  },
  parkinsons: {
    1: "Tier 1 · Primary gait recordings",
    2: "Tier 2 · Remaining gaitpdb recordings",
    3: "Tier 3 · PhysioNet gaitndd stride series",
    4: "Tier 4 · PhysioNet umwdb walking strides",
    5: "Tier 5 · PhysioNet gaitdb stride intervals",
  },
  alzheimers: {
    1: "Tier 1 · Preprocessed ds004504 derivatives",
    2: "Tier 2 · Raw OpenNeuro ds004504 EEG",
    3: "Tier 3 · Windowed ds004504 derivative EEG",
    4: "Tier 4 · Windowed ds004504 raw EEG",
  },
  "climate-oceans": {
    1: "Tier 1 · Long-running NOAA buoys",
    2: "Tier 2 · Additional NOAA NDBC buoys",
    3: "Tier 3 · Full NOAA NDBC 2023 stdmet archive",
  },
  "antimicrobial-resistance": {
    1: "Tier 1 · CO-ADD similarity screen",
    2: "Tier 2 · Radius-3 CO-ADD similarity screen",
    3: "Tier 3 · CO-ADD CHEMBL4296187 inhibition screen",
    4: "Tier 4 · CO-ADD CHEMBL4296802 MIC screen",
    5: "Tier 5 · Remaining CO-ADD antimicrobial assays",
  },
  "neglected-diseases": {
    1: "Tier 1 · AutoDock Vina sample against Zika NS5",
    2: "Tier 2 · Higher-exhaustiveness AutoDock Vina pass",
  },
  "clean-energy": {
    1: "Tier 1 · JARVIS-DFT materials screen",
    2: "Tier 2 · JARVIS photovoltaic ranking pass",
    3: "Tier 3 · JARVIS-DFT 2025 materials screen",
    4: "Tier 4 · JARVIS-DFT 2025 photovoltaic ranking pass",
  },
};

function tierLabel(causeId, tier) {
  const n = Number(tier) || 1;
  if (causeId === "epilepsy") {
    return EPILEPSY_TIER_LABELS[n] || "Tier " + n;
  }
  const labels = CAUSE_TIER_LABELS[causeId];
  if (labels && labels[n]) return labels[n];
  return "Tier " + n;
}

function expansionSlices(causeId, tier, recordsText) {
  const off = offline();
  const n = Number(tier) || 1;
  if (n <= 1) return slicesFor(causeId);
  if (causeId === "epilepsy") {
    if (n === 2) {
      const text = recordsText || "";
      const files = text.split(/\r?\n/).map((line) => line.trim()).filter((line) => line.endsWith(".edf"));
      const list = files.length ? files : off ? ["chb01/chb01_03.edf", "chb01/chb01_04.edf", "chb01/chb01_01.edf", "chb01/chb01_02.edf"] : [];
      return list.map((file, index) =>
        slice(index, list.length, file, file.split("/").pop(), {
          file,
          caseId: file.split("/")[0],
          tier: 2,
          datasetId: "chbmit",
          license: "ODC-BY 1.0",
          source: "PhysioNet CHB-MIT",
          url: "https://physionet.org/files/chbmit/1.0.0/" + file,
        })
      );
    }
    const offline = {
      3: [
        slice(0, 2, "ds005873/sub-001_eeg.edf", "sub-001_eeg.edf", {
          file: "sub-001_eeg.edf",
          datasetId: "ds005873",
          license: "CC0",
          source: "OpenNeuro ds005873",
          tier: 3,
        }),
        slice(1, 2, "ds005873/sub-002_eeg.edf", "sub-002_eeg.edf", {
          file: "sub-002_eeg.edf",
          datasetId: "ds005873",
          license: "CC0",
          source: "OpenNeuro ds005873",
          tier: 3,
        }),
      ],
      4: [
        slice(0, 1, "ds007095/sub-01_ieeg.edf", "sub-01_ieeg.edf", {
          file: "sub-01_ieeg.edf",
          datasetId: "ds007095",
          license: "CC0",
          source: "OpenNeuro ds007095",
          tier: 4,
        }),
      ],
      5: [
        slice(0, 1, "nm000454/sub-PID02_ieeg.edf", "sub-PID02_ieeg.edf", {
          file: "sub-PID02_ieeg.edf",
          datasetId: "nm000454",
          license: "CC BY 4.0",
          source: "NEMAR nm000454",
          tier: 5,
        }),
      ],
      6: [
        slice(0, 2, "nm001121/sub-01_eeg.edf", "sub-01_eeg.edf", {
          file: "sub-01_eeg.edf",
          datasetId: "nm001121",
          license: "CC BY 4.0",
          source: "NEMAR nm001121",
          tier: 6,
        }),
        slice(1, 2, "siena/PN00-1.edf", "PN00-1.edf", {
          file: "PN00/PN00-1.edf",
          datasetId: "siena",
          license: "CC BY 4.0",
          source: "PhysioNet Siena Scalp EEG",
          tier: 6,
        }),
      ],
      7: [
        slice(0, 1, "ds004100/sub-HUP060_ieeg.edf", "sub-HUP060_ieeg.edf", {
          file: "sub-HUP060_ieeg.edf",
          datasetId: "ds004100",
          license: "CC0",
          source: "OpenNeuro ds004100",
          tier: 7,
        }),
      ],
    };
    if (n === 8) {
      const bases = expansionSlices("epilepsy", 2, recordsText).slice(0, off ? 2 : 2);
      const configs = [
        { windowSec: 2, stepSec: 1, stepRatio: 0.5, thresholdMultiplier: 2.0 },
        { windowSec: 4, stepSec: 2, stepRatio: 0.5, thresholdMultiplier: 2.5 },
      ];
      const out = [];
      for (const base of bases) {
        for (const sweepConfig of configs) {
          out.push(
            slice(out.length, 0, "sweep:" + base.id + ":w" + sweepConfig.windowSec, base.label, {
              ...base,
              id: "sweep:" + base.id + ":w" + sweepConfig.windowSec + ":t" + sweepConfig.thresholdMultiplier,
              sweepConfig,
              tier: 8,
            })
          );
        }
      }
      return out.map((item, index) => ({ ...item, index, total: out.length, progress: "Slice " + (index + 1) + " of " + out.length + " · " + item.label }));
    }
    if (off) return offline[n] || [];
    return [];
  }
  if (n === 2) {
    if (causeId === "parkinsons") {
      const files = off ? ["GaCo01_01.txt", "GaPt03_01.txt", "GaCo02_01.txt", "GaPt04_01.txt", "GaCo02_02.txt", "GaCo03_02.txt"] : GAIT_FILES;
      return files.map((file, index) => slice(index, files.length, file, file, { file, tier: 2 }));
    }
    if (causeId === "alzheimers") {
      const subjects = off ? ["sub-001", "sub-002", "sub-003", "sub-004"] : AD_SUBJECTS;
      return subjects.map((id, index) =>
        slice(index, subjects.length, "raw/" + id, id + " raw", {
          subject: id,
          subset: "raw",
          tier: 2,
          datasetId: "ds004504",
          source: "OpenNeuro ds004504 raw",
          license: "CC0",
        })
      );
    }
    if (causeId === "climate-oceans") {
      const stations = off
        ? ["46042", "46025", "44025", "41010", "46026", "46011"]
        : BUOYS.concat(["46012", "46013", "46014", "46015", "46022", "46023", "46027", "46028", "46029", "46047", "46050", "46053", "46054", "46059", "46069", "46086"]);
      return stations.map((station, index) => slice(index, stations.length, station, "NOAA buoy " + station, { station, tier: 2 }));
    }
    if (causeId === "lung-cancer") {
      const ligandTotal = off ? 10 : 500;
      const batch = off ? 4 : 32;
      const total = Math.ceil(ligandTotal / batch);
      return Array.from({ length: total }, (_, index) => {
        const ligandStart = index * batch;
        const ligandCount = Math.min(batch, ligandTotal - ligandStart);
        return slice(index, total, "ligands-" + ligandStart, "EGFR ligands " + (ligandStart + 1) + "–" + (ligandStart + ligandCount), {
          ligandIndex: ligandStart,
          ligandStart,
          ligandCount,
          tier: 2,
        });
      });
    }
    if (causeId === "antimicrobial-resistance") {
      const size = off ? 5 : 1000;
      const totalMols = off ? 20 : 21505;
      const total = Math.ceil(totalMols / size);
      return Array.from({ length: total }, (_, index) => {
        const start = index * size;
        const end = Math.min(totalMols, start + size);
        return slice(index, total, "r3-mols-" + start + "-" + end, "radius-3 molecules " + start + "–" + end, { start, end, size, radius: 3, tier: 2 });
      });
    }
    if (causeId === "clean-energy") {
      const size = off ? 4 : 2000;
      const totalMats = off ? 12 : 75993;
      const total = Math.ceil(totalMats / size);
      return Array.from({ length: total }, (_, index) => {
        const start = index * size;
        const end = Math.min(totalMats, start + size);
        return slice(index, total, "pv-" + start + "-" + end, "PV pass batch #" + (index + 1), { start, end, size, pass: "pv", tier: 2 });
      });
    }
    if (causeId === "neglected-diseases") {
      return vinaSlices(2, off);
    }
  }
  if (off) return offlineExpansion(causeId, n);
  return [];
}

function offlineExpansion(causeId, tier) {
  if (causeId === "lung-cancer" && tier === 3) {
    return [
      slice(0, 1, "1M17-ligands-0", "CHEMBL203 ligands 1–4", {
        ligandIndex: 0,
        ligandStart: 0,
        ligandCount: 4,
        pdbId: "1M17",
        ligandResidue: "AQ4",
        targetChemblId: "CHEMBL203",
        tier: 3,
        datasetId: "CHEMBL203",
        source: "ChEMBL CHEMBL203 · RCSB PDB 1M17",
        license: "CC BY-SA 3.0 / CC0",
      }),
    ];
  }
  if (causeId === "lung-cancer" && tier === 4) {
    return [
      slice(0, 1, "1M17-CHEMBL1824-0", "CHEMBL1824 ligands 1–4", {
        ligandIndex: 0,
        ligandStart: 0,
        ligandCount: 4,
        pdbId: "1M17",
        targetChemblId: "CHEMBL1824",
        tier: 4,
        datasetId: "CHEMBL1824",
        source: "ChEMBL CHEMBL1824 · RCSB PDB 1M17",
        license: "CC BY-SA 3.0 / CC0",
      }),
    ];
  }
  if (causeId === "lung-cancer" && tier === 5) {
    return [
      slice(0, 1, "3POZ-ligands-0", "PDB 3POZ ligands 1–4", {
        ligandIndex: 0,
        ligandStart: 0,
        ligandCount: 4,
        pdbId: "3POZ",
        ligandResidue: "03P",
        targetChemblId: "CHEMBL203",
        tier: 5,
        datasetId: "3POZ",
        source: "RCSB PDB 3POZ · ChEMBL CHEMBL203",
        license: "CC0 / CC BY-SA 3.0",
        url: "https://files.rcsb.org/download/3POZ.pdb",
      }),
    ];
  }
  if (causeId === "parkinsons" && tier === 3) {
    return [
      slice(0, 2, "gaitndd/park1.ts", "park1.ts", {
        file: "park1.ts",
        url: "https://physionet.org/files/gaitndd/1.0.0/park1.ts",
        datasetId: "gaitndd",
        source: "PhysioNet gaitndd",
        license: "ODC-BY 1.0",
        tier: 3,
      }),
      slice(1, 2, "gaitndd/control1.ts", "control1.ts", {
        file: "control1.ts",
        url: "https://physionet.org/files/gaitndd/1.0.0/control1.ts",
        datasetId: "gaitndd",
        source: "PhysioNet gaitndd",
        license: "ODC-BY 1.0",
        tier: 3,
      }),
    ];
  }
  if (causeId === "parkinsons" && tier === 4) {
    return [
      slice(0, 1, "umwdb/si01.norm", "si01.norm", {
        file: "si01.norm",
        url: "https://physionet.org/files/umwdb/1.0.0/si01.norm",
        datasetId: "umwdb",
        source: "PhysioNet umwdb",
        license: "ODC-BY 1.0",
        tier: 4,
      }),
    ];
  }
  if (causeId === "parkinsons" && tier === 5) {
    return [
      slice(0, 1, "gaitdb/pd1-si.txt", "pd1-si.txt", {
        file: "pd1-si.txt",
        url: "https://physionet.org/files/gaitdb/1.0.0/pd1-si.txt",
        datasetId: "gaitdb",
        source: "PhysioNet gaitdb",
        license: "ODC-BY 1.0",
        tier: 5,
      }),
    ];
  }
  if (causeId === "alzheimers" && (tier === 3 || tier === 4)) {
    const raw = tier === 4;
    return [
      slice(0, 1, (raw ? "raw/" : "derivatives/") + "sub-001:w0", "sub-001 · 0s", {
        subject: "sub-001",
        subset: raw ? "raw" : "derivatives",
        windowStart: 0,
        windowSec: 60,
        file: "sub-001_task-eyesclosed_eeg.set",
        datasetId: "ds004504",
        source: raw ? "OpenNeuro ds004504 raw" : "OpenNeuro ds004504",
        license: "CC0",
        tier,
      }),
    ];
  }
  if (causeId === "climate-oceans" && tier === 3) {
    return [
      slice(0, 2, "46042", "NOAA buoy 46042", { station: "46042", year: 2023, tier: 3, source: "NOAA NDBC", license: "US Government work, public domain" }),
      slice(1, 2, "46026", "NOAA buoy 46026", { station: "46026", year: 2023, tier: 3, source: "NOAA NDBC", license: "US Government work, public domain" }),
    ];
  }
  if (causeId === "antimicrobial-resistance" && tier >= 3) {
    const assay = tier === 3 ? "CHEMBL4296187" : tier === 4 ? "CHEMBL4296802" : "CHEMBL4296186";
    return [
      slice(0, 1, assay + "-mols-0-5", assay + " molecules 0–5", {
        start: 0,
        end: 5,
        size: 5,
        assayChemblId: assay,
        radius: 2,
        tier,
        datasetId: assay,
        source: "ChEMBL " + assay,
        license: "CC BY-SA 3.0",
      }),
    ];
  }
  if (causeId === "clean-energy" && (tier === 3 || tier === 4)) {
    return [
      slice(0, 1, "jarvis2025-0-4", (tier === 4 ? "PV pass " : "") + "JARVIS 2025 batch #1", {
        start: 0,
        end: 4,
        size: 4,
        pass: tier === 4 ? "pv" : "screen",
        snapshot: "jdft_3d-9-24-2025",
        url: "https://ndownloader.figshare.com/files/64391379",
        zipEntry: "jdft_3d-9-24-2025.json",
        tier,
        datasetId: "jarvis-2025",
        source: "NIST JARVIS-DFT jdft_3d-9-24-2025",
        license: "NIST / US Government work, public domain",
      }),
    ];
  }
  return [];
}

function maxTier(causeId) {
  if (causeId === "epilepsy") return 8;
  if (causeId === "lung-cancer" || causeId === "parkinsons" || causeId === "antimicrobial-resistance") return 5;
  if (causeId === "alzheimers" || causeId === "clean-energy") return 4;
  if (causeId === "climate-oceans") return 3;
  if (causeId === "neglected-diseases") return 2;
  return 2;
}

function causeRecords(causeId, tier) {
  const n = Number(tier) || 1;
  if (causeId === "lung-cancer" && n === 3) {
    return {
      kind: "chembl-ligand-batches",
      targetChemblId: "CHEMBL203",
      standardType: "IC50",
      batchSize: 32,
      pdbId: "1M17",
      ligandResidue: "AQ4",
      datasetId: "CHEMBL203",
      license: "CC BY-SA 3.0 / CC0",
      source: "ChEMBL CHEMBL203 · RCSB PDB 1M17",
      fixture: "lung-cancer/chembl-egfr-ic50.json",
    };
  }
  if (causeId === "lung-cancer" && n === 4) {
    return ["CHEMBL1824", "CHEMBL5145", "CHEMBL4247", "CHEMBL1862", "CHEMBL1075104"].map((targetChemblId) => ({
      kind: "chembl-ligand-batches",
      targetChemblId,
      standardType: "IC50",
      batchSize: 32,
      pdbId: "1M17",
      ligandResidue: "AQ4",
      datasetId: targetChemblId,
      license: "CC BY-SA 3.0 / CC0",
      source: "ChEMBL " + targetChemblId + " · RCSB PDB 1M17",
    }));
  }
  if (causeId === "lung-cancer" && n === 5) {
    return [
      ["3POZ", "03P"],
      ["4ZAU", "YY3"],
      ["5UG9", "8AM"],
      ["6OIM", "MOV"],
      ["2ITX", "ANP"],
    ].map(([pdbId, ligandResidue]) => ({
      kind: "chembl-ligand-batches",
      targetChemblId: "CHEMBL203",
      standardType: "IC50",
      batchSize: 32,
      pdbId,
      ligandResidue,
      pdbUrl: "https://files.rcsb.org/download/" + pdbId + ".pdb",
      datasetId: pdbId,
      license: "CC0 / CC BY-SA 3.0",
      source: "RCSB PDB " + pdbId + " · ChEMBL CHEMBL203",
    }));
  }
  if (causeId === "parkinsons" && n === 3) {
    return {
      kind: "physionet-records",
      datasetId: "gaitndd",
      url: "https://physionet.org/files/gaitndd/1.0.0/RECORDS",
      baseUrl: "https://physionet.org/files/gaitndd/1.0.0",
      recordSuffix: ".ts",
      filterSuffix: ".ts",
      license: "ODC-BY 1.0",
      source: "PhysioNet gaitndd",
      fixture: "parkinsons/gaitndd-RECORDS",
    };
  }
  if (causeId === "parkinsons" && n === 4) {
    const paces = ["fast", "norm", "slow", "metfst", "metnrm", "metslw"];
    return {
      kind: "static-slices",
      datasetId: "umwdb",
      license: "ODC-BY 1.0",
      source: "PhysioNet umwdb",
      slices: ["si01", "si02", "si03", "si04", "si05", "si06", "si07", "si08", "si09", "si10"].flatMap((id) =>
        paces.map((pace) => ({
          id: "umwdb/" + id + "." + pace,
          label: id + "." + pace,
          file: id + "." + pace,
          url: "https://physionet.org/files/umwdb/1.0.0/" + id + "." + pace,
        }))
      ),
    };
  }
  if (causeId === "parkinsons" && n === 5) {
    const files = [
      "o1-76-si.txt",
      "o2-74-si.txt",
      "o3-75-si.txt",
      "o4-77-si.txt",
      "o5-71-si.txt",
      "pd1-si.txt",
      "pd2-si.txt",
      "pd3-si.txt",
      "pd4-si.txt",
      "pd5-si.txt",
      "y1-23-si.txt",
      "y2-29-si.txt",
      "y3-23-si.txt",
      "y4-21-si.txt",
      "y5-26-si.txt",
    ];
    return {
      kind: "static-slices",
      datasetId: "gaitdb",
      license: "ODC-BY 1.0",
      source: "PhysioNet gaitdb",
      slices: files.map((file) => ({
        id: "gaitdb/" + file,
        label: file,
        file,
        url: "https://physionet.org/files/gaitdb/1.0.0/" + file,
      })),
    };
  }
  if (causeId === "alzheimers" && (n === 3 || n === 4)) {
    return {
      kind: "openneuro-s3",
      datasetId: "ds004504",
      prefix: "ds004504/",
      url: "https://s3.amazonaws.com/openneuro.org/?list-type=2&prefix=ds004504/",
      baseUrl: "https://s3.amazonaws.com/openneuro.org",
      filterRegex: "_eeg\\.set$",
      derivativesOnly: n === 3,
      windowStarts: [0, 60, 120, 180, 240],
      windowSec: 60,
      license: "CC0",
      source: n === 4 ? "OpenNeuro ds004504 raw" : "OpenNeuro ds004504",
      fixture: n === 4 ? "alzheimers/s3-ds004504-raw.xml" : "alzheimers/s3-ds004504-derivatives.xml",
    };
  }
  if (causeId === "climate-oceans" && n === 3) {
    return {
      kind: "ndbc-stdmet-index",
      datasetId: "ndbc",
      url: "https://www.ndbc.noaa.gov/data/historical/stdmet/",
      baseUrl: "https://www.ndbc.noaa.gov/data/historical/stdmet",
      year: 2023,
      license: "US Government work, public domain",
      source: "NOAA NDBC",
      fixture: "climate-oceans/stdmet-index.html",
    };
  }
  if (causeId === "antimicrobial-resistance" && n === 3) {
    return {
      kind: "chembl-assay-batches",
      assayChemblId: "CHEMBL4296187",
      batchSize: 1000,
      datasetId: "CHEMBL4296187",
      license: "CC BY-SA 3.0",
      source: "ChEMBL CHEMBL4296187",
    };
  }
  if (causeId === "antimicrobial-resistance" && n === 4) {
    return {
      kind: "chembl-assay-batches",
      assayChemblId: "CHEMBL4296802",
      batchSize: 1000,
      datasetId: "CHEMBL4296802",
      license: "CC BY-SA 3.0",
      source: "ChEMBL CHEMBL4296802",
    };
  }
  if (causeId === "antimicrobial-resistance" && n === 5) {
    return ["CHEMBL4296184", "CHEMBL4296185", "CHEMBL4296186", "CHEMBL4296189", "CHEMBL4296190", "CHEMBL4296192", "CHEMBL4296193", "CHEMBL4296783"].map(
      (assayChemblId) => ({
        kind: "chembl-assay-batches",
        assayChemblId,
        batchSize: 1000,
        datasetId: assayChemblId,
        license: "CC BY-SA 3.0",
        source: "ChEMBL " + assayChemblId,
      })
    );
  }
  if (causeId === "clean-energy" && (n === 3 || n === 4)) {
    return {
      kind: "json-array-batches",
      datasetId: "jarvis-2025",
      url: "https://ndownloader.figshare.com/files/64391379",
      zipEntry: "jdft_3d-9-24-2025.json",
      batchSize: 2000,
      idPrefix: n === 4 ? "pv2025" : "jarvis2025",
      labelPrefix: n === 4 ? "PV pass JARVIS 2025 batch" : "JARVIS 2025 batch",
      pass: n === 4 ? "pv" : "screen",
      snapshot: "jdft_3d-9-24-2025",
      expectedCount: 93902,
      license: "NIST / US Government work, public domain",
      source: "NIST JARVIS-DFT jdft_3d-9-24-2025",
      fixture: "clean-energy/jarvis-sample.json",
    };
  }
  return null;
}

function recordsSpec(causeId, tier) {
  if (causeId === "epilepsy") return epilepsyRecords(tier);
  return causeRecords(causeId, tier);
}

const EPILEPSY_TIER_MISSIONS = {
  1: {
    studyTitle: "CHB-MIT scalp EEG seizure detection",
    dataset: "PhysioNet CHB-MIT",
    license: "ODC-BY 1.0",
  },
  2: {
    studyTitle: "Full CHB-MIT scalp EEG seizure detection",
    dataset: "PhysioNet CHB-MIT",
    license: "ODC-BY 1.0",
  },
  3: {
    studyTitle: "SeizeIT2 wearable behind-the-ear EEG seizure detection",
    dataset: "OpenNeuro ds005873",
    license: "CC0",
  },
  4: {
    studyTitle: "RNS System implantable iEEG seizure recordings",
    dataset: "OpenNeuro ds007095",
    license: "CC0",
  },
  5: {
    studyTitle: "Penn 3T-7T epilepsy iEEG recordings",
    dataset: "NEMAR nm000454",
    license: "CC BY 4.0",
  },
  6: {
    studyTitle: "Helsinki neonatal seizures and Siena scalp EEG",
    dataset: "NEMAR nm001121 · PhysioNet Siena Scalp EEG",
    license: "CC BY 4.0",
  },
  7: {
    studyTitle: "Additional CC0/CC-BY OpenNeuro and NEMAR epilepsy corpora",
    dataset: "OpenNeuro and NEMAR epilepsy EEG/iEEG",
    license: "CC0 / CC BY 4.0",
  },
  8: {
    studyTitle: "32-configuration line-length parameter sweep",
    dataset: "CHB-MIT + SeizeIT2 + RNS + Penn + Helsinki + Siena",
    license: "mixed",
  },
};

function firstRecord(records) {
  if (!records) return null;
  return Array.isArray(records) ? records[0] || null : records;
}

function datasetIdLabel(datasetId) {
  const id = String(datasetId || "");
  if (!id) return "";
  if (id === "chbmit") return "PhysioNet CHB-MIT";
  if (id === "siena") return "PhysioNet Siena Scalp EEG";
  if (id.indexOf("ds") === 0) return "OpenNeuro " + id;
  if (id.indexOf("nm") === 0) return "NEMAR " + id;
  return "";
}

function recordTier(unit) {
  const slice = (unit && unit.slice) || unit || {};
  if (slice.tier != null && slice.tier !== "") return Number(slice.tier) || 1;
  if (unit && unit.tier != null && unit.tier !== "") return Number(unit.tier) || 1;
  const unitId = String((unit && (unit.unitId || unit.work_unit_id)) || "");
  const match = unitId.match(/-t(\d+)-/);
  return match ? Number(match[1]) || 1 : 1;
}

function unitMission(causeId, unit, cause) {
  const slice = (unit && unit.slice) || {};
  const tier = recordTier(unit);
  const mission = tierMission(causeId, tier, cause);
  const dataset =
    slice.source ||
    (mission && mission.dataset) ||
    datasetIdLabel(slice.datasetId) ||
    (unit && unit.dataset) ||
    (cause && cause.dataset) ||
    "";
  const license =
    slice.license ||
    (mission && mission.license) ||
    (unit && unit.license) ||
    (cause && cause.license) ||
    "";
  const studyTitle =
    (mission && mission.studyTitle) ||
    (unit && unit.studyTitle) ||
    (cause && cause.studyTitle) ||
    "";
  return { dataset, license, studyTitle, tier };
}

function tierMission(causeId, tier, cause) {
  const n = Number(tier) || 1;
  if (causeId === "epilepsy") {
    return EPILEPSY_TIER_MISSIONS[n] || EPILEPSY_TIER_MISSIONS[1];
  }
  if (causeId === "alzheimers" && n === 2) {
    return {
      studyTitle: "Raw OpenNeuro ds004504 resting EEG",
      dataset: "OpenNeuro ds004504 raw",
      license: "CC0",
    };
  }
  if (causeId === "alzheimers" && n === 3) {
    return {
      studyTitle: "Windowed OpenNeuro ds004504 derivative EEG",
      dataset: "OpenNeuro ds004504",
      license: "CC0",
    };
  }
  if (causeId === "alzheimers" && n === 4) {
    return {
      studyTitle: "Windowed raw OpenNeuro ds004504 resting EEG",
      dataset: "OpenNeuro ds004504 raw",
      license: "CC0",
    };
  }
  const rec = firstRecord(recordsSpec(causeId, n));
  return {
    studyTitle: (cause && cause.studyTitle) || tierLabel(causeId, n),
    dataset: (rec && rec.source) || (cause && cause.dataset) || "",
    license: (rec && rec.license) || (cause && cause.license) || "",
  };
}

module.exports = {
  slicesFor,
  catalogSize,
  sliceAt,
  expansionSlices,
  tierLabel,
  tierMission,
  unitMission,
  recordTier,
  maxTier,
  recordsSpec,
  EPILEPSY_FILES,
};
