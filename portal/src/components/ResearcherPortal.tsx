import { useEffect, useMemo, useState, type FormEvent } from 'react'
import {
  DEFAULT_PLATFORM_CUT,
  PLATFORM_CUT_MAX,
  PLATFORM_CUT_MIN,
  RATE_MAX_USD,
  RATE_MIN_USD,
  WORK_UNIT_MINUTES_MAX,
  WORK_UNIT_MINUTES_MIN,
  escrowBreakdown,
} from '../economics'
import { exportProvenanceJson, exportResearcherLedgerCsv } from '../exportData'
import { formatTime, pct, shortDigest, usd } from '../format'
import { CAUSES } from '../seed'
import { usePortal } from '../usePortal'
import { TellResearcher } from './ShareMarketing'
import type { Cause, Experiment, NewExperimentInput, WorkUnit } from '../types'

const EMPTY_FORM: NewExperimentInput = {
  title: '',
  cause: 'Lung Cancer',
  field: '',
  pitch: '',
  winLooksLike: '',
  postedRateUsd: 0.2,
  image: '',
  digest: '',
  targetMinutesMin: 10,
  targetMinutesMax: 60,
  deterministic: true,
  tolerance: 0.01,
  maxMemoryMb: 4096,
  maxWallClockMin: 60,
  verifiedHours: 40,
  platformCut: DEFAULT_PLATFORM_CUT,
}

export function ResearcherPortal() {
  const { state, postExperiment } = usePortal()
  const [form, setForm] = useState<NewExperimentInput>(EMPTY_FORM)
  const [escrowFunded, setEscrowFunded] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [postedTitle, setPostedTitle] = useState<string | null>(null)
  const [openExperimentId, setOpenExperimentId] = useState<string | null>(null)

  const yours = state.experiments.filter((experiment) => experiment.postedByYou)
  const breakdown = escrowBreakdown(form.verifiedHours, form.postedRateUsd, form.platformCut)
  const openExperiment = yours.find((item) => item.id === openExperimentId) ?? null
  const openUnits = useMemo(
    () => state.units.filter((unit) => unit.experimentId === openExperimentId),
    [state.units, openExperimentId],
  )

  function update<K extends keyof NewExperimentInput>(key: K, value: NewExperimentInput[K]) {
    setForm((prev) => ({ ...prev, [key]: value }))
    if (key === 'verifiedHours' || key === 'postedRateUsd' || key === 'platformCut') {
      setEscrowFunded(false)
    }
    setPostedTitle(null)
  }

  function onSubmit(event: FormEvent) {
    event.preventDefault()
    setError(null)
    if (!form.title.trim() || !form.pitch.trim() || !form.winLooksLike.trim() || !form.image.trim()) {
      setError('Title, plain-language pitch, win line, and container image are required.')
      return
    }
    if (form.targetMinutesMin < WORK_UNIT_MINUTES_MIN || form.targetMinutesMax > WORK_UNIT_MINUTES_MAX) {
      setError('Work unit target duration must stay between 10 and 60 minutes.')
      return
    }
    if (form.targetMinutesMin > form.targetMinutesMax) {
      setError('Minimum work-unit duration cannot exceed the maximum.')
      return
    }
    if (!escrowFunded) {
      setError('Fund escrow before posting. No funds, no job posting.')
      return
    }
    const created = postExperiment(form)
    setPostedTitle(created.title)
    setForm(EMPTY_FORM)
    setEscrowFunded(false)
  }

  return (
    <div className="page" id="post-a-research-job">
      <div className="page-head">
        <div>
          <p className="eyebrow">For labs and scientists</p>
          <h1>Post a Research Job</h1>
          <p className="lede">
            Fund escrow, publish a plain-language pitch, and watch verification. Results
            belong to the researcher. The platform reports outcomes, including failures.
            Demo escrow is simulated.
          </p>
        </div>
        <div className="subnav">
          <a href="#post">Post Experiment</a>
          <a href="#dashboard">Verification Dashboard</a>
          <a
            href="https://coordinator-production-5ed09ed3.up.railway.app/results"
            target="_blank"
            rel="noreferrer"
          >
            Download verified results
          </a>
        </div>
      </div>

      <section id="post" className="panel">
        <div className="panel-head">
          <div>
            <h2>Post Experiment Flow</h2>
            <p>Submitting adds the experiment to this dashboard and to the Lend My Device catalog.</p>
          </div>
        </div>

        <form className="post-form" onSubmit={onSubmit}>
          <div className="form-grid">
            <label>
              Title
              <input
                value={form.title}
                onChange={(event) => update('title', event.target.value)}
                placeholder="e.g. Kinase inhibitor docking sweep"
              />
            </label>
            <label>
              Cause
              <select
                value={form.cause}
                onChange={(event) => update('cause', event.target.value as Cause)}
              >
                {CAUSES.map((cause) => (
                  <option key={cause} value={cause}>
                    {cause}
                  </option>
                ))}
              </select>
            </label>
            <label className="span-2">
              Field of study
              <input
                value={form.field}
                onChange={(event) => update('field', event.target.value)}
                placeholder="e.g. Computational oncology"
              />
            </label>
            <label className="span-2">
              Plain-language pitch
              <textarea
                rows={3}
                value={form.pitch}
                onChange={(event) => update('pitch', event.target.value)}
                placeholder="A description a nonscientist can read."
              />
            </label>
            <label className="span-2">
              What would a win look like?
              <input
                value={form.winLooksLike}
                onChange={(event) => update('winLooksLike', event.target.value)}
                placeholder="One line. No promise of a paper, a product, or a cure."
              />
            </label>
            <label>
              Container image
              <input
                value={form.image}
                onChange={(event) => update('image', event.target.value)}
                placeholder="ghcr.io/lab/experiment:1.0.0"
              />
            </label>
            <label>
              Image digest
              <input
                value={form.digest}
                onChange={(event) => update('digest', event.target.value)}
                placeholder="sha256:… (optional in this prototype)"
              />
            </label>
            <label>
              Work unit min (minutes)
              <input
                type="number"
                min={WORK_UNIT_MINUTES_MIN}
                max={WORK_UNIT_MINUTES_MAX}
                value={form.targetMinutesMin}
                onChange={(event) => update('targetMinutesMin', Number(event.target.value))}
              />
            </label>
            <label>
              Work unit max (minutes)
              <input
                type="number"
                min={WORK_UNIT_MINUTES_MIN}
                max={WORK_UNIT_MINUTES_MAX}
                value={form.targetMinutesMax}
                onChange={(event) => update('targetMinutesMax', Number(event.target.value))}
              />
            </label>
            <label>
              Max memory (MB)
              <input
                type="number"
                min={512}
                value={form.maxMemoryMb}
                onChange={(event) => update('maxMemoryMb', Number(event.target.value))}
              />
            </label>
            <label>
              Max wall-clock (minutes)
              <input
                type="number"
                min={10}
                value={form.maxWallClockMin}
                onChange={(event) => update('maxWallClockMin', Number(event.target.value))}
              />
            </label>
            <label className="toggle span-2">
              <input
                type="checkbox"
                checked={form.deterministic}
                onChange={(event) => update('deterministic', event.target.checked)}
              />
              Deterministic experiment (exact compare). Uncheck for floating-point tolerance.
            </label>
            {!form.deterministic && (
              <label>
                Agreement tolerance
                <input
                  type="number"
                  min={0}
                  max={1}
                  step={0.001}
                  value={form.tolerance ?? 0.01}
                  onChange={(event) => update('tolerance', Number(event.target.value))}
                />
              </label>
            )}
            <label>
              Posted rate ($ / compute-hour)
              <input
                type="number"
                min={RATE_MIN_USD}
                max={RATE_MAX_USD}
                step={0.01}
                value={form.postedRateUsd}
                onChange={(event) => update('postedRateUsd', Number(event.target.value))}
              />
            </label>
            <label>
              Verified compute-hours
              <input
                type="number"
                min={1}
                value={form.verifiedHours}
                onChange={(event) => update('verifiedHours', Number(event.target.value))}
              />
            </label>
            <label>
              Platform cut {pct(form.platformCut)}
              <input
                type="range"
                min={PLATFORM_CUT_MIN}
                max={PLATFORM_CUT_MAX}
                step={0.01}
                value={form.platformCut}
                onChange={(event) => update('platformCut', Number(event.target.value))}
              />
            </label>
          </div>

          <aside className="escrow">
            <h3>Upfront Escrow Calculator</h3>
            <p>
              Duplicate verification is priced in from the start. v1 recomputes 100% of
              units, so the verification tax is 2×.
            </p>
            <dl>
              <div>
                <dt>Compute ({form.verifiedHours} h × {usd(form.postedRateUsd)})</dt>
                <dd>{usd(breakdown.computeUsd)}</dd>
              </div>
              <div>
                <dt>2× duplicate verification tax</dt>
                <dd>{usd(breakdown.verificationUsd)}</dd>
              </div>
              <div>
                <dt>Gross compute + verification</dt>
                <dd>{usd(breakdown.grossUsd)}</dd>
              </div>
              <div>
                <dt>Visible platform cut ({pct(form.platformCut)})</dt>
                <dd>{usd(breakdown.platformUsd)}</dd>
              </div>
              <div>
                <dt>Device-lender pool ({pct(1 - form.platformCut)}), split compute / verify</dt>
                <dd>
                  {usd(breakdown.cruncherPoolUsd)} · {usd(breakdown.computeMachineUsd)} /{' '}
                  {usd(breakdown.verifyMachineUsd)}
                </dd>
              </div>
              <div className="total">
                <dt>Escrow to fund</dt>
                <dd>{usd(breakdown.escrowUsd)}</dd>
              </div>
            </dl>
            <p className="fine">
              Implied hourly share for people lending a device: {usd(breakdown.cruncherHourUsd, 4)} per hour after
              the split. Electricity floor for a mid-range desktop is about $0.043/hour.
            </p>
            {breakdown.belowGamingFloor && (
              <p className="warn">
                At this rate and cut, a gaming desktop may earn less than its $0.06/hour
                power cost. The floor is a hard rule: nobody lending a device should be paid less than
                marginal electricity.
              </p>
            )}
            <button
              type="button"
              className={escrowFunded ? 'btn ghost' : 'btn primary'}
              onClick={() => setEscrowFunded(true)}
            >
              {escrowFunded ? 'Escrow funded (simulated)' : `Fund escrow ${usd(breakdown.escrowUsd)} (simulated)`}
            </button>
          </aside>

          {error && <p className="warn span-all">{error}</p>}
          {postedTitle && (
            <p className="ok span-all">
              Posted “{postedTitle}”. It is live on this dashboard and in the Lend My Device
              catalog.
            </p>
          )}
          <div className="span-all">
            <button type="submit" className="btn primary">
              Submit experiment
            </button>
          </div>
        </form>
      </section>

      <section id="dashboard" className="panel">
        <div className="panel-head">
          <div>
            <h2>Active Experiments & Verification Dashboard</h2>
            <p>Queued, running, verified 2/2, and quarantined units. Open provenance for any experiment.</p>
          </div>
          <button
            type="button"
            className="btn ghost"
            onClick={() => exportResearcherLedgerCsv(state.researcherLedger)}
          >
            Export Ledger (CSV)
          </button>
        </div>

        <div className="dash-list">
          {yours.map((experiment) => (
            <ExperimentRow
              key={experiment.id}
              experiment={experiment}
              onProvenance={() => setOpenExperimentId(experiment.id)}
            />
          ))}
        </div>
      </section>

      {openExperiment && (
        <ProvenanceDrawer
          experiment={openExperiment}
          units={openUnits}
          onClose={() => setOpenExperimentId(null)}
        />
      )}
      <TellResearcher />
    </div>
  )
}

function ExperimentRow({
  experiment,
  onProvenance,
}: {
  experiment: Experiment
  onProvenance: () => void
}) {
  const done = experiment.unitsVerified + experiment.unitsQuarantined
  const progress = experiment.unitsTotal === 0 ? 0 : (experiment.unitsVerified / experiment.unitsTotal) * 100

  return (
    <article className="dash-card">
      <div className="exp-top">
        <span className="cause">{experiment.cause}</span>
        <span className="verify">{experiment.verificationLabel}</span>
      </div>
      <h3>{experiment.title}</h3>
      <p className="win">{experiment.winLooksLike}</p>
      <div className="progress-block">
        <div className="progress-label">
          <span>Verified progress</span>
          <span>{Math.round(progress)}%</span>
        </div>
        <div className="bar">
          <span style={{ width: `${progress}%` }} />
        </div>
      </div>
      <dl className="meta">
        <div>
          <dt>Queued</dt>
          <dd>{experiment.unitsQueued}</dd>
        </div>
        <div>
          <dt>Running</dt>
          <dd>{experiment.unitsRunning}</dd>
        </div>
        <div>
          <dt>Verified 2/2</dt>
          <dd>{experiment.unitsVerified}</dd>
        </div>
        <div>
          <dt>Quarantined / re-run</dt>
          <dd>{experiment.unitsQuarantined}</dd>
        </div>
        <div>
          <dt>Escrow</dt>
          <dd>{usd(experiment.escrowUsd)}</dd>
        </div>
        <div>
          <dt>Settled units</dt>
          <dd>
            {done} / {experiment.unitsTotal}
          </dd>
        </div>
      </dl>
      <p className="fine">
        <code>{experiment.image}</code> · {shortDigest(experiment.digest)}
      </p>
      <button type="button" className="btn ghost" onClick={onProvenance}>
        Open Provenance Record
      </button>
    </article>
  )
}

function ProvenanceDrawer({
  experiment,
  units,
  onClose,
}: {
  experiment: Experiment
  units: WorkUnit[]
  onClose: () => void
}) {
  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  return (
    <div className="drawer-backdrop" onClick={onClose} role="presentation">
      <aside
        className="drawer"
        role="dialog"
        aria-labelledby="provenance-title"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="panel-head">
          <div>
            <p className="eyebrow">Provenance Record</p>
            <h2 id="provenance-title">{experiment.title}</h2>
            <p>
              Pseudonymous machines only. People lending a device never see a lab’s contact data;
              labs never see a person’s identity beyond a machine ID.
            </p>
          </div>
          <button type="button" className="btn ghost" onClick={onClose}>
            Close
          </button>
        </div>
        <div className="btn-row">
          <button
            type="button"
            className="btn ghost"
            onClick={() => exportProvenanceJson(experiment, units)}
          >
            Export Provenance (JSON)
          </button>
        </div>
        {units.length === 0 ? (
          <p className="empty">No units have been assigned yet. Provenance appears as machines return work.</p>
        ) : (
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Unit</th>
                  <th>Status</th>
                  <th>Computed by</th>
                  <th>Verified by</th>
                  <th>Result hash</th>
                  <th>Quorum</th>
                  <th>When</th>
                </tr>
              </thead>
              <tbody>
                {units.map((unit) => (
                  <tr key={unit.id}>
                    <td>
                      <code>{unit.id}</code>
                    </td>
                    <td>{unit.status}</td>
                    <td>
                      <code>{unit.computeMachine ?? '—'}</code>
                    </td>
                    <td>
                      <code>{unit.verifyMachine ?? unit.thirdMachine ?? '—'}</code>
                    </td>
                    <td>
                      <code title={unit.resultHash ?? ''}>
                        {unit.resultHash ? shortDigest(unit.resultHash) : '—'}
                      </code>
                    </td>
                    <td>{unit.quorum ?? '—'}</td>
                    <td>{unit.verifiedAt ? formatTime(unit.verifiedAt) : unit.assignedAt ? formatTime(unit.assignedAt) : '—'}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </aside>
    </div>
  )
}
