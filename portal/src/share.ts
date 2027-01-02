import { causeLabelFor } from './causes'

export const PORTAL_URL = 'https://pfaustino.github.io/pale-blue-dot/'
export const INSTALL_PAGE_URL = PORTAL_URL
export const RESEARCHER_PAGE_URL = `${PORTAL_URL}?view=researcher`
export const BADGE_LIGHT_URL = `${PORTAL_URL}badge-lend-light.svg`
export const BADGE_DARK_URL = `${PORTAL_URL}badge-lend-dark.svg`
export const BADGE_ALT = 'Lend My Device & Earn — Pale Blue Dot'

const CAUSE_IDS = new Set([
  'lung-cancer',
  'parkinsons',
  'alzheimers',
  'epilepsy',
  'climate-oceans',
  'antimicrobial-resistance',
  'clean-energy',
  'neglected-diseases',
])

export function readLandingParams(search = window.location.search): {
  refShare: boolean
  causeId: string | null
  causeLabel: string | null
  viewResearcher: boolean
} {
  const params = new URLSearchParams(search)
  const rawCause = (params.get('cause') || '').trim().toLowerCase()
  const causeId = CAUSE_IDS.has(rawCause) ? rawCause : null
  return {
    refShare: params.get('ref') === 'share',
    causeId,
    causeLabel: causeId ? causeLabelFor(causeId) : null,
    viewResearcher: params.get('view') === 'researcher',
  }
}

export function inviteShareUrl(causeId?: string | null): string {
  if (causeId && CAUSE_IDS.has(causeId)) {
    return `${PORTAL_URL}?ref=share&cause=${encodeURIComponent(causeId)}`
  }
  return `${PORTAL_URL}?ref=share`
}

export function inviteShareText(causeLabel?: string | null): string {
  if (causeLabel) {
    return `Your friend is helping with ${causeLabel} research. Lend your device too. Pale Blue Dot lets a home PC or GPU analyze research data in short slices: ${inviteShareUrl()}`
  }
  return `Lend your device to research you care about. Pale Blue Dot lets a home PC or GPU analyze research data in short slices: ${inviteShareUrl()}`
}

export function researcherShareText(): string {
  return `Pale Blue Dot runs research work on volunteers' home PCs and GPUs. A second machine checks each result. If you have compute-heavy research, you can post a job here: ${RESEARCHER_PAGE_URL}`
}

export function xIntentUrl(text: string, url?: string): string {
  const params = new URLSearchParams({ text })
  if (url) params.set('url', url)
  return `https://x.com/intent/post?${params.toString()}`
}

export function mailtoUrl(subject: string, body: string): string {
  return `mailto:?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(body)}`
}

export function badgeHtmlSnippet(variant: 'light' | 'dark' = 'light'): string {
  const src = variant === 'dark' ? BADGE_DARK_URL : BADGE_LIGHT_URL
  return `<a href="${INSTALL_PAGE_URL}"><img src="${src}" alt="${BADGE_ALT}" height="48" /></a>`
}

export function badgeMarkdownSnippet(variant: 'light' | 'dark' = 'light'): string {
  const src = variant === 'dark' ? BADGE_DARK_URL : BADGE_LIGHT_URL
  return `[![${BADGE_ALT}](${src})](${INSTALL_PAGE_URL})`
}

export async function copyText(text: string): Promise<void> {
  if (navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(text)
    return
  }
  const area = document.createElement('textarea')
  area.value = text
  area.setAttribute('readonly', '')
  area.style.position = 'fixed'
  area.style.left = '-9999px'
  document.body.appendChild(area)
  area.select()
  document.execCommand('copy')
  document.body.removeChild(area)
}
