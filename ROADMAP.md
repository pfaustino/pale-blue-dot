# Pale Blue Dot — Roadmap

Rules for this roadmap: every phase has a single question it answers, a concrete artifact,
and a cost in dollars and weeks. A phase that cannot be started this month is not on this
page.

## Phase 0 — The one-pager (this week)

**Question:** does one real researcher want this?

- A single page describing the deal: what they post, what they pay, what they get, who
  verifies, who owns results.
- Target ten researchers. One yes is a start. Ten nos, written down, is also a result.

**Artifact:** `PILOT-OFFER.md` and a list of ten names.

## Phase 0.5 — The BOINC decision (one week, near zero cost)

**Question:** does a stock BOINC server give us the pilot loop, so we write the paying layer
instead of the plumbing?

- Stand up one stock BOINC server on a cheap VM and push one trivial experiment through it end
  to end. See ARCHITECTURE.md section 5 for the build-on-BOINC preference.
- Prove the science-gateway path: submit a job programmatically from a script and get a verified
  result back, without touching server internals.
- Write down what BOINC does not give us: the paying layer, the researcher portal, the container
  sandbox guarantees, the plain-language trust story. That list becomes Phase 1's real work.
- Answer the sandbox gap in writing. Section 2 of ARCHITECTURE.md requires host-enforced
  limits, no network from the job, and a cruncher who can see what is running. The verdict
  either says how we enforce that on top of BOINC, or it records the fallback to our own runner.
- Decide the brand question: does a cruncher see "a BOINC project" or "Pale Blue Dot"?
- If BOINC's server overhead outweighs a single narrow experiment, fall back to our own minimal
  HTTP/JSON coordinator for Phase 1 and note why in writing.

**Artifact:** a one-page verdict — reuse BOINC or not, what it cost in setup hours, how the
sandbox gap is closed or explicitly deferred, and the exact list of pieces we still build
ourselves. Reuse without a sandbox answer is not a verdict.

## Phase 1 — The paper pilot (4-8 weeks, under $1,000)

**Question:** can a stranger's machine return a verified result we can hand to a researcher?

- A small open-source experiment with known reference results, or a participating lab's
  real one.
- A minimal runner: download unit, run in a sandbox, return result, check hash.
- Duplicate verification on every unit.
- Crunchers: twenty people recruited by hand, starting with the garage crew.
- Payment: simulated credits, with a real dollar figure attached and reported.

**Artifact:** one experiment fully crunched, verified, and reported with a provenance
record. If this works, the idea is proven. If it does not, the failure is specific and
cheap.

## Phase 2 — The paid pilot (3 months, $5,000-15,000 budget)

**Question:** will a research group actually put money in escrow?

- Ledger with escrow, escrowed funds, and batched payouts.
- One researcher paying real money for one experiment.
- Cruncher payout, including the electricity floor rule from ECONOMICS.md.
- Donation-to-research option for crunchers who do not want a payout.

**Artifact:** the first real payout to a real person, and the first receipt from a
researcher. This is the moment the project exists or does not.

## Phase 3 — Community (6 months)

**Question:** do people come back on their own?

- Choose-your-research interface by field and by cause.
- Teams and family attribution.
- Public experiment pages showing progress and outcomes.
- Verification moved to sampled with auditing, funded from the margin.

## Phase 4 — Scale

**Question:** does the model hold with many researchers and many machines?

- Mobile client.
- Institutional onboarding.
- Published results feed, including failures.
- Only now does the "billions of people" version get discussed.

## What is deliberately not planned

- Anything involving tokens, coins, or speculation.
- Anything requiring a large venture round before Phase 2 proves itself.
- The full original vision, until one researcher has paid one bill.

## The recurring checkpoint

At the end of every phase: does another researcher exist? If the number of paying
researchers is not growing, nothing else on this roadmap matters.
