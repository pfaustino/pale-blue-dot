import { downloadFile, toCsv } from './format'
import type { Experiment, LedgerEntry, WorkUnit } from './types'

export function exportCruncherLedgerCsv(entries: LedgerEntry[]): void {
  const csv = toCsv(
    [
      'entry_id',
      'event',
      'unit_id',
      'experiment',
      'quorum',
      'amount_usd',
      'credits',
      'timestamp',
      'note',
    ],
    entries.map((entry) => [
      entry.id,
      entry.event,
      entry.unitId,
      entry.experimentTitle,
      entry.quorum,
      entry.amountUsd.toFixed(4),
      entry.credits,
      entry.timestamp,
      entry.note,
    ]),
  )
  downloadFile('pale-blue-dot-cruncher-ledger.csv', csv, 'text/csv;charset=utf-8')
}

export function exportCruncherLedgerJson(entries: LedgerEntry[]): void {
  downloadFile(
    'pale-blue-dot-cruncher-ledger.json',
    `${JSON.stringify({ simulated: true, phase: 'Phase 1 paper pilot', entries }, null, 2)}\n`,
    'application/json',
  )
}

export function exportResearcherLedgerCsv(entries: LedgerEntry[]): void {
  const csv = toCsv(
    [
      'entry_id',
      'event',
      'unit_id',
      'experiment',
      'quorum',
      'amount_usd',
      'credits',
      'timestamp',
      'note',
    ],
    entries.map((entry) => [
      entry.id,
      entry.event,
      entry.unitId,
      entry.experimentTitle,
      entry.quorum,
      entry.amountUsd.toFixed(4),
      entry.credits,
      entry.timestamp,
      entry.note,
    ]),
  )
  downloadFile('pale-blue-dot-researcher-ledger.csv', csv, 'text/csv;charset=utf-8')
}

export function exportProvenanceJson(experiment: Experiment, units: WorkUnit[]): void {
  const record = {
    simulated: true,
    phase: 'Phase 1 paper pilot',
    experiment: {
      id: experiment.id,
      title: experiment.title,
      cause: experiment.cause,
      image: experiment.image,
      digest: experiment.digest,
      deterministic: experiment.deterministic,
      tolerance: experiment.tolerance,
    },
    units: units.map((unit) => ({
      unitId: unit.id,
      status: unit.status,
      computeMachine: unit.computeMachine,
      verifyMachine: unit.verifyMachine,
      thirdMachine: unit.thirdMachine,
      resultHash: unit.resultHash,
      verifyHash: unit.verifyHash,
      quorum: unit.quorum,
      assignedAt: unit.assignedAt,
      verifiedAt: unit.verifiedAt,
    })),
  }
  downloadFile(
    `pale-blue-dot-provenance-${experiment.id}.json`,
    `${JSON.stringify(record, null, 2)}\n`,
    'application/json',
  )
}
