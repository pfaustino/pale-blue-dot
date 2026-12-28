# Pale Blue Dot — Lend My Device & Post a Research Job

A lightweight, clickable prototype of the Pale Blue Dot web app: choose research, watch a sandboxed runner, read an append-only ledger, post an experiment, fund escrow, and inspect provenance.

This is **simulated Phase 1 paper-pilot data**. Credits carry a dollar figure so the accounting can be read. No real money moves. There is no token, coin, or speculative market.

Labels, rates, and rules follow the design docs in the repository root: `SPEC.md`, `ARCHITECTURE.md`, `ECONOMICS.md`, `TRUST.md`, and `PILOT-OFFER.md`.

## Run locally

```bash
cd portal
npm install
npm run dev
```

Then open the URL Vite prints (usually `http://localhost:5173`).

```bash
npm run build
npm run lint
```

Local builds default to `/`. GitHub Pages is published at
`https://pfaustino.github.io/pale-blue-dot/` by `.github/workflows/deploy-pages.yml`,
which sets `VITE_BASE_PATH=/pale-blue-dot/`. Windows visitors can download
`PaleBlueDot-Setup.exe` from the public `pilot-latest` release with no GitHub sign-in.

## What you can try

1. **How it works** — the two-sided marketplace, the verification loop, and the electricity floor.
2. **Lend My Device & Earn** — toggle experiments by cause, pause or resume the runner, change CPU/GPU/memory ceilings, export the ledger as CSV or JSON, and donate earnings to the research.
3. **Post a Research Job** — fill the form, read the upfront escrow calculator (compute hours × rate, 2× duplicate verification tax, visible 10–20% platform cut), fund simulated escrow, and submit. The new experiment appears on the job dashboard and in the Lend My Device catalog. Open a provenance record and export it.

Use the role switcher in the top nav to move between Lend My Device & Earn and Post a Research Job. Interactions persist in `localStorage`. **Reset demo data** in the footer restores the seed pilot.

## Honest numbers used here

- Posted rates sit in the researcher window of about **$0.10–$0.30 per compute-hour**.
- Verification for v1 is **100% duplication** (2× tax).
- The platform cut is **visible and adjustable from 10–20%** (pilot default 15%). People lending a device receive the rest, split between the computing machine and the verifying machine.
- Electricity floor examples use **$0.17/kWh**: gaming desktop ~$0.06/hour, mid-range desktop ~$0.043/hour, laptop ~$0.005/hour.
- Payouts are **batched** (prototype threshold **$5.00**). Donation-to-research stays available.

The runner’s progress clock is compressed so a work unit finishes in under a minute. A real unit targets **10–60 minutes**.
