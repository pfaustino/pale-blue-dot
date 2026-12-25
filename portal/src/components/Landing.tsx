import { ELECTRICITY_FLOOR, ELECTRICITY_USD_PER_KWH } from '../economics'
import { usd } from '../format'
import { usePortal } from '../usePortal'

export function Landing() {
  const { setView, setRole } = usePortal()

  return (
    <div className="page landing">
      <section className="hero">
        <p className="eyebrow">A marketplace for research compute</p>
        <h1>Point a machine at the work you care about. See every unit, every credit, every reason.</h1>
        <p className="lede">
          Pale Blue Dot connects research groups with the idle computers of ordinary people.
          A lab posts an experiment. A cruncher chooses a cause. Each machine runs a bounded
          work unit, a second machine recomputes it, and verified work is written to an
          append-only ledger. Payouts, when they flow, are a split of the electricity bill —
          pennies per hour, not an income.
        </p>
        <div className="hero-actions">
          <button
            type="button"
            className="btn primary"
            onClick={() => {
              setRole('cruncher')
              setView('cruncher')
            }}
          >
            Open the Cruncher Portal
          </button>
          <button
            type="button"
            className="btn ghost"
            onClick={() => {
              setRole('researcher')
              setView('researcher')
            }}
          >
            Open the Researcher Portal
          </button>
        </div>
        <p className="demo-note">
          This prototype uses simulated Phase 1 paper-pilot data. Credits carry a dollar
          figure so the accounting can be read; no real money moves.
        </p>
      </section>

      <section className="split-cards">
        <article className="card">
          <p className="eyebrow">Cruncher</p>
          <h2>Choose your research</h2>
          <p>
            Select work by cause — lung cancer, Alzheimer’s, ocean modeling — not by a
            company name. Pause instantly. Set CPU, GPU, and memory ceilings. Export the
            ledger.
          </p>
        </article>
        <article className="card">
          <p className="eyebrow">Researcher</p>
          <h2>Post an experiment</h2>
          <p>
            Fund escrow first. Publish a plain-language pitch and what a win looks like.
            Watch units queue, run, verify 2/2, or quarantine on mismatch. Download
            provenance.
          </p>
        </article>
      </section>

      <section className="loop">
        <h2>The loop</h2>
        <ol>
          <li>
            <strong>Escrow before work.</strong> A researcher cannot post a job the platform
            cannot pay for.
          </li>
          <li>
            <strong>A bounded unit.</strong> Ten minutes to an hour on a mid-range machine,
            inside a sandbox with no network and scratch-only disk.
          </li>
          <li>
            <strong>Duplicate verification.</strong> A second machine recomputes the same
            unit. Agreement credits both. Disagreement quarantines the unit and it is re-run.
          </li>
          <li>
            <strong>Visible accounting.</strong> Every assignment, credit, donation, and
            payout is an append-only row. Totals are derived from the ledger.
          </li>
        </ol>
      </section>

      <section className="honest">
        <h2>The economics, honestly</h2>
        <p>
          At about {usd(ELECTRICITY_USD_PER_KWH)} per kWh, the floor is the power bill.
          Researchers pay roughly $0.10 to $0.30 per compute-hour. Duplicate verification
          doubles the compute. The platform keeps a visible 10–20% cut. Anyone marketing
          this as passive income is lying.
        </p>
        <table>
          <thead>
            <tr>
              <th>Machine</th>
              <th>Draw</th>
              <th>Cost per hour</th>
              <th>Cost per 100 hours</th>
            </tr>
          </thead>
          <tbody>
            {ELECTRICITY_FLOOR.map((row) => (
              <tr key={row.machine}>
                <td>{row.machine}</td>
                <td>{row.drawW} W</td>
                <td>{usd(row.costPerHourUsd, 3)}</td>
                <td>{usd(row.costPer100HoursUsd)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>

      <section className="promise">
        <h2>The sandbox is the promise</h2>
        <p>
          Volunteers run someone else’s code on their own hardware for small change. The
          job sees no host files beyond a scratch directory, no network by default, and
          hard CPU, memory, and wall-clock limits enforced by the host. A cruncher can
          always see what is running.
        </p>
        <p className="closing">
          The name comes from the Voyager 1 photograph: a pale blue dot, every person who
          ever lived, contained in a single pixel of light. Everything that has ever been
          done was done by people on that dot, pooling what little each of them had.
        </p>
      </section>
    </div>
  )
}
