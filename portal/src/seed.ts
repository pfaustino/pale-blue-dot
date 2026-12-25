import { DEFAULT_PLATFORM_CUT, PAYOUT_THRESHOLD_USD, creditsFromUsd, unitCreditUsd } from './economics'
import { demoDigest, demoResultHash } from './hash'
import { CAUSES } from './causes'
import type { Experiment, LedgerEntry, PortalState, WorkUnit } from './types'

export const STORAGE_KEY = 'pbd-portal-phase1-v3'

export const THIS_MACHINE = 'pbd-m-you-7c21'
export const DEMO_MACHINES = [
  THIS_MACHINE,
  'pbd-m-a91e',
  'pbd-m-c04b',
  'pbd-m-18d2',
  'pbd-m-77af',
  'pbd-m-e3c0',
  'pbd-m-5b19',
] as const

export { CAUSES }

function hoursAgo(hours: number): string {
  return new Date(Date.now() - hours * 3600_000).toISOString()
}

export const SEED_EXPERIMENTS: Experiment[] = [
  {
    id: 'exp-lung-egfr',
    title: 'EGFR Lung Cancer Docking Sweep',
    cause: 'Lung Cancer',
    causeId: 'lung-cancer',
    field: 'Computational oncology',
    pitch:
      'Screen a library of small molecules against EGFR, a protein implicated in non-small-cell lung cancer. Each work unit docks one batch of candidates and scores how tightly they bind.',
    winLooksLike:
      'A shortlist of candidate molecules whose binding scores beat the current reference compound.',
    postedRateUsd: 0.22,
    verificationLabel: '2/2 duplicate · deterministic',
    image: 'ghcr.io/palebluedot/egfr-dock:1.4.2',
    digest: demoDigest('egfr-dock-1.4.2'),
    targetMinutesMin: 20,
    targetMinutesMax: 40,
    deterministic: true,
    tolerance: null,
    maxMemoryMb: 4096,
    maxWallClockMin: 60,
    unitsTotal: 480,
    unitsQueued: 187,
    unitsRunning: 13,
    unitsVerified: 274,
    unitsQuarantined: 6,
    escrowUsd: 211.2,
    platformCut: DEFAULT_PLATFORM_CUT,
    postedByYou: true,
    status: 'active',
  },
  {
    id: 'exp-alz-amyloid',
    title: 'Amyloid-β Aggregation Paths',
    cause: "Alzheimer's",
    causeId: 'alzheimers',
    field: 'Molecular neuroscience',
    pitch:
      'Simulate how amyloid-beta fragments fold and clump — the plaques associated with Alzheimer’s — across a grid of temperature and concentration settings.',
    winLooksLike: 'A map of conditions where aggregation slows or fails to start.',
    postedRateUsd: 0.24,
    verificationLabel: '2/2 duplicate · tolerance 0.02',
    image: 'ghcr.io/palebluedot/amyloid-paths:0.9.1',
    digest: demoDigest('amyloid-paths-0.9.1'),
    targetMinutesMin: 25,
    targetMinutesMax: 50,
    deterministic: false,
    tolerance: 0.02,
    maxMemoryMb: 6144,
    maxWallClockMin: 60,
    unitsTotal: 360,
    unitsQueued: 142,
    unitsRunning: 11,
    unitsVerified: 201,
    unitsQuarantined: 6,
    escrowUsd: 172.8,
    platformCut: DEFAULT_PLATFORM_CUT,
    postedByYou: true,
    status: 'active',
  },
  {
    id: 'exp-ocean-mixed',
    title: 'North Atlantic Mixed-Layer Ensemble',
    cause: 'Climate & Oceans',
    causeId: 'climate-oceans',
    field: 'Physical oceanography',
    pitch:
      'Run one member of an ocean mixed-layer ensemble so researchers can see how heat and carbon move between the surface and the deep Atlantic.',
    winLooksLike: 'Ensemble members that match observed buoy temperatures within the stated tolerance.',
    postedRateUsd: 0.18,
    verificationLabel: '2/2 duplicate · tolerance 0.01',
    image: 'ghcr.io/palebluedot/atlantic-mixed:2.1.0',
    digest: demoDigest('atlantic-mixed-2.1.0'),
    targetMinutesMin: 30,
    targetMinutesMax: 60,
    deterministic: false,
    tolerance: 0.01,
    maxMemoryMb: 8192,
    maxWallClockMin: 75,
    unitsTotal: 240,
    unitsQueued: 97,
    unitsRunning: 8,
    unitsVerified: 132,
    unitsQuarantined: 3,
    escrowUsd: 86.4,
    platformCut: DEFAULT_PLATFORM_CUT,
    postedByYou: false,
    status: 'active',
  },
  {
    id: 'exp-epilepsy-thermal',
    title: 'Cortical Thermal Modulation & Seizure Threshold Sweep',
    cause: 'Epilepsy',
    causeId: 'epilepsy',
    field: 'Clinical neurophysiology',
    pitch:
      'Sweep cortical thermal settings in a seizure-threshold model so researchers can see which conditions raise or lower the point where a modeled seizure starts.',
    winLooksLike: 'A map of thermal settings that raise the modeled seizure threshold without unsafe heating.',
    postedRateUsd: 0.26,
    verificationLabel: '2/2 duplicate · deterministic',
    image: 'ghcr.io/palebluedot/mini-fold:3.0.4',
    digest: demoDigest('mini-fold-3.0.4'),
    targetMinutesMin: 15,
    targetMinutesMax: 35,
    deterministic: true,
    tolerance: null,
    maxMemoryMb: 4096,
    maxWallClockMin: 45,
    unitsTotal: 520,
    unitsQueued: 248,
    unitsRunning: 16,
    unitsVerified: 249,
    unitsQuarantined: 7,
    escrowUsd: 270.4,
    platformCut: DEFAULT_PLATFORM_CUT,
    postedByYou: false,
    status: 'active',
  },
  {
    id: 'exp-park-synuclein',
    title: 'Alpha-Synuclein Fibril Screen',
    cause: "Parkinson's",
    causeId: 'parkinsons',
    field: 'Neurodegeneration',
    pitch:
      'Score how small changes in alpha-synuclein sequence affect fibril growth, the protein clumps studied in Parkinson’s research.',
    winLooksLike: 'A ranked list of sequence variants that slow fibril growth in the model.',
    postedRateUsd: 0.2,
    verificationLabel: '2/2 duplicate · deterministic',
    image: 'ghcr.io/palebluedot/synuclein-fibril:1.1.0',
    digest: demoDigest('synuclein-fibril-1.1.0'),
    targetMinutesMin: 10,
    targetMinutesMax: 30,
    deterministic: true,
    tolerance: null,
    maxMemoryMb: 3072,
    maxWallClockMin: 40,
    unitsTotal: 300,
    unitsQueued: 171,
    unitsRunning: 9,
    unitsVerified: 116,
    unitsQuarantined: 4,
    escrowUsd: 120.0,
    platformCut: DEFAULT_PLATFORM_CUT,
    postedByYou: false,
    status: 'active',
  },
  {
    id: 'exp-amr-biofilm',
    title: 'Biofilm Diffusion Barrier Sweep',
    cause: 'Antimicrobial Resistance',
    causeId: 'antimicrobial-resistance',
    field: 'Infectious disease',
    pitch:
      'Model how drug molecules move through a bacterial biofilm so researchers can see which barrier conditions keep treatment from reaching the cells underneath.',
    winLooksLike: 'Barrier settings where a modeled antibiotic still reaches the inner biofilm layer.',
    postedRateUsd: 0.21,
    verificationLabel: '2/2 duplicate · deterministic',
    image: 'ghcr.io/palebluedot/amr-biofilm:1.0.0',
    digest: demoDigest('amr-biofilm-1.0.0'),
    targetMinutesMin: 15,
    targetMinutesMax: 40,
    deterministic: true,
    tolerance: null,
    maxMemoryMb: 4096,
    maxWallClockMin: 50,
    unitsTotal: 280,
    unitsQueued: 154,
    unitsRunning: 7,
    unitsVerified: 114,
    unitsQuarantined: 5,
    escrowUsd: 117.6,
    platformCut: DEFAULT_PLATFORM_CUT,
    postedByYou: false,
    status: 'active',
  },
  {
    id: 'exp-clean-battery',
    title: 'Solid-State Battery Thermal Sweep',
    cause: 'Clean Energy Materials',
    causeId: 'clean-energy',
    field: 'Materials science',
    pitch:
      'Sweep heat flow through candidate solid-state battery materials so researchers can see which stacks stay stable under load.',
    winLooksLike: 'Material stacks whose modeled temperature stays inside the safe operating band.',
    postedRateUsd: 0.19,
    verificationLabel: '2/2 duplicate · tolerance 0.01',
    image: 'ghcr.io/palebluedot/clean-battery:0.8.2',
    digest: demoDigest('clean-battery-0.8.2'),
    targetMinutesMin: 20,
    targetMinutesMax: 45,
    deterministic: false,
    tolerance: 0.01,
    maxMemoryMb: 6144,
    maxWallClockMin: 55,
    unitsTotal: 260,
    unitsQueued: 139,
    unitsRunning: 8,
    unitsVerified: 109,
    unitsQuarantined: 4,
    escrowUsd: 98.8,
    platformCut: DEFAULT_PLATFORM_CUT,
    postedByYou: false,
    status: 'active',
  },
]

function verifiedUnit(
  id: string,
  experimentId: string,
  durationHours: number,
  computeMachine: string,
  verifyMachine: string,
  hoursBack: number,
): WorkUnit {
  const hash = demoResultHash(`${id}-result`)
  return {
    id,
    experimentId,
    status: 'verified',
    durationHours,
    computeMachine,
    verifyMachine,
    thirdMachine: null,
    resultHash: hash,
    verifyHash: hash,
    quorum: '2/2 match',
    assignedAt: hoursAgo(hoursBack + 0.6),
    verifiedAt: hoursAgo(hoursBack),
  }
}

export const SEED_UNITS: WorkUnit[] = [
  verifiedUnit('WU-LC-00418', 'exp-lung-egfr', 0.5, THIS_MACHINE, 'pbd-m-a91e', 30),
  verifiedUnit('WU-LC-00419', 'exp-lung-egfr', 0.45, 'pbd-m-c04b', THIS_MACHINE, 26),
  verifiedUnit('WU-AZ-00211', 'exp-alz-amyloid', 0.6, THIS_MACHINE, 'pbd-m-18d2', 22),
  verifiedUnit('WU-EP-00302', 'exp-epilepsy-thermal', 0.4, 'pbd-m-77af', THIS_MACHINE, 18),
  verifiedUnit('WU-LC-00420', 'exp-lung-egfr', 0.5, THIS_MACHINE, 'pbd-m-e3c0', 12),
  verifiedUnit('WU-OC-00107', 'exp-ocean-mixed', 0.7, 'pbd-m-5b19', 'pbd-m-a91e', 10),
  verifiedUnit('WU-PK-00088', 'exp-park-synuclein', 0.35, 'pbd-m-c04b', 'pbd-m-18d2', 8),
  {
    id: 'WU-AZ-00218',
    experimentId: 'exp-alz-amyloid',
    status: 'quarantined',
    durationHours: 0.55,
    computeMachine: 'pbd-m-77af',
    verifyMachine: 'pbd-m-e3c0',
    thirdMachine: 'pbd-m-5b19',
    resultHash: demoResultHash('WU-AZ-00218-a'),
    verifyHash: demoResultHash('WU-AZ-00218-b'),
    quorum: 'mismatch · quarantined',
    assignedAt: hoursAgo(6.2),
    verifiedAt: null,
  },
  {
    id: 'WU-LC-00421',
    experimentId: 'exp-lung-egfr',
    status: 'queued',
    durationHours: 0.5,
    computeMachine: null,
    verifyMachine: null,
    thirdMachine: null,
    resultHash: null,
    verifyHash: null,
    quorum: null,
    assignedAt: null,
    verifiedAt: null,
  },
  verifiedUnit('WU-EP-00340', 'exp-epilepsy-thermal', 0.42, 'pbd-m-a91e', 'pbd-m-c04b', 4),
  verifiedUnit('WU-OC-00119', 'exp-ocean-mixed', 0.65, 'pbd-m-18d2', 'pbd-m-77af', 3),
  {
    id: 'WU-LC-00422',
    experimentId: 'exp-lung-egfr',
    status: 'queued',
    durationHours: 0.5,
    computeMachine: null,
    verifyMachine: null,
    thirdMachine: null,
    resultHash: null,
    verifyHash: null,
    quorum: null,
    assignedAt: null,
    verifiedAt: null,
  },
]

function creditEntry(
  seq: number,
  unit: WorkUnit,
  experiment: Experiment,
  role: 'compute' | 'verify',
): LedgerEntry {
  const amount = unitCreditUsd(unit.durationHours, experiment.postedRateUsd, experiment.platformCut)
  return {
    id: `L-C-${String(seq).padStart(4, '0')}`,
    event: 'credit_granted',
    unitId: unit.id,
    experimentId: experiment.id,
    experimentTitle: experiment.title,
    quorum: unit.quorum,
    amountUsd: amount,
    credits: creditsFromUsd(amount),
    timestamp: unit.verifiedAt ?? hoursAgo(1),
    note:
      role === 'compute'
        ? 'Verified compute share. Simulated Phase 1 credit with a dollar figure attached.'
        : 'Verified recompute share. Simulated Phase 1 credit with a dollar figure attached.',
    audience: 'cruncher',
  }
}

function experimentById(id: string): Experiment {
  const found = SEED_EXPERIMENTS.find((item) => item.id === id)
  if (!found) throw new Error(`Missing seed experiment ${id}`)
  return found
}

const CRUNCHER_UNITS: Array<{ unit: WorkUnit; role: 'compute' | 'verify' }> = [
  { unit: SEED_UNITS[0], role: 'compute' },
  { unit: SEED_UNITS[1], role: 'verify' },
  { unit: SEED_UNITS[2], role: 'compute' },
  { unit: SEED_UNITS[3], role: 'verify' },
  { unit: SEED_UNITS[4], role: 'compute' },
]

export function createSeedState(): PortalState {
  const cruncherLedger: LedgerEntry[] = CRUNCHER_UNITS.map((item, index) =>
    creditEntry(index + 1, item.unit, experimentById(item.unit.experimentId), item.role),
  )

  const researcherLedger: LedgerEntry[] = [
    {
      id: 'L-R-0001',
      event: 'escrow_funded',
      unitId: null,
      experimentId: 'exp-lung-egfr',
      experimentTitle: 'EGFR Lung Cancer Docking Sweep',
      quorum: null,
      amountUsd: 211.2,
      credits: creditsFromUsd(211.2),
      timestamp: hoursAgo(72),
      note: 'Simulated escrow funded before posting. No funds, no job posting.',
      audience: 'researcher',
    },
    {
      id: 'L-R-0002',
      event: 'escrow_funded',
      unitId: null,
      experimentId: 'exp-alz-amyloid',
      experimentTitle: 'Amyloid-β Aggregation Paths',
      quorum: null,
      amountUsd: 172.8,
      credits: creditsFromUsd(172.8),
      timestamp: hoursAgo(60),
      note: 'Simulated escrow funded before posting. No funds, no job posting.',
      audience: 'researcher',
    },
    {
      id: 'L-R-0003',
      event: 'unit_verified',
      unitId: 'WU-LC-00418',
      experimentId: 'exp-lung-egfr',
      experimentTitle: 'EGFR Lung Cancer Docking Sweep',
      quorum: '2/2 match',
      amountUsd: 0.22,
      credits: creditsFromUsd(0.22),
      timestamp: hoursAgo(30),
      note: 'Independent recompute matched. Both machines credited from escrow.',
      audience: 'researcher',
    },
    {
      id: 'L-R-0004',
      event: 'unit_verified',
      unitId: 'WU-AZ-00211',
      experimentId: 'exp-alz-amyloid',
      experimentTitle: 'Amyloid-β Aggregation Paths',
      quorum: '2/2 match',
      amountUsd: 0.288,
      credits: creditsFromUsd(0.288),
      timestamp: hoursAgo(22),
      note: 'Results agreed within the declared tolerance.',
      audience: 'researcher',
    },
    {
      id: 'L-R-0005',
      event: 'dispute_opened',
      unitId: 'WU-AZ-00218',
      experimentId: 'exp-alz-amyloid',
      experimentTitle: 'Amyloid-β Aggregation Paths',
      quorum: 'mismatch · quarantined',
      amountUsd: 0,
      credits: 0,
      timestamp: hoursAgo(6),
      note: 'Duplicate results disagreed. Unit quarantined and queued for re-run. No credit granted.',
      audience: 'researcher',
    },
  ]

  return {
    view: 'landing',
    role: 'cruncher',
    selectedExperimentIds: [],
    experiments: SEED_EXPERIMENTS,
    units: SEED_UNITS,
    cruncherLedger,
    researcherLedger,
    donateEarnings: false,
    donatedUsd: 0,
    paidOutUsd: 0,
    settings: {
      cpuCeiling: 70,
      gpuCeiling: 80,
      memoryCeilingMb: 4096,
      pauseOnBattery: true,
      pauseOnActivity: true,
    },
    runner: {
      paused: false,
      experimentId: null,
      unitId: null,
      progress: 0,
      elapsedSec: 0,
      cpuPct: 4,
      gpuPct: 0,
      ramMb: 420,
      onBattery: false,
      userActive: false,
    },
    device: {
      connected: false,
      os: null,
      downloaded: false,
      pairingCode: null,
    },
    nextSeq: 500,
  }
}

export function availableBalanceUsd(state: PortalState): number {
  const earned = state.cruncherLedger
    .filter((entry) => entry.event === 'credit_granted')
    .reduce((sum, entry) => sum + entry.amountUsd, 0)
  return Math.max(0, earned - state.donatedUsd - state.paidOutUsd)
}

export { PAYOUT_THRESHOLD_USD }
