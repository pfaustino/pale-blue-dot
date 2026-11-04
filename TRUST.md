# Pale Blue Dot — Trust and Verification

If a researcher cannot trust the returns, nothing else matters. If a cruncher cannot trust
the accounting, nobody joins. This page is the answer to both.

## 1. The three things that can go wrong

1. A cruncher returns a wrong result, by accident or on purpose.
2. A cruncher is paid for work that was never done, or is not paid for work that was.
3. A result is right but framed dishonestly to the researcher or to the public.

Each gets a separate defense.

## 2. Result verification

**Redundant execution.** Each work unit is sent to multiple independent machines. Default
for v1 is two. Disagreement triggers a third, then a fourth, then quarantine.

**Determinism.** Experiments must declare whether they are deterministic. Deterministic
work (most simulation sweeps) can be compared exactly. Non-deterministic work (Monte Carlo
with floating point variance) needs an agreement tolerance defined by the researcher, plus
statistical checks over many units rather than a single comparison.

**Sanity checks.** The researcher's own pipeline validates outputs for physical plausibility.
A network that faithfully crunches a broken algorithm is still useless, so bad output is a
researcher-side responsibility too, made visible.

**Spot audits.** A small percentage of units are recomputed by the operator independently,
paid for out of the platform's margin.

## 3. Cruncher-side anti-cheat

- **Silent test units.** Units with known answers are inserted into normal queues. A
  cruncher that fails them is suspended, not banned on the first failure.
- **Timing plausibility.** A result returned in 30 seconds for a one-hour unit was not
  computed. Timings are compared against the reference hardware profile for each experiment.
- **Gaming the duplicate check.** Colluding accounts that always return matching results are
  caught by graph analysis: if a set of accounts only ever validates each other, they are
  treated as one.
- **Randomized work assignment.** A cruncher cannot know in advance which unit it receives
  or who will verify it.
- **Client attestation, lightly.** Minimal: version, hardware signature, and an integrity
  hash of the runner binary. Heavy DRM on volunteers is hostile and fragile; keep it light
  and rely on the above.

## 4. Accounting integrity

- **Append-only ledger.** Every credit and payout is an immutable entry with a reason, a
  timestamp, and a reference to the work unit that caused it.
- **Externally auditable.** A cruncher can export their full history. A researcher can
  export theirs. A neutral party can recompute totals from the ledger.
- **Visible platform margin.** The rate displayed to a researcher and the rate paid to
  crunchers are both public, and the difference is the documented cut. No hidden spread.
- **No negative balances.** The platform never pays work from funds it has not received.

## 5. Data protection

- **Experiment data stays associated with the experiment.** Crunchers receive only what is
  needed to do the work unit, and are bound by the experiment's terms, including
  confidentiality where the researcher requires it.
- **Contact data never leaves the platform.** Crunchers never see researcher email, and
  researchers never see cruncher identity beyond a pseudonymous ID, unless a cruncher opts
  into public attribution.
- **Personal data in inputs is a rejection reason.** Experiments containing identifiable
  personal data without clear lawful basis are refused.

## 6. Dispute handling

A cruncher who believes they were unfairly denied credit files a dispute. Disputes are
resolved against the ledger and the verification record, and the resolution is written back
to both parties. A researcher who believes a result is bad flags the unit; it is re-run.

Both sides need a real appeal path, or the first public dispute becomes the story.

## 7. Failure honesty

Trust is built by publishing what failed. Every quarter: experiments completed, experiments
abandoned, verification failures, rejected research, disputes and their outcomes. A platform
that only reports wins is not trustworthy, it is marketing.
