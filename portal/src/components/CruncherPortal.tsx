import { useMemo, useState } from 'react'
import {
  DEFAULT_PLATFORM_CUT,
  ELECTRICITY_FLOOR,
  cruncherHourUsd,
} from '../economics'
import { exportCruncherLedgerCsv, exportCruncherLedgerJson } from '../exportData'
import { formatElapsed, formatTime, shortDigest, usd } from '../format'
import { CAUSES, THIS_MACHINE } from '../seed'
import { usePortal } from '../usePortal'
import type { Cause, DeviceOs } from '../types'

const OS_OPTIONS: Array<{ id: DeviceOs; label: string; file: string }> = [
  { id: 'windows', label: 'Windows', file: 'PaleBlueDot-Runner-Setup.exe' },
  { id: 'macos', label: 'macOS', file: 'PaleBlueDot-Runner.dmg' },
  { id: 'linux', label: 'Linux', file: 'pale-blue-dot-runner.AppImage' },
]

export function CruncherPortal() {
  const {
    state,
    balanceUsd,
    payoutThresholdUsd,
    effectivelyPaused,
    pauseReason,
    toggleExperiment,
    togglePause,
    updateSettings,
    setDonateEarnings,
    donateBalance,
    requestPayout,
    setSimulatedBattery,
    setSimulatedActivity,
    setDeviceOs,
    downloadRunner,
    beginPairing,
    connectDevice,
    disconnectDevice,
  } = usePortal()

  const [causeFilter, setCauseFilter] = useState<Cause | 'All'>('All')

  const catalog = useMemo(() => {
    return state.experiments.filter((experiment) => {
      if (experiment.status !== 'active') return false
      if (causeFilter === 'All') return true
      return experiment.cause === causeFilter
    })
  }, [state.experiments, causeFilter])

  const runningExperiment = state.experiments.find(
    (item) => item.id === state.runner.experimentId,
  )
  const runningUnit = state.units.find((item) => item.id === state.runner.unitId)
  const payoutProgress = Math.min(100, (balanceUsd / payoutThresholdUsd) * 100)
  const verifiedRows = state.cruncherLedger.filter(
    (entry) => entry.event === 'credit_granted' || entry.event === 'donation_recorded' || entry.event === 'payout_made',
  )

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <p className="eyebrow">For people lending a device</p>
          <h1>Lend My Device & Earn</h1>
          <p className="lede">
            Choose research by cause. Connect a device before any work starts. Read the
            ledger. Demo data is simulated for the Phase 1 paper pilot.
            {state.device.connected ? (
              <>
                {' '}
                This machine is <code>{THIS_MACHINE}</code>.
              </>
            ) : null}
          </p>
        </div>
        <div className="subnav">
          <a href="#choose">Choose Your Research</a>
          <a href="#runner">Runner & Sandbox</a>
          <a href="#accounting">Accounting & Payouts</a>
        </div>
      </div>

      <section id="choose" className="panel">
        <div className="panel-head">
          <div>
            <h2>Choose Your Research</h2>
            <p>Toggle the causes and experiments this machine will run.</p>
          </div>
          <div className="chip-row">
            <button
              type="button"
              className={causeFilter === 'All' ? 'chip active' : 'chip'}
              onClick={() => setCauseFilter('All')}
            >
              All causes
            </button>
            {CAUSES.map((cause) => (
              <button
                key={cause}
                type="button"
                className={causeFilter === cause ? 'chip active' : 'chip'}
                onClick={() => setCauseFilter(cause)}
              >
                {cause}
              </button>
            ))}
          </div>
        </div>

        <div className="experiment-grid">
          {catalog.map((experiment) => {
            const selected = state.selectedExperimentIds.includes(experiment.id)
            const nowRunning =
              state.device.connected && state.runner.experimentId === experiment.id
            const hourPay = cruncherHourUsd(experiment.postedRateUsd, experiment.platformCut)
            return (
              <article key={experiment.id} className={selected ? 'exp-card selected' : 'exp-card'}>
                <div className="exp-top">
                  <span className="cause">{experiment.cause}</span>
                  <span className="verify">
                    {nowRunning ? `Now running · ${experiment.verificationLabel}` : experiment.verificationLabel}
                  </span>
                </div>
                <h3>{experiment.title}</h3>
                <p>{experiment.pitch}</p>
                <p className="win">
                  <strong>What a win looks like:</strong> {experiment.winLooksLike}
                </p>
                <dl className="meta">
                  <div>
                    <dt>Posted rate</dt>
                    <dd>{usd(experiment.postedRateUsd)} / compute-hour</dd>
                  </div>
                  <div>
                    <dt>Your share, after 2-way split</dt>
                    <dd>{usd(hourPay, 4)} / hour</dd>
                  </div>
                  <div>
                    <dt>Work unit</dt>
                    <dd>
                      {experiment.targetMinutesMin}–{experiment.targetMinutesMax} min
                    </dd>
                  </div>
                  <div>
                    <dt>Verified</dt>
                    <dd>
                      {experiment.unitsVerified} / {experiment.unitsTotal}
                    </dd>
                  </div>
                </dl>
                <button
                  type="button"
                  className={selected ? 'btn primary' : 'btn ghost'}
                  onClick={() => toggleExperiment(experiment.id)}
                >
                  {selected
                    ? state.device.connected
                      ? 'Selected for this machine'
                      : 'Queued until a device connects'
                    : 'Choose this research'}
                </button>
              </article>
            )
          })}
        </div>
      </section>

      <section id="runner" className="panel">
        <div className="panel-head">
          <div>
            <h2>
              {state.device.connected ? 'Runner & Sandbox Monitor' : 'Download & Connect Your Device'}
            </h2>
            <p>
              {state.device.connected
                ? `Device connected${state.device.os ? ` · ${state.device.os}` : ''}${
                    state.device.pairingCode ? ` · pairing ${state.device.pairingCode}` : ''
                  }. Demo clock: units finish faster than a real 10–60 minute run so the loop is visible.`
                : 'No work starts until a runner app is installed and this device is paired.'}
            </p>
          </div>
          {state.device.connected ? (
            <div className="btn-row">
              <button type="button" className="btn primary pause-btn" onClick={togglePause}>
                {state.runner.paused ? 'Resume' : 'Instant Pause'}
              </button>
              <button type="button" className="btn ghost" onClick={disconnectDevice}>
                Disconnect device (reset onboarding)
              </button>
            </div>
          ) : null}
        </div>

        {!state.device.connected ? (
          <DeviceOnboarding
            selectedCount={state.selectedExperimentIds.length}
            os={state.device.os}
            downloaded={state.device.downloaded}
            pairingCode={state.device.pairingCode}
            onOs={setDeviceOs}
            onDownload={downloadRunner}
            onPair={beginPairing}
            onConnect={connectDevice}
          />
        ) : runningExperiment && runningUnit ? (
          <div className="runner-grid">
            <div className="runner-main">
              <p className="eyebrow">{effectivelyPaused ? pauseReason : 'Running'}</p>
              <h3>{runningExperiment.title}</h3>
              <dl className="meta stacked">
                <div>
                  <dt>Work unit</dt>
                  <dd>
                    <code>{runningUnit.id}</code>
                  </dd>
                </div>
                <div>
                  <dt>Container image</dt>
                  <dd>
                    <code>{runningExperiment.image}</code>
                  </dd>
                </div>
                <div>
                  <dt>Image digest</dt>
                  <dd>
                    <code title={runningExperiment.digest}>{shortDigest(runningExperiment.digest)}</code>
                  </dd>
                </div>
                <div>
                  <dt>Elapsed</dt>
                  <dd>{formatElapsed(state.runner.elapsedSec)}</dd>
                </div>
              </dl>
              <div className="badges">
                <span className="badge">--network=none</span>
                <span className="badge">scratch-only filesystem</span>
                <span className="badge">host-enforced limits</span>
              </div>
              <div className="progress-block">
                <div className="progress-label">
                  <span>Simulated progress</span>
                  <span>{Math.round(state.runner.progress)}%</span>
                </div>
                <div className="bar">
                  <span style={{ width: `${state.runner.progress}%` }} />
                </div>
              </div>
              <div className="meters">
                <Meter label="CPU" value={state.runner.cpuPct} ceiling={state.settings.cpuCeiling} unit="%" />
                <Meter label="GPU" value={state.runner.gpuPct} ceiling={state.settings.gpuCeiling} unit="%" />
                <Meter
                  label="RAM"
                  value={state.runner.ramMb}
                  ceiling={state.settings.memoryCeilingMb}
                  unit=" MB"
                />
              </div>
            </div>

            <div className="runner-side">
              <h3>Resource ceilings</h3>
              <label>
                CPU ceiling {state.settings.cpuCeiling}%
                <input
                  type="range"
                  min={10}
                  max={100}
                  value={state.settings.cpuCeiling}
                  onChange={(event) => updateSettings({ cpuCeiling: Number(event.target.value) })}
                />
              </label>
              <label>
                GPU ceiling {state.settings.gpuCeiling}%
                <input
                  type="range"
                  min={0}
                  max={100}
                  value={state.settings.gpuCeiling}
                  onChange={(event) => updateSettings({ gpuCeiling: Number(event.target.value) })}
                />
              </label>
              <label>
                Memory ceiling {state.settings.memoryCeilingMb} MB
                <input
                  type="range"
                  min={1024}
                  max={16384}
                  step={512}
                  value={state.settings.memoryCeilingMb}
                  onChange={(event) =>
                    updateSettings({ memoryCeilingMb: Number(event.target.value) })
                  }
                />
              </label>
              <label className="toggle">
                <input
                  type="checkbox"
                  checked={state.settings.pauseOnBattery}
                  onChange={(event) => updateSettings({ pauseOnBattery: event.target.checked })}
                />
                Pause on battery
              </label>
              <label className="toggle">
                <input
                  type="checkbox"
                  checked={state.settings.pauseOnActivity}
                  onChange={(event) => updateSettings({ pauseOnActivity: event.target.checked })}
                />
                Pause on user activity
              </label>
              <div className="sim-conditions">
                <p>Demo conditions for this machine</p>
                <label className="toggle">
                  <input
                    type="checkbox"
                    checked={state.runner.onBattery}
                    onChange={(event) => setSimulatedBattery(event.target.checked)}
                  />
                  Simulate: on battery
                </label>
                <label className="toggle">
                  <input
                    type="checkbox"
                    checked={state.runner.userActive}
                    onChange={(event) => setSimulatedActivity(event.target.checked)}
                  />
                  Simulate: user active
                </label>
              </div>
            </div>
          </div>
        ) : (
          <p className="empty">
            Device connected. Choose research above and the runner will pick up a work unit.
          </p>
        )}
      </section>

      <section id="accounting" className="panel">
        <div className="panel-head">
          <div>
            <h2>Transparent Accounting & Payouts</h2>
            <p>Append-only history of verified work. Balances are derived from the ledger.</p>
          </div>
          <div className="btn-row">
            <button
              type="button"
              className="btn ghost"
              onClick={() => exportCruncherLedgerCsv(state.cruncherLedger)}
            >
              Export Ledger (CSV)
            </button>
            <button
              type="button"
              className="btn ghost"
              onClick={() => exportCruncherLedgerJson(state.cruncherLedger)}
            >
              Export Ledger (JSON)
            </button>
          </div>
        </div>

        <div className="account-grid">
          <article className="stat">
            <p className="eyebrow">Available balance</p>
            <strong>{usd(balanceUsd, 4)}</strong>
            <span>Simulated credits · Phase 1 dollar figure</span>
          </article>
          <article className="stat">
            <p className="eyebrow">Batched payout threshold</p>
            <strong>
              {usd(balanceUsd, 4)} / {usd(payoutThresholdUsd)}
            </strong>
            <div className="bar">
              <span style={{ width: `${payoutProgress}%` }} />
            </div>
            <span>Payouts aggregate. The balance never expires silently.</span>
          </article>
          <article className="stat">
            <p className="eyebrow">Electricity floor</p>
            <strong>Pennies per hour</strong>
            <span>
              Mid-range desktop about {usd(ELECTRICITY_FLOOR[1].costPerHourUsd, 3)}/hour at
              typical U.S. power prices. This is a split of the electricity bill, not passive
              income.
            </span>
          </article>
        </div>

        <div className="payout-actions">
          <label className="toggle">
            <input
              type="checkbox"
              checked={state.donateEarnings}
              onChange={(event) => setDonateEarnings(event.target.checked)}
            />
            Donate earnings to this research
          </label>
          {state.donateEarnings ? (
            <button type="button" className="btn primary" onClick={donateBalance} disabled={balanceUsd <= 0}>
              Donate available balance
            </button>
          ) : (
            <button
              type="button"
              className="btn primary"
              onClick={requestPayout}
              disabled={balanceUsd < payoutThresholdUsd}
            >
              Request batched payout
            </button>
          )}
          <p className="fine">
            Platform cut on posted experiments is visible at{' '}
            {Math.round(DEFAULT_PLATFORM_CUT * 100)}% in this pilot. Crunchers receive the
            rest, split between the computing machine and the verifying machine.
          </p>
        </div>

        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th>Unit ID</th>
                <th>Experiment</th>
                <th>Verifier quorum</th>
                <th>Amount</th>
                <th>Timestamp</th>
              </tr>
            </thead>
            <tbody>
              {verifiedRows.map((entry) => (
                <tr key={entry.id}>
                  <td>
                    <code>{entry.unitId ?? '—'}</code>
                  </td>
                  <td>{entry.experimentTitle ?? entry.event.replaceAll('_', ' ')}</td>
                  <td>{entry.quorum ?? entry.note}</td>
                  <td>{usd(entry.amountUsd, 4)}</td>
                  <td>{formatTime(entry.timestamp)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  )
}

function DeviceOnboarding({
  selectedCount,
  os,
  downloaded,
  pairingCode,
  onOs,
  onDownload,
  onPair,
  onConnect,
}: {
  selectedCount: number
  os: DeviceOs | null
  downloaded: boolean
  pairingCode: string | null
  onOs: (os: DeviceOs) => void
  onDownload: () => void
  onPair: () => void
  onConnect: () => void
}) {
  const selectedOs = OS_OPTIONS.find((item) => item.id === os) ?? null

  return (
    <div className="onboarding">
      <p className="onboarding-status">
        No device connected — install the runner app to start earning
      </p>
      <p>
        Choosing a cause only saves the research this device will run. Nothing is computed
        in this browser. The Phase 1 demo below is simulated: no real installer is
        downloaded.
      </p>
      <p className="fine">
        {selectedCount === 0
          ? 'No research queued yet. You can choose causes above before or after connecting.'
          : `${selectedCount} research ${selectedCount === 1 ? 'choice is' : 'choices are'} queued and will start after this device connects.`}
      </p>

      <ol className="onboarding-steps">
        <li>
          <strong>Choose your system</strong>
          <div className="chip-row">
            {OS_OPTIONS.map((option) => (
              <button
                key={option.id}
                type="button"
                className={os === option.id ? 'chip active' : 'chip'}
                onClick={() => onOs(option.id)}
              >
                {option.label}
              </button>
            ))}
          </div>
        </li>
        <li>
          <strong>Download Runner App</strong>
          <p className="fine">
            {selectedOs
              ? `Simulated package: ${selectedOs.file}`
              : 'Select Windows, macOS, or Linux first.'}
          </p>
          <button type="button" className="btn primary" onClick={onDownload} disabled={!os}>
            {downloaded ? 'Runner app downloaded (simulated)' : 'Download Runner App'}
          </button>
        </li>
        <li>
          <strong>Pair / Connect Device</strong>
          <p className="fine">
            Pairing proves this machine belongs to you. The code below is simulated for the
            Phase 1 demo.
          </p>
          {!pairingCode ? (
            <button type="button" className="btn primary" onClick={onPair} disabled={!downloaded}>
              Pair / Connect Device
            </button>
          ) : (
            <div className="pair-box">
              <p>
                Simulated pairing code: <code>{pairingCode}</code>
              </p>
              <button type="button" className="btn primary" onClick={onConnect}>
                Confirm pairing and connect
              </button>
            </div>
          )}
        </li>
      </ol>
    </div>
  )
}

function Meter({
  label,
  value,
  ceiling,
  unit,
}: {
  label: string
  value: number
  ceiling: number
  unit: string
}) {
  const width = ceiling <= 0 ? 0 : Math.min(100, (value / ceiling) * 100)
  return (
    <div className="meter">
      <div className="progress-label">
        <span>{label}</span>
        <span>
          {Math.round(value)}
          {unit} / {ceiling}
          {unit}
        </span>
      </div>
      <div className="bar thin">
        <span style={{ width: `${width}%` }} />
      </div>
    </div>
  )
}
