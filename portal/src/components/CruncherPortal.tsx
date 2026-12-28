import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  DEFAULT_PLATFORM_CUT,
  ELECTRICITY_FLOOR,
  cruncherHourUsd,
} from '../economics'
import { exportCruncherLedgerCsv, exportCruncherLedgerJson } from '../exportData'
import { formatElapsed, formatTime, shortDigest, usd } from '../format'
import { CAUSE_OPTIONS, causeIdFor, causeLabelFor } from '../causes'
import { activeCauseName, fetchRunnerStatus, postResearchCause, RUNNER_ORIGIN } from '../runnerSync'
import { THIS_MACHINE } from '../seed'
import { usePortal } from '../usePortal'
import type { Cause, DeviceOs } from '../types'
import { WindowsDownload } from './WindowsDownload'

const OS_OPTIONS: Array<{ id: DeviceOs; label: string }> = [
  { id: 'windows', label: 'Windows' },
  { id: 'macos', label: 'macOS' },
  { id: 'linux', label: 'Linux' },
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
  const [runnerOnline, setRunnerOnline] = useState(false)
  const [runnerCause, setRunnerCause] = useState<string | null>(null)
  const [syncNote, setSyncNote] = useState<string | null>(null)
  const [syncing, setSyncing] = useState(false)

  const refreshRunner = useCallback(async () => {
    const status = await fetchRunnerStatus()
    setRunnerOnline(Boolean(status))
    setRunnerCause(activeCauseName(status))
    return status
  }, [])

  const syncCause = useCallback(
    async (cause: Cause) => {
      const causeId = causeIdFor(cause)
      setSyncing(true)
      const status = await postResearchCause(causeId)
      setSyncing(false)
      if (status) {
        setRunnerOnline(true)
        setRunnerCause(activeCauseName(status) ?? cause)
        setSyncNote(`Synced to local runner: ${cause}`)
        return
      }
      setRunnerOnline(false)
      setRunnerCause(null)
      setSyncNote(
        `Could not reach the local runner. Start or update localhost:4180, or switch ${cause} in the runner header dropdown.`,
      )
    },
    [],
  )

  useEffect(() => {
    const start = window.setTimeout(() => {
      void refreshRunner()
    }, 0)
    const id = window.setInterval(() => {
      void refreshRunner()
    }, 4000)
    return () => {
      window.clearTimeout(start)
      window.clearInterval(id)
    }
  }, [refreshRunner])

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
        <WindowsDownload />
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
            {CAUSE_OPTIONS.map((cause) => (
              <button
                key={cause.id}
                type="button"
                className={causeFilter === cause.label ? 'chip active' : 'chip'}
                onClick={() => {
                  setCauseFilter(cause.label)
                  void syncCause(cause.label)
                }}
              >
                {cause.label}
              </button>
            ))}
          </div>
        </div>

        <div className={runnerOnline ? 'runner-pill online' : 'runner-pill'}>
          {runnerOnline ? (
            <p>
              Local Runner Connected (<code>localhost:4180</code>) · Active:{' '}
              {runnerCause ?? causeLabelFor(null)}
              {' · '}
              <a href={RUNNER_ORIGIN} target="_blank" rel="noopener noreferrer">
                Open runner
              </a>
            </p>
          ) : (
            <p>
              Local Runner Offline. Start <code>runner/start-windows.bat</code> or download the
              latest ZIP.
            </p>
          )}
          <button
            type="button"
            className="btn ghost"
            onClick={() => {
              if (causeFilter !== 'All') void syncCause(causeFilter)
              else void refreshRunner()
            }}
            disabled={syncing}
          >
            Sync
          </button>
        </div>
        {syncNote ? <p className={syncNote.startsWith('Synced') ? 'ok' : 'fine'}>{syncNote}</p> : null}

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
                  onClick={() => {
                    toggleExperiment(experiment.id)
                    if (!selected) void syncCause(experiment.cause)
                  }}
                >
                  {selected
                    ? runnerOnline || state.device.connected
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
                ? `Simulated portal preview${state.device.os ? ` · ${state.device.os}` : ''}${
                    state.device.pairingCode ? ` · pairing ${state.device.pairingCode}` : ''
                  }. This dashboard is not the local runner at http://localhost:4180. Demo clock: units finish faster than a real 10–60 minute run so the loop is visible.`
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
            runnerOnline={runnerOnline}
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
            <p>
              Append-only history of verified work. Balances are derived from the ledger.
              Dollar figures here are simulated credit estimates only — no real payouts yet.
            </p>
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
            <span>Simulated credit estimate · not a real payout</span>
          </article>
          <article className="stat">
            <p className="eyebrow">Batched payout threshold</p>
            <strong>
              {usd(balanceUsd, 4)} / {usd(payoutThresholdUsd)}
            </strong>
            <div className="bar">
              <span style={{ width: `${payoutProgress}%` }} />
            </div>
            <span>Simulated payouts would aggregate. The balance never expires silently.</span>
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
              Request simulated batched payout
            </button>
          )}
          <p className="fine">
            Platform cut on posted experiments is visible at{' '}
            {Math.round(DEFAULT_PLATFORM_CUT * 100)}% in this pilot. People lending a device
            receive the rest, split between the computing machine and the verifying machine.
            These figures are simulated credit estimates only.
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
  runnerOnline,
  os,
  downloaded,
  pairingCode,
  onOs,
  onDownload,
  onPair,
  onConnect,
}: {
  selectedCount: number
  runnerOnline: boolean
  os: DeviceOs | null
  downloaded: boolean
  pairingCode: string | null
  onOs: (os: DeviceOs) => void
  onDownload: () => void
  onPair: () => void
  onConnect: () => void
}) {
  return (
    <div className="onboarding">
      <p className="onboarding-status">
        {runnerOnline
          ? 'Local runner is connected at localhost:4180'
          : 'No device connected — install the runner app to start earning'}
      </p>
      <p>
        {runnerOnline
          ? 'The local runner is already running. You can still download a fresh Windows installer or restart it with the steps below.'
          : 'Choosing a cause only saves the research this device will run. On Windows, download PaleBlueDot-Setup.exe. macOS, Linux, and developers can use the source ZIP. A simulated portal preview is available below if you only want to click through the dashboard.'}
      </p>
      <p className="fine">
        {runnerOnline
          ? 'Cause changes above sync to the local runner. The download steps stay here if you need to install or restart it.'
          : selectedCount === 0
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
          <strong>Download for Windows</strong>
          <div onClick={onDownload}>
            <WindowsDownload compact />
          </div>
          {downloaded ? (
            <p className="fine">Download started. On Windows, run PaleBlueDot-Setup.exe.</p>
          ) : null}
        </li>
        <li>
          <strong>Start the runner and open it</strong>
          {os === 'windows' ? (
            <ul className="launch-steps">
              <li>
                Download <code>PaleBlueDot-Setup.exe</code>.
              </li>
              <li>Run the installer and open the Pale Blue Dot window.</li>
              <li>If Windows SmartScreen appears, choose More info → Run anyway.</li>
              <li>No command line, GitHub account, or separate browser tab is required.</li>
            </ul>
          ) : os === 'macos' || os === 'linux' ? (
            <ul className="launch-steps">
              <li>Unzip the download.</li>
              <li>
                Run <code>cd runner && ./start.sh</code> (requires Node.js 18+, no{' '}
                <code>npm install</code>).
              </li>
              <li>
                Open <code>http://localhost:4180</code>.
              </li>
            </ul>
          ) : (
            <p className="fine">Select Windows, macOS, or Linux to see the launch steps.</p>
          )}
          {os === 'windows' ? null : (
            <a
              className="btn ghost"
              href="http://localhost:4180"
              target="_blank"
              rel="noopener noreferrer"
            >
              Open http://localhost:4180
            </a>
          )}
        </li>
      </ol>

      <div className="sim-preview">
        <strong>Try Simulated Portal Preview</strong>
        <p className="fine">
          Optional. This stays inside the web portal and does not install or start the real
          runner. Use it only to preview the dashboard.
        </p>
        {!pairingCode ? (
          <button type="button" className="btn ghost" onClick={onPair}>
            Try Simulated Portal Preview
          </button>
        ) : (
          <div className="pair-box">
            <p>
              Simulated pairing code: <code>{pairingCode}</code>
            </p>
            <button type="button" className="btn ghost" onClick={onConnect}>
              Confirm simulated pairing and preview
            </button>
          </div>
        )}
      </div>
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
