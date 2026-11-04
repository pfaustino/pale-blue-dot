# Pale Blue Dot — Specification

## 1. What this document is

This is the behavioral spec: what the system does, who is in it, and what each part is
responsible for. It does not describe the money (see ECONOMICS.md), the verification
scheme in detail (see TRUST.md), or the software layout (see ARCHITECTURE.md).

## 2. Actors

- **Researcher** — a lab, university, company, or independent scientist with an experiment
  and a budget. Posts work, pays for it, receives results.
- **Cruncher** — a person with a computer, phone, or console that donates or rents out
  idle compute. Chooses which research they run.
- **Verifier** — another cruncher whose machine recomputes a work unit independently.
  Verification is not a separate job title; it is a role every cruncher can be assigned.
- **Operator** — whoever runs the platform itself. Does not crunch, does not own results.
- **Moderator** — reviews and rejects research that is unsafe, fraudulent, or out of policy.

## 3. Core objects

- **Project** — a researcher's account and the umbrella for their experiments.
- **Experiment** — one scientific question. Has a title, a plain-language description, a
  field of study (cancer, protein folding, climate, cryptography, etc.), and a policy status.
- **Work Unit** — a slice of an experiment small enough to finish in a bounded time
  (target: 10 minutes to 1 hour of compute on a mid-range machine).
- **Result** — the output a cruncher returns for a work unit. Not trusted until verified.
- **Credit** — the platform's internal unit of accounting for work performed.
- **Payout** — money owed to a cruncher for verified work.

## 4. The core loop

1. Researcher defines an experiment and uploads an algorithm plus input data.
2. The platform splits the input into work units.
3. A cruncher's client requests a work unit for an experiment it has selected.
4. The client runs the algorithm in a sandbox, produces a result, and returns it.
5. A second machine recomputes the same unit. If the results agree, both are credited.
   If they disagree, the unit is quarantined and re-run by additional machines.
6. The researcher's results are assembled and made available.
7. The cruncher is credited (and, where money is flowing, paid).

## 5. Cruncher-facing requirements

- **Choose your research.** A cruncher selects areas, not companies alone: "lung cancer,"
  "Alzheimer's," "ocean modeling." This is a defining feature, not a filter.
- **Pause instantly.** Crunching stops when the machine is in use, on battery, or on
  request. This must be reliable to the second; it is why people keep the app installed.
- **Bounded resource use.** Configurable CPU, GPU, memory, disk, and network ceilings.
- **Visible accounting.** Every work unit, every credit, every payout is visible and
  exportable. No dark ledger.
- **Portable credits.** Credits survive across machines, and a machine's contribution is
  attributable to a family or team, not only to a person.

## 6. Researcher-facing requirements

- **Escrow before work.** A researcher cannot post work the platform is not able to pay for.
- **Plain-language pitch.** Every experiment carries a description a nonscientist can read
  and a one-line answer to "what would a win look like?"
- **Result provenance.** Each result comes with a record of which machines returned it and
  how it was verified.
- **Publication honesty.** No promise that participating in an experiment produces a paper,
  a product, or a cure. The platform reports outcomes, including failures.

## 7. What the platform explicitly does not do

- It does not do the science. It moves compute and settles payment.
- It does not claim ownership of results. Results belong to the researcher who posted them,
  under the terms displayed at posting time.
- It does not accept work whose purpose is mass surveillance, credential cracking for
  unauthorized access, or any use that harms people.
- It does not silently take a cut that crunchers cannot see.

## 8. Policy on contentious research

Work is reviewed before it appears. Research that crosses into active production of harmful
agents, illegal surveillance, or attacks on systems is rejected. Research on pathogens,
weapons-relevant physics, or adversarial software requires explicit operator sign-off and,
where applicable, the researcher's institutional review documentation. The policy is
published, and rejections are logged.

## 9. Out of scope for v1

- Mobile clients (planned, not first).
- Corporate fleet tools.
- Reputation economies that gate access to work.
- Anything requiring a token, coin, or speculative market.

## 10. Definition of done for the first release

A single researcher can post one experiment, a small set of crunchers can run it, results
are verified, and each cruncher can see exactly what they earned and why.
