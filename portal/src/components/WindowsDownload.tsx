import { RELEASES_URL, SOURCE_ZIP_URL, WINDOWS_SETUP_URL } from '../downloads'

export function WindowsDownload({ compact = false }: { compact?: boolean }) {
  return (
    <div className={compact ? 'windows-download compact' : 'windows-download'}>
      <a
        className="btn primary"
        href={WINDOWS_SETUP_URL}
        target="_blank"
        rel="noopener noreferrer"
      >
        Download for Windows (.exe)
      </a>
      <p className="fine">
        Standalone single-window Windows app (<code>PaleBlueDot-Setup.exe</code>) with Node.js
        bundled — no command line, GitHub account, or separate browser tab required.
      </p>
      <p className="fine">
        If Windows SmartScreen says the app is unrecognized, choose More info → Run anyway.
      </p>
      <p className="secondary-download">
        <a href={SOURCE_ZIP_URL} target="_blank" rel="noopener noreferrer">
          Manual source ZIP
        </a>
        {' / '}
        <a href={RELEASES_URL} target="_blank" rel="noopener noreferrer">
          Releases
        </a>
        <span> for macOS, Linux, or developers.</span>
      </p>
    </div>
  )
}
