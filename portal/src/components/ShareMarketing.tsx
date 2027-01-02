import { useMemo, useState } from 'react'
import {
  BADGE_ALT,
  INSTALL_PAGE_URL,
  badgeHtmlSnippet,
  badgeMarkdownSnippet,
  copyText,
  inviteShareText,
  inviteShareUrl,
  mailtoUrl,
  readLandingParams,
  researcherShareText,
  xIntentUrl,
} from '../share'

export function FriendBanner() {
  const landing = useMemo(() => readLandingParams(), [])
  if (!landing.refShare && !landing.causeLabel) return null
  const causeBit = landing.causeLabel
    ? `Your friend is helping with ${landing.causeLabel} research.`
    : 'Your friend is helping with research on Pale Blue Dot.'
  return (
    <aside className="friend-banner" role="status">
      <strong>{causeBit}</strong>
      <span>You can lend your device too. Download the Windows app below, or read how it works.</span>
    </aside>
  )
}

export function InviteShare() {
  const landing = useMemo(() => readLandingParams(), [])
  const [status, setStatus] = useState('')
  const url = inviteShareUrl(landing.causeId)
  const text = inviteShareText(landing.causeLabel)

  return (
    <section className="share-block" id="invite">
      <p className="eyebrow">Invite a friend</p>
      <h2>Share Pale Blue Dot</h2>
      <p>
        Send a plain link to the install page. No account is created for the person you
        invite, and this pilot does not pay referral rewards.
      </p>
      <p className="share-preview-text">{text}</p>
      <div className="hero-actions">
        {typeof navigator !== 'undefined' && typeof navigator.share === 'function' ? (
          <button
            type="button"
            className="btn primary"
            onClick={() => {
              void navigator.share({ title: 'Pale Blue Dot', text, url }).then(
                () => setStatus('Shared.'),
                () => setStatus('Share did not finish. You can copy the link instead.'),
              )
            }}
          >
            Share…
          </button>
        ) : null}
        <a className="btn ghost" href={xIntentUrl(text)} target="_blank" rel="noopener noreferrer">
          Post on X
        </a>
        <button
          type="button"
          className="btn ghost"
          onClick={() => {
            void copyText(text).then(
              () => setStatus('Copied.'),
              () => setStatus('Could not copy. Select the text above instead.'),
            )
          }}
        >
          Copy invite
        </button>
      </div>
      {status ? <p className="fine">{status}</p> : null}
    </section>
  )
}

export function TellResearcher() {
  const [status, setStatus] = useState('')
  const text = researcherShareText()
  const mail = mailtoUrl('Research computing with Pale Blue Dot', text)

  return (
    <section className="share-block" id="tell-a-researcher">
      <p className="eyebrow">For labs and scientists</p>
      <h2>Tell a researcher</h2>
      <p>
        If you know a group with compute-heavy work, you can send this note yourself.
        Pale Blue Dot does not collect contacts or send mail for you.
      </p>
      <p className="share-preview-text">{text}</p>
      <div className="hero-actions">
        <button
          type="button"
          className="btn ghost"
          onClick={() => {
            void copyText(text).then(
              () => setStatus('Copied.'),
              () => setStatus('Could not copy. Select the text above instead.'),
            )
          }}
        >
          Copy note
        </button>
        <a className="btn ghost" href={mail}>
          Email this note
        </a>
        <a
          className="btn ghost"
          href={xIntentUrl(text)}
          target="_blank"
          rel="noopener noreferrer"
        >
          Post on X
        </a>
        <a className="btn ghost" href="?view=researcher">
          Open Post a Research Job
        </a>
      </div>
      {status ? <p className="fine">{status}</p> : null}
    </section>
  )
}

export function BadgeEmbed() {
  const [status, setStatus] = useState('')
  const html = badgeHtmlSnippet('light')
  const markdown = badgeMarkdownSnippet('light')
  const htmlDark = badgeHtmlSnippet('dark')
  const markdownDark = badgeMarkdownSnippet('dark')

  async function copySnippet(label: string, value: string) {
    try {
      await copyText(value)
      setStatus(`${label} copied.`)
    } catch {
      setStatus('Could not copy. Select the snippet instead.')
    }
  }

  return (
    <section className="share-block" id="badge">
      <p className="eyebrow">Download badge</p>
      <h2>Lend My Device & Earn — Pale Blue Dot</h2>
      <p>
        Put this badge on a site or README. It links to the install page. Use the light
        badge on a light background and the dark badge on a dark background.
      </p>
      <div className="badge-row">
        <a href={INSTALL_PAGE_URL}>
          <img src={`${import.meta.env.BASE_URL}badge-lend-light.svg`} alt={BADGE_ALT} height={48} />
        </a>
        <a href={INSTALL_PAGE_URL}>
          <img src={`${import.meta.env.BASE_URL}badge-lend-dark.svg`} alt={BADGE_ALT} height={48} />
        </a>
      </div>
      <label className="snippet">
        HTML, light badge
        <textarea readOnly value={html} rows={3} />
      </label>
      <button type="button" className="btn ghost" onClick={() => void copySnippet('HTML snippet', html)}>
        Copy HTML
      </button>
      <label className="snippet">
        Markdown, light badge
        <textarea readOnly value={markdown} rows={2} />
      </label>
      <button type="button" className="btn ghost" onClick={() => void copySnippet('Markdown snippet', markdown)}>
        Copy Markdown
      </button>
      <details className="snippet-more">
        <summary>Dark badge snippets</summary>
        <label className="snippet">
          HTML, dark badge
          <textarea readOnly value={htmlDark} rows={3} />
        </label>
        <label className="snippet">
          Markdown, dark badge
          <textarea readOnly value={markdownDark} rows={2} />
        </label>
      </details>
      {status ? <p className="fine">{status}</p> : null}
    </section>
  )
}
