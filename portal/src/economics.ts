import type { EscrowBreakdown } from './types'

/** United States average electricity price used in ECONOMICS.md. */
export const ELECTRICITY_USD_PER_KWH = 0.17

export const ELECTRICITY_FLOOR = [
  { machine: 'Gaming desktop', drawW: 350, costPerHourUsd: 0.06, costPer100HoursUsd: 6.0 },
  { machine: 'Mid-range desktop', drawW: 250, costPerHourUsd: 0.043, costPer100HoursUsd: 4.25 },
  { machine: 'Laptop', drawW: 30, costPerHourUsd: 0.005, costPer100HoursUsd: 0.51 },
] as const

export const MIDRANGE_FLOOR_USD = 0.043
export const GAMING_FLOOR_USD = 0.06

/** Researcher window from ECONOMICS.md: roughly $0.10 to $0.30 per compute-hour. */
export const RATE_MIN_USD = 0.1
export const RATE_MAX_USD = 0.3

/** Visible platform cut: 10–20%. Default sits in the middle of that range. */
export const PLATFORM_CUT_MIN = 0.1
export const PLATFORM_CUT_MAX = 0.2
export const DEFAULT_PLATFORM_CUT = 0.15

/** v1: duplicate 100% of units. Cost per verified hour doubles. */
export const VERIFICATION_MULTIPLIER = 2

/** Batched payouts. Micro-payouts must aggregate; this prototype uses $5.00. */
export const PAYOUT_THRESHOLD_USD = 5

/** Phase 1 reports a real dollar figure on simulated credits. 1 credit = $0.01. */
export const CREDIT_USD = 0.01

export const WORK_UNIT_MINUTES_MIN = 10
export const WORK_UNIT_MINUTES_MAX = 60

export function creditsFromUsd(amountUsd: number): number {
  return Math.round((amountUsd / CREDIT_USD) * 100) / 100
}

export function cruncherShare(platformCut: number): number {
  return 1 - platformCut
}

export function cruncherHourUsd(postedRateUsd: number, platformCut: number): number {
  return (postedRateUsd * cruncherShare(platformCut)) / VERIFICATION_MULTIPLIER
}

export function escrowBreakdown(
  verifiedHours: number,
  postedRateUsd: number,
  platformCut: number,
): EscrowBreakdown {
  const computeUsd = verifiedHours * postedRateUsd
  const verificationUsd = verifiedHours * postedRateUsd
  const grossUsd = computeUsd + verificationUsd
  const platformUsd = grossUsd * platformCut
  const cruncherPoolUsd = grossUsd * cruncherShare(platformCut)
  const hour = cruncherHourUsd(postedRateUsd, platformCut)

  return {
    verifiedHours,
    postedRateUsd,
    platformCut,
    computeUsd,
    verificationUsd,
    grossUsd,
    platformUsd,
    cruncherPoolUsd,
    computeMachineUsd: cruncherPoolUsd / 2,
    verifyMachineUsd: cruncherPoolUsd / 2,
    escrowUsd: grossUsd,
    cruncherHourUsd: hour,
    belowMidrangeFloor: hour + 1e-9 < MIDRANGE_FLOOR_USD,
    belowGamingFloor: hour + 1e-9 < GAMING_FLOOR_USD,
  }
}

export function unitCreditUsd(
  durationHours: number,
  postedRateUsd: number,
  platformCut: number,
): number {
  return durationHours * cruncherHourUsd(postedRateUsd, platformCut)
}
