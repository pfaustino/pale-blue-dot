export type View = 'landing' | 'cruncher' | 'researcher'

export type Role = 'cruncher' | 'researcher'

export type DeviceOs = 'windows' | 'macos' | 'linux'

export type CauseId =
  | 'lung-cancer'
  | 'parkinsons'
  | 'alzheimers'
  | 'epilepsy'
  | 'climate-oceans'
  | 'antimicrobial-resistance'
  | 'clean-energy'
  | 'neglected-diseases'

export type Cause =
  | 'Lung Cancer'
  | "Parkinson's"
  | "Alzheimer's"
  | 'Epilepsy'
  | 'Climate & Oceans'
  | 'Antimicrobial Resistance'
  | 'Clean Energy Materials'
  | 'Neglected Tropical Diseases'

export type ExperimentStatus = 'active' | 'pending-review'

export type UnitStatus =
  | 'queued'
  | 'running'
  | 'returned'
  | 'verified'
  | 'quarantined'
  | 'rerun'

export type LedgerEvent =
  | 'unit_assigned'
  | 'unit_returned'
  | 'unit_verified'
  | 'credit_granted'
  | 'donation_recorded'
  | 'payout_made'
  | 'escrow_funded'
  | 'dispute_opened'

export interface Experiment {
  id: string
  title: string
  cause: Cause
  causeId: CauseId
  field: string
  pitch: string
  winLooksLike: string
  postedRateUsd: number
  verificationLabel: string
  image: string
  digest: string
  targetMinutesMin: number
  targetMinutesMax: number
  deterministic: boolean
  tolerance: number | null
  maxMemoryMb: number
  maxWallClockMin: number
  unitsTotal: number
  unitsQueued: number
  unitsRunning: number
  unitsVerified: number
  unitsQuarantined: number
  escrowUsd: number
  platformCut: number
  postedByYou: boolean
  status: ExperimentStatus
}

export interface WorkUnit {
  id: string
  experimentId: string
  status: UnitStatus
  durationHours: number
  computeMachine: string | null
  verifyMachine: string | null
  thirdMachine: string | null
  resultHash: string | null
  verifyHash: string | null
  quorum: string | null
  assignedAt: string | null
  verifiedAt: string | null
}

export interface LedgerEntry {
  id: string
  event: LedgerEvent
  unitId: string | null
  experimentId: string | null
  experimentTitle: string | null
  quorum: string | null
  amountUsd: number
  credits: number
  timestamp: string
  note: string
  audience: 'cruncher' | 'researcher' | 'both'
}

export interface RunnerSettings {
  cpuCeiling: number
  gpuCeiling: number
  memoryCeilingMb: number
  pauseOnBattery: boolean
  pauseOnActivity: boolean
}

export interface RunnerRuntime {
  paused: boolean
  experimentId: string | null
  unitId: string | null
  progress: number
  elapsedSec: number
  cpuPct: number
  gpuPct: number
  ramMb: number
  onBattery: boolean
  userActive: boolean
}

export interface DeviceState {
  connected: boolean
  os: DeviceOs | null
  downloaded: boolean
  pairingCode: string | null
}

export interface PortalState {
  view: View
  role: Role
  selectedExperimentIds: string[]
  experiments: Experiment[]
  units: WorkUnit[]
  cruncherLedger: LedgerEntry[]
  researcherLedger: LedgerEntry[]
  donateEarnings: boolean
  donatedUsd: number
  paidOutUsd: number
  settings: RunnerSettings
  runner: RunnerRuntime
  device: DeviceState
  nextSeq: number
}

export interface EscrowBreakdown {
  verifiedHours: number
  postedRateUsd: number
  platformCut: number
  computeUsd: number
  verificationUsd: number
  grossUsd: number
  platformUsd: number
  cruncherPoolUsd: number
  computeMachineUsd: number
  verifyMachineUsd: number
  escrowUsd: number
  cruncherHourUsd: number
  belowMidrangeFloor: boolean
  belowGamingFloor: boolean
}

export interface NewExperimentInput {
  title: string
  cause: Cause
  field: string
  pitch: string
  winLooksLike: string
  postedRateUsd: number
  image: string
  digest: string
  targetMinutesMin: number
  targetMinutesMax: number
  deterministic: boolean
  tolerance: number | null
  maxMemoryMb: number
  maxWallClockMin: number
  verifiedHours: number
  platformCut: number
}
