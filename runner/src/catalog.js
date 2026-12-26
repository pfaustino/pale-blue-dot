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
    return files.map((file, index) => slice(index, files.length, file, file.split("/").pop(), { file, caseId: file.split("/")[0] }));
  }
  if (causeId === "parkinsons") {
    const files = off ? ["GaCo01_01.txt", "GaPt03_01.txt", "GaCo02_01.txt", "GaPt04_01.txt"] : GAIT_FILES.filter((file) => /_01\.txt$/.test(file));
    return files.map((file, index) => slice(index, files.length, file, file, { file }));
  }
  if (causeId === "alzheimers") {
    const subjects = off ? ["sub-001", "sub-002", "sub-003", "sub-004"] : AD_SUBJECTS;
    return subjects.map((id, index) => slice(index, subjects.length, id, id, { subject: id }));
  }
  if (causeId === "climate-oceans") {
    const stations = off ? ["46042", "46025", "44025", "41010"] : BUOYS;
    return stations.map((station, index) => slice(index, stations.length, station, "NOAA buoy " + station, { station }));
  }
  if (causeId === "lung-cancer") {
    const total = off ? 8 : 100;
    return Array.from({ length: total }, (_, index) =>
      slice(index, total, "ligand-" + index, "EGFR ligand slice " + (index + 1), { ligandIndex: index })
    );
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
  return [];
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

function tierLabel(causeId, tier) {
  const n = Number(tier) || 1;
  if (causeId === "epilepsy") {
    return n >= 2 ? "Tier 2 · Full CHB-MIT (686 recordings)" : "Tier 1 · Seizure-annotated CHB-MIT (141 recordings)";
  }
  if (causeId === "lung-cancer") return n >= 2 ? "Tier 2 · Deeper ChEMBL_37 EGFR compounds" : "Tier 1 · First ChEMBL EGFR ligands";
  if (causeId === "parkinsons") return n >= 2 ? "Tier 2 · Remaining gaitpdb recordings" : "Tier 1 · Primary gait recordings";
  if (causeId === "alzheimers") return n >= 2 ? "Tier 2 · Raw OpenNeuro ds004504 EEG" : "Tier 1 · Preprocessed ds004504 derivatives";
  if (causeId === "climate-oceans") return n >= 2 ? "Tier 2 · Additional NOAA NDBC buoys" : "Tier 1 · Long-running NOAA buoys";
  if (causeId === "antimicrobial-resistance") return n >= 2 ? "Tier 2 · Radius-3 CO-ADD similarity screen" : "Tier 1 · CO-ADD similarity screen";
  if (causeId === "clean-energy") return n >= 2 ? "Tier 2 · JARVIS photovoltaic ranking pass" : "Tier 1 · JARVIS-DFT materials screen";
  return "Tier " + n;
}

function expansionSlices(causeId, tier, recordsText) {
  const off = offline();
  const n = Number(tier) || 1;
  if (n <= 1) return slicesFor(causeId);
  if (causeId === "epilepsy") {
    const text = recordsText || "";
    const files = text.split(/\r?\n/).map((line) => line.trim()).filter((line) => line.endsWith(".edf"));
    const list = files.length ? files : off ? ["chb01/chb01_03.edf", "chb01/chb01_04.edf", "chb01/chb01_01.edf", "chb01/chb01_02.edf"] : [];
    return list.map((file, index) => slice(index, list.length, file, file.split("/").pop(), { file, caseId: file.split("/")[0], tier: 2 }));
  }
  if (causeId === "parkinsons") {
    const files = off ? ["GaCo01_01.txt", "GaPt03_01.txt", "GaCo02_01.txt", "GaPt04_01.txt", "GaCo02_02.txt", "GaCo03_02.txt"] : GAIT_FILES;
    return files.map((file, index) => slice(index, files.length, file, file, { file, tier: 2 }));
  }
  if (causeId === "alzheimers") {
    const subjects = off ? ["sub-001", "sub-002", "sub-003", "sub-004"] : AD_SUBJECTS;
    return subjects.map((id, index) => slice(index, subjects.length, "raw/" + id, id + " raw", { subject: id, subset: "raw", tier: 2 }));
  }
  if (causeId === "climate-oceans") {
    const stations = off
      ? ["46042", "46025", "44025", "41010", "46026", "46011"]
      : BUOYS.concat(["46012", "46013", "46014", "46015", "46022", "46023", "46027", "46028", "46029", "46047", "46050", "46053", "46054", "46059", "46069", "46086"]);
    return stations.map((station, index) => slice(index, stations.length, station, "NOAA buoy " + station, { station, tier: 2 }));
  }
  if (causeId === "lung-cancer") {
    const total = off ? 10 : 500;
    return Array.from({ length: total }, (_, index) =>
      slice(index, total, "ligand-" + index, "EGFR ligand slice " + (index + 1), { ligandIndex: index, tier: 2 })
    );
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
  return slicesFor(causeId);
}

function maxTier(causeId) {
  return 2;
}

module.exports = { slicesFor, catalogSize, sliceAt, expansionSlices, tierLabel, maxTier, EPILEPSY_FILES };
