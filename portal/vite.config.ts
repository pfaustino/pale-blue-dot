import { copyFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import react from '@vitejs/plugin-react'
import { defineConfig, type Plugin } from 'vite'

const portalRoot = dirname(fileURLToPath(import.meta.url))

function pagesBase(): string {
  const raw = process.env.VITE_BASE_PATH?.trim()
  if (!raw || raw === '/') return '/'
  const withLeading = raw.startsWith('/') ? raw : `/${raw}`
  return withLeading.endsWith('/') ? withLeading : `${withLeading}/`
}

function spaGithubPagesFallback(): Plugin {
  return {
    name: 'spa-github-pages-404',
    apply: 'build',
    closeBundle() {
      const dist = resolve(portalRoot, 'dist')
      copyFileSync(resolve(dist, 'index.html'), resolve(dist, '404.html'))
    },
  }
}

// https://vite.dev/config/
export default defineConfig({
  base: pagesBase(),
  plugins: [react(), spaGithubPagesFallback()],
})
