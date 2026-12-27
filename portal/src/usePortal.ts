import { createContext, useContext } from 'react'
import type {
  DeviceOs,
  Experiment,
  NewExperimentInput,
  Role,
  RunnerSettings,
  View,
} from './types'
import type { PortalState } from './types'

export interface PortalContextValue {
  state: PortalState
  balanceUsd: number
  payoutThresholdUsd: number
  effectivelyPaused: boolean
  pauseReason: string | null
  setView: (view: View) => void
  setRole: (role: Role) => void
  toggleExperiment: (id: string) => void
  togglePause: () => void
  updateSettings: (patch: Partial<RunnerSettings>) => void
  setDonateEarnings: (value: boolean) => void
  donateBalance: () => void
  requestPayout: () => void
  setSimulatedBattery: (value: boolean) => void
  setSimulatedActivity: (value: boolean) => void
  postExperiment: (input: NewExperimentInput) => Experiment
  setDeviceOs: (os: DeviceOs) => void
  downloadRunner: () => void
  beginPairing: () => void
  connectDevice: () => void
  disconnectDevice: () => void
  resetDemo: () => void
}

export const PortalContext = createContext<PortalContextValue | null>(null)

export function usePortal(): PortalContextValue {
  const value = useContext(PortalContext)
  if (!value) throw new Error('usePortal must be used within PortalProvider')
  return value
}
