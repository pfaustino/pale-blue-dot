import { usePortal } from '../usePortal'
import type { View } from '../types'

const LINKS: Array<{ view: View; label: string }> = [
  { view: 'landing', label: 'How it works' },
  { view: 'cruncher', label: 'Lend My Device & Earn' },
  { view: 'researcher', label: 'Post a Research Job' },
]

export function Nav() {
  const { state, setView, setRole } = usePortal()

  return (
    <header className="nav">
      <div className="nav-inner">
        <button className="brand" type="button" onClick={() => setView('landing')}>
          <span className="brand-dot" aria-hidden="true" />
          <span>
            <strong>Pale Blue Dot</strong>
            <em>Lend a device · post a job</em>
          </span>
        </button>

        <nav className="nav-links" aria-label="Primary">
          {LINKS.map((link) => (
            <button
              key={link.view}
              type="button"
              className={state.view === link.view ? 'nav-link active' : 'nav-link'}
              onClick={() => {
                setView(link.view)
                if (link.view === 'cruncher') setRole('cruncher')
                if (link.view === 'researcher') setRole('researcher')
              }}
            >
              {link.label}
            </button>
          ))}
        </nav>

        <div className="nav-tools">
          <span className="pilot-badge">Simulated Phase 1 Pilot</span>
          <div className="role-switch" role="group" aria-label="Role">
            <button
              type="button"
              className={state.role === 'cruncher' ? 'active' : ''}
              onClick={() => setRole('cruncher')}
            >
              Lend My Device & Earn
            </button>
            <button
              type="button"
              className={state.role === 'researcher' ? 'active' : ''}
              onClick={() => setRole('researcher')}
            >
              Post a Research Job
            </button>
          </div>
        </div>
      </div>
    </header>
  )
}
