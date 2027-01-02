import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react'
import {
  PAYOUT_THRESHOLD_USD,
  creditsFromUsd,
  escrowBreakdown,
  unitCreditUsd,
} from './economics'
import { causeIdFor } from './causes'
import { readLandingParams } from './share'
import { demoDigest, demoResultHash } from './hash'
import {
  DEMO_MACHINES,
  STORAGE_KEY,
  THIS_MACHINE,
  availableBalanceUsd,
  createSeedState,
} from './seed'
import type {
  Experiment,
  LedgerEntry,
  NewExperimentInput,
  PortalState,
  Role,
  RunnerSettings,
  View,
  WorkUnit,
  DeviceOs,
} from './types'
import { PortalContext, type PortalContextValue } from './usePortal'

const DEMO_UNIT_SECONDS = 48

function applyLandingParams(state: PortalState): PortalState {
  if (typeof window === 'undefined') return state
  const landing = readLandingParams()
  if (landing.viewResearcher) {
    return { ...state, view: 'researcher', role: 'researcher' }
  }
  if (landing.refShare || landing.causeId) {
    return { ...state, view: 'landing' }
  }
  return state
}

function loadState(): PortalState {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return applyLandingParams(createSeedState())
    const parsed = JSON.parse(raw) as PortalState
    if (!parsed.experiments || !parsed.runner) return applyLandingParams(createSeedState())
    if (!parsed.device) {
      return applyLandingParams({
        ...parsed,
        device: { connected: false, os: null, downloaded: false, pairingCode: null },
        runner: {
          ...parsed.runner,
          experimentId: null,
          unitId: null,
          progress: 0,
          elapsedSec: 0,
        },
      })
    }
    return applyLandingParams(parsed)
  } catch {
    return applyLandingParams(createSeedState())
  }
}

function persist(state: PortalState): void {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(state))
}

function nextId(state: PortalState, prefix: string): { id: string; nextSeq: number } {
  const nextSeq = state.nextSeq + 1
  return { id: `${prefix}-${String(nextSeq).padStart(5, '0')}`, nextSeq }
}

function pickMachine(exclude: string[], seq: number): string {
  const pool = DEMO_MACHINES.filter((id) => !exclude.includes(id))
  return pool[seq % pool.length] ?? DEMO_MACHINES[1]
}

function causePrefix(cause: Experiment['cause']): string {
  switch (cause) {
    case 'Lung Cancer':
      return 'LC'
    case "Alzheimer's":
      return 'AZ'
    case "Parkinson's":
      return 'PK'
    case 'Epilepsy':
      return 'EP'
    case 'Climate & Oceans':
      return 'OC'
    case 'Antimicrobial Resistance':
      return 'AM'
    case 'Clean Energy Materials':
      return 'CE'
    case 'Neglected Tropical Diseases':
      return 'NT'
  }
}

function isEffectivelyPaused(state: PortalState): boolean {
  if (state.runner.paused) return true
  if (state.settings.pauseOnBattery && state.runner.onBattery) return true
  if (state.settings.pauseOnActivity && state.runner.userActive) return true
  return false
}

function pauseReason(state: PortalState): string | null {
  if (state.runner.paused) return 'Paused on request'
  if (state.settings.pauseOnBattery && state.runner.onBattery) return 'Paused on battery'
  if (state.settings.pauseOnActivity && state.runner.userActive) return 'Paused on user activity'
  return null
}

function idleRunner(state: PortalState): PortalState {
  return {
    ...state,
    runner: {
      ...state.runner,
      experimentId: null,
      unitId: null,
      progress: 0,
      elapsedSec: 0,
      cpuPct: 4,
      gpuPct: 0,
      ramMb: 420,
    },
  }
}

function assignNextUnit(state: PortalState): PortalState {
  if (!state.device.connected) return idleRunner(state)
  const selected = state.experiments.filter(
    (experiment) =>
      experiment.status === 'active' && state.selectedExperimentIds.includes(experiment.id),
  )
  if (selected.length === 0) {
    return {
      ...state,
      runner: {
        ...state.runner,
        experimentId: null,
        unitId: null,
        progress: 0,
        elapsedSec: 0,
        cpuPct: 4,
        gpuPct: 0,
        ramMb: 420,
      },
    }
  }

  const currentIndex = selected.findIndex((item) => item.id === state.runner.experimentId)
  const experiment = selected[(currentIndex + 1) % selected.length]
  const prefix = causePrefix(experiment.cause)
  const { id: unitId, nextSeq } = nextId(state, `WU-${prefix}`)
  const durationHours =
    (experiment.targetMinutesMin + experiment.targetMinutesMax) / 2 / 60

  const unit: WorkUnit = {
    id: unitId,
    experimentId: experiment.id,
    status: 'running',
    durationHours,
    computeMachine: THIS_MACHINE,
    verifyMachine: null,
    thirdMachine: null,
    resultHash: null,
    verifyHash: null,
    quorum: null,
    assignedAt: new Date().toISOString(),
    verifiedAt: null,
  }

  const experiments = state.experiments.map((item) =>
    item.id === experiment.id
      ? {
          ...item,
          unitsQueued: Math.max(0, item.unitsQueued - 1),
          unitsRunning: item.unitsRunning + 1,
        }
      : item,
  )

  const assigned: LedgerEntry = {
    id: `L-R-${String(nextSeq).padStart(4, '0')}`,
    event: 'unit_assigned',
    unitId,
    experimentId: experiment.id,
    experimentTitle: experiment.title,
    quorum: null,
    amountUsd: 0,
    credits: 0,
    timestamp: unit.assignedAt ?? new Date().toISOString(),
    note: `Assigned to ${THIS_MACHINE}. Simulated Phase 1 assignment.`,
    audience: 'researcher',
  }

  return {
    ...state,
    nextSeq,
    experiments,
    units: [unit, ...state.units],
    researcherLedger: experiment.postedByYou
      ? [assigned, ...state.researcherLedger]
      : state.researcherLedger,
    runner: {
      ...state.runner,
      experimentId: experiment.id,
      unitId,
      progress: 0,
      elapsedSec: 0,
    },
  }
}

function completeCurrentUnit(state: PortalState): PortalState {
  const unit = state.units.find((item) => item.id === state.runner.unitId)
  const experiment = state.experiments.find((item) => item.id === state.runner.experimentId)
  if (!unit || !experiment) return assignNextUnit(state)

  const verifyMachine = pickMachine([THIS_MACHINE], state.nextSeq)
  const resultHash = demoResultHash(`${unit.id}-ok`)
  const mismatch = state.nextSeq % 17 === 0
  const now = new Date().toISOString()

  const finished: WorkUnit = mismatch
    ? {
        ...unit,
        status: 'quarantined',
        verifyMachine,
        thirdMachine: pickMachine([THIS_MACHINE, verifyMachine], state.nextSeq + 3),
        resultHash,
        verifyHash: demoResultHash(`${unit.id}-mismatch`),
        quorum: 'mismatch · quarantined',
      }
    : {
        ...unit,
        status: 'verified',
        verifyMachine,
        resultHash,
        verifyHash: resultHash,
        quorum: experiment.deterministic ? '2/2 match' : '2/2 match within tolerance',
        verifiedAt: now,
      }

  let nextSeq = state.nextSeq + 1
  const amount = unitCreditUsd(
    unit.durationHours,
    experiment.postedRateUsd,
    experiment.platformCut,
  )

  const cruncherLedger = [...state.cruncherLedger]
  if (!mismatch) {
    cruncherLedger.unshift({
      id: `L-C-${String(nextSeq).padStart(4, '0')}`,
      event: 'credit_granted',
      unitId: unit.id,
      experimentId: experiment.id,
      experimentTitle: experiment.title,
      quorum: finished.quorum,
      amountUsd: amount,
      credits: creditsFromUsd(amount),
      timestamp: now,
      note: 'Verified compute share. Simulated Phase 1 credit with a dollar figure attached.',
      audience: 'cruncher',
    })
    nextSeq += 1
  }

  const researcherLedger = [...state.researcherLedger]
  if (experiment.postedByYou) {
    researcherLedger.unshift({
      id: `L-R-${String(nextSeq).padStart(4, '0')}`,
      event: mismatch ? 'dispute_opened' : 'unit_verified',
      unitId: unit.id,
      experimentId: experiment.id,
      experimentTitle: experiment.title,
      quorum: finished.quorum,
      amountUsd: mismatch ? 0 : unit.durationHours * experiment.postedRateUsd * 2,
      credits: mismatch ? 0 : creditsFromUsd(unit.durationHours * experiment.postedRateUsd * 2),
      timestamp: now,
      note: mismatch
        ? 'Duplicate results disagreed. Unit quarantined and queued for re-run. No credit granted.'
        : 'Independent recompute matched. Both machines credited from escrow.',
      audience: 'researcher',
    })
    nextSeq += 1
  }

  const experiments = state.experiments.map((item) => {
    if (item.id !== experiment.id) return item
    if (mismatch) {
      return {
        ...item,
        unitsRunning: Math.max(0, item.unitsRunning - 1),
        unitsQuarantined: item.unitsQuarantined + 1,
      }
    }
    return {
      ...item,
      unitsRunning: Math.max(0, item.unitsRunning - 1),
      unitsVerified: item.unitsVerified + 1,
    }
  })

  const after: PortalState = {
    ...state,
    nextSeq,
    experiments,
    units: state.units.map((item) => (item.id === unit.id ? finished : item)),
    cruncherLedger,
    researcherLedger,
  }

  return assignNextUnit(after)
}

function tick(state: PortalState): PortalState {
  const paused = isEffectivelyPaused(state)
  const ceilingCpu = state.settings.cpuCeiling
  const ceilingGpu = state.settings.gpuCeiling
  const wobble = Math.sin(Date.now() / 1400)

  if (!state.device.connected || !state.runner.unitId || paused) {
    return {
      ...state,
      runner: {
        ...state.runner,
        cpuPct: paused ? 3 : 6,
        gpuPct: 0,
        ramMb: paused ? 380 : 460,
      },
    }
  }

  const progress = Math.min(100, state.runner.progress + 100 / DEMO_UNIT_SECONDS)
  const next: PortalState = {
    ...state,
    runner: {
      ...state.runner,
      progress,
      elapsedSec: state.runner.elapsedSec + 1,
      cpuPct: Math.max(8, Math.min(ceilingCpu, ceilingCpu * (0.72 + wobble * 0.08))),
      gpuPct: Math.max(0, Math.min(ceilingGpu, ceilingGpu * (0.78 + wobble * 0.07))),
      ramMb: Math.min(
        state.settings.memoryCeilingMb,
        Math.round(1800 + state.settings.memoryCeilingMb * 0.28 + wobble * 80),
      ),
    },
  }

  if (progress >= 100) return completeCurrentUnit(next)
  return next
}

function tickResearcherQueues(state: PortalState): PortalState {
  const experiments = state.experiments.map((experiment, index) => {
    if (experiment.status !== 'active') return experiment
    if (experiment.unitsQueued <= 0) return experiment
    if ((state.nextSeq + index) % 5 !== 0) return experiment
    return {
      ...experiment,
      unitsQueued: experiment.unitsQueued - 1,
      unitsVerified: experiment.unitsVerified + 1,
    }
  })
  return { ...state, experiments }
}

export function PortalProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState<PortalState>(() => loadState())

  useEffect(() => {
    persist(state)
  }, [state])

  useEffect(() => {
    const id = window.setInterval(() => {
      setState((prev) => tickResearcherQueues(tick(prev)))
    }, 1000)
    return () => window.clearInterval(id)
  }, [])

  const setView = useCallback((view: View) => {
    setState((prev) => ({ ...prev, view }))
  }, [])

  const setRole = useCallback((role: Role) => {
    setState((prev) => ({
      ...prev,
      role,
      view: role === 'cruncher' ? 'cruncher' : 'researcher',
    }))
  }, [])

  const toggleExperiment = useCallback((id: string) => {
    setState((prev) => {
      const selected = prev.selectedExperimentIds.includes(id)
        ? prev.selectedExperimentIds.filter((item) => item !== id)
        : [...prev.selectedExperimentIds, id]
      const next = { ...prev, selectedExperimentIds: selected }
      if (!next.device.connected) return next
      if (next.runner.experimentId && !selected.includes(next.runner.experimentId)) {
        return assignNextUnit({
          ...next,
          runner: { ...next.runner, experimentId: null, unitId: null },
        })
      }
      if (!next.runner.unitId && selected.length > 0) return assignNextUnit(next)
      return next
    })
  }, [])

  const togglePause = useCallback(() => {
    setState((prev) => ({
      ...prev,
      runner: { ...prev.runner, paused: !prev.runner.paused },
    }))
  }, [])

  const updateSettings = useCallback((patch: Partial<RunnerSettings>) => {
    setState((prev) => ({ ...prev, settings: { ...prev.settings, ...patch } }))
  }, [])

  const setDonateEarnings = useCallback((value: boolean) => {
    setState((prev) => ({ ...prev, donateEarnings: value }))
  }, [])

  const donateBalance = useCallback(() => {
    setState((prev) => {
      const balance = availableBalanceUsd(prev)
      if (balance <= 0) return prev
      const entry: LedgerEntry = {
        id: `L-C-${String(prev.nextSeq + 1).padStart(4, '0')}`,
        event: 'donation_recorded',
        unitId: null,
        experimentId: prev.selectedExperimentIds[0] ?? null,
        experimentTitle:
          prev.experiments.find((item) => item.id === prev.selectedExperimentIds[0])?.title ??
          'Selected research',
        quorum: null,
        amountUsd: -balance,
        credits: -creditsFromUsd(balance),
        timestamp: new Date().toISOString(),
        note: 'Earnings donated to the selected research. Simulated Phase 1 donation; payout fees avoided.',
        audience: 'cruncher',
      }
      return {
        ...prev,
        nextSeq: prev.nextSeq + 1,
        donatedUsd: prev.donatedUsd + balance,
        cruncherLedger: [entry, ...prev.cruncherLedger],
      }
    })
  }, [])

  const requestPayout = useCallback(() => {
    setState((prev) => {
      if (prev.donateEarnings) return prev
      const balance = availableBalanceUsd(prev)
      if (balance < PAYOUT_THRESHOLD_USD) return prev
      const entry: LedgerEntry = {
        id: `L-C-${String(prev.nextSeq + 1).padStart(4, '0')}`,
        event: 'payout_made',
        unitId: null,
        experimentId: null,
        experimentTitle: null,
        quorum: null,
        amountUsd: -balance,
        credits: -creditsFromUsd(balance),
        timestamp: new Date().toISOString(),
        note: 'Simulated batched payout. Phase 1 records a dollar figure; no real money moves.',
        audience: 'cruncher',
      }
      return {
        ...prev,
        nextSeq: prev.nextSeq + 1,
        paidOutUsd: prev.paidOutUsd + balance,
        cruncherLedger: [entry, ...prev.cruncherLedger],
      }
    })
  }, [])

  const setSimulatedBattery = useCallback((value: boolean) => {
    setState((prev) => ({ ...prev, runner: { ...prev.runner, onBattery: value } }))
  }, [])

  const setSimulatedActivity = useCallback((value: boolean) => {
    setState((prev) => ({ ...prev, runner: { ...prev.runner, userActive: value } }))
  }, [])

  const postExperiment = useCallback((input: NewExperimentInput) => {
    let created: Experiment | null = null
    setState((prev) => {
      const breakdown = escrowBreakdown(
        input.verifiedHours,
        input.postedRateUsd,
        input.platformCut,
      )
      const seq = prev.nextSeq + 1
      const id = `exp-you-${seq}`
      const unitsTotal = Math.max(8, Math.round(input.verifiedHours * 2))
      const experiment: Experiment = {
        id,
        title: input.title.trim(),
        cause: input.cause,
        causeId: causeIdFor(input.cause),
        field: input.field.trim() || input.cause,
        pitch: input.pitch.trim(),
        winLooksLike: input.winLooksLike.trim(),
        postedRateUsd: input.postedRateUsd,
        verificationLabel: input.deterministic
          ? '2/2 duplicate · deterministic'
          : `2/2 duplicate · tolerance ${input.tolerance ?? 0.01}`,
        image: input.image.trim(),
        digest: input.digest.trim() || demoDigest(`${id}-${input.image}`),
        targetMinutesMin: input.targetMinutesMin,
        targetMinutesMax: input.targetMinutesMax,
        deterministic: input.deterministic,
        tolerance: input.deterministic ? null : input.tolerance,
        maxMemoryMb: input.maxMemoryMb,
        maxWallClockMin: input.maxWallClockMin,
        unitsTotal,
        unitsQueued: unitsTotal,
        unitsRunning: 0,
        unitsVerified: 0,
        unitsQuarantined: 0,
        escrowUsd: breakdown.escrowUsd,
        platformCut: input.platformCut,
        postedByYou: true,
        status: 'active',
      }
      created = experiment
      const escrowEntry: LedgerEntry = {
        id: `L-R-${String(seq).padStart(4, '0')}`,
        event: 'escrow_funded',
        unitId: null,
        experimentId: id,
        experimentTitle: experiment.title,
        quorum: null,
        amountUsd: breakdown.escrowUsd,
        credits: creditsFromUsd(breakdown.escrowUsd),
        timestamp: new Date().toISOString(),
        note: 'Simulated escrow funded before posting. No funds, no job posting.',
        audience: 'researcher',
      }
      return {
        ...prev,
        nextSeq: seq,
        experiments: [experiment, ...prev.experiments],
        researcherLedger: [escrowEntry, ...prev.researcherLedger],
      }
    })
    if (!created) {
      throw new Error('Experiment was not created')
    }
    return created
  }, [])

  const setDeviceOs = useCallback((os: DeviceOs) => {
    setState((prev) => ({
      ...prev,
      device: {
        ...prev.device,
        os,
        downloaded: prev.device.os === os ? prev.device.downloaded : false,
        pairingCode: prev.device.os === os ? prev.device.pairingCode : null,
      },
    }))
  }, [])

  const downloadRunner = useCallback(() => {
    setState((prev) => {
      if (!prev.device.os) return prev
      return {
        ...prev,
        device: { ...prev.device, downloaded: true },
      }
    })
  }, [])

  const beginPairing = useCallback(() => {
    setState((prev) => {
      const pairingCode = `PBD-${Math.floor(1000 + Math.random() * 9000)}`
      return {
        ...prev,
        device: { ...prev.device, pairingCode },
      }
    })
  }, [])

  const connectDevice = useCallback(() => {
    setState((prev) => {
      if (!prev.device.pairingCode) return prev
      const connected = {
        ...prev,
        device: { ...prev.device, connected: true },
      }
      if (connected.selectedExperimentIds.length === 0) return idleRunner(connected)
      return assignNextUnit(connected)
    })
  }, [])

  const disconnectDevice = useCallback(() => {
    setState((prev) =>
      idleRunner({
        ...prev,
        device: {
          connected: false,
          os: null,
          downloaded: false,
          pairingCode: null,
        },
        runner: { ...prev.runner, paused: false, onBattery: false, userActive: false },
      }),
    )
  }, [])

  const resetDemo = useCallback(() => {
    const fresh = createSeedState()
    setState(fresh)
    persist(fresh)
  }, [])

  const value = useMemo<PortalContextValue>(
    () => ({
      state,
      balanceUsd: availableBalanceUsd(state),
      payoutThresholdUsd: PAYOUT_THRESHOLD_USD,
      effectivelyPaused: isEffectivelyPaused(state),
      pauseReason: pauseReason(state),
      setView,
      setRole,
      toggleExperiment,
      togglePause,
      updateSettings,
      setDonateEarnings,
      donateBalance,
      requestPayout,
      setSimulatedBattery,
      setSimulatedActivity,
      postExperiment,
      setDeviceOs,
      downloadRunner,
      beginPairing,
      connectDevice,
      disconnectDevice,
      resetDemo,
    }),
    [
      state,
      setView,
      setRole,
      toggleExperiment,
      togglePause,
      updateSettings,
      setDonateEarnings,
      donateBalance,
      requestPayout,
      setSimulatedBattery,
      setSimulatedActivity,
      postExperiment,
      setDeviceOs,
      downloadRunner,
      beginPairing,
      connectDevice,
      disconnectDevice,
      resetDemo,
    ],
  )

  return <PortalContext.Provider value={value}>{children}</PortalContext.Provider>
}
