export const RUNNER_ORIGIN = 'http://localhost:4180'

export interface RunnerStatus {
  researchCause?: string
  researchLabel?: string
  researchCauses?: Array<{ id: string; cause: string }>
  active?: { researchCause?: string; researchLabel?: string } | null
}

export async function fetchRunnerStatus(): Promise<RunnerStatus | null> {
  try {
    const response = await fetch(`${RUNNER_ORIGIN}/api/status`, {
      method: 'GET',
      mode: 'cors',
    })
    if (!response.ok) return null
    return (await response.json()) as RunnerStatus
  } catch {
    return null
  }
}

export async function postResearchCause(causeId: string): Promise<RunnerStatus | null> {
  try {
    const response = await fetch(`${RUNNER_ORIGIN}/api/research-cause`, {
      method: 'POST',
      mode: 'cors',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ causeId, cause: causeId }),
    })
    if (!response.ok) return null
    return (await response.json()) as RunnerStatus
  } catch {
    return null
  }
}

export function activeCauseName(status: RunnerStatus | null): string | null {
  if (!status) return null
  if (status.active?.researchLabel) return status.active.researchLabel
  if (status.researchLabel) return status.researchLabel
  const id = status.active?.researchCause ?? status.researchCause
  const listed = status.researchCauses?.find((item) => item.id === id)
  return listed?.cause ?? id ?? null
}
