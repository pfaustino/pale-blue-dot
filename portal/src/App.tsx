import { CruncherPortal } from './components/CruncherPortal'
import { Landing } from './components/Landing'
import { Nav } from './components/Nav'
import { PilotNotice } from './components/PilotNotice'
import { ResearcherPortal } from './components/ResearcherPortal'
import { usePortal } from './usePortal'

export default function App() {
  const { state, resetDemo } = usePortal()

  return (
    <div className="app">
      <Nav />
      <PilotNotice />
      <main>
        {state.view === 'landing' && <Landing />}
        {state.view === 'cruncher' && <CruncherPortal />}
        {state.view === 'researcher' && <ResearcherPortal />}
      </main>
      <footer className="footer">
        <p>
          Pale Blue Dot · Simulated Phase 1 paper pilot · Token-free · Append-only ledger ·
          No hidden spread
        </p>
        <button type="button" className="text-btn" onClick={resetDemo}>
          Reset demo data
        </button>
      </footer>
    </div>
  )
}
