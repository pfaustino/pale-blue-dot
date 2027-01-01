import type { Cause, CauseId } from './types'

export interface CauseOption {
  id: CauseId
  label: Cause
}

export const CAUSE_OPTIONS: CauseOption[] = [
  { id: 'lung-cancer', label: 'Lung Cancer' },
  { id: 'parkinsons', label: "Parkinson's" },
  { id: 'alzheimers', label: "Alzheimer's" },
  { id: 'epilepsy', label: 'Epilepsy' },
  { id: 'climate-oceans', label: 'Climate & Oceans' },
  { id: 'antimicrobial-resistance', label: 'Antimicrobial Resistance' },
  { id: 'clean-energy', label: 'Clean Energy Materials' },
  { id: 'neglected-diseases', label: 'Neglected Tropical Diseases' },
]

export const CAUSES = CAUSE_OPTIONS.map((item) => item.label)

export function causeIdFor(label: Cause): CauseId {
  const match = CAUSE_OPTIONS.find((item) => item.label === label)
  return match?.id ?? 'lung-cancer'
}

export function causeLabelFor(id: string | null | undefined): string {
  const match = CAUSE_OPTIONS.find((item) => item.id === id)
  return match?.label ?? id ?? 'Unknown cause'
}
