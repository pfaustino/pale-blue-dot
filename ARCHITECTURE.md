# Pale Blue Dot — Architecture

Design principle: prove the loop before proving the scale. Every component below exists
because Phase 1 (see ROADMAP.md) needs it. Anything that only matters at a million users is
deferred with a note.

## 1. Components

**Coordinator (server)**
- Holds experiments and work unit queues.
- Assigns units to clients, receives results, dispatches duplicates.
- Owns the ledger. Never trusts a client for anything it can verify.
- Built as a small HTTP/JSON service first. A queue can be a database table before it is a
  message broker.

**Runner (client)**
- Runs on the cruncher's machine; downloads a unit, executes the experiment's container
  inside a sandbox, returns the result.
- Reports hardware profile and timing.
- Respects resource ceilings and pause conditions (user activity, battery, schedule).

**Experiment package**
- A container image plus a manifest: inputs, output schema, determinism flag, expected
  runtime, resource needs, verification tolerance.
- Immutable once posted. Changing the algorithm creates a new version.

**Ledger**
- Append-only events: unit assigned, unit returned, unit verified, credit granted, payout
  made, dispute opened, dispute resolved.
- Balances are derived, not stored as mutable numbers.

**Web app**
- Researcher portal: post experiment, see progress, download results, export ledger.
- Cruncher portal: choose research, see earnings, request payout, view work history.

## 2. The sandbox

Non-negotiable, and the hardest part:

- Container isolation with no host filesystem mounts beyond a scratch directory.
- No network access from inside the sandbox by default; results are returned through the
  runner, not from the container.
- Hard CPU, memory, GPU memory, and wall-clock limits enforced by the host, not the
  container's cooperation.
- Kill conditions on thermal or power signals where available.
- A cruncher must always be able to see what is running.

Volunteers are running someone else's code on their own hardware for small change. The
sandbox is the product's promise.

## 3. Data flow for one unit

1. Coordinator assigns unit U to client C, records the assignment.
2. C downloads the experiment package (if not cached) plus unit inputs.
3. C runs the container, captures output, produces a hash and a signed result envelope.
4. C returns the result. Coordinator stores it as **unverified**.
5. Coordinator assigns the same unit to client D.
6. On match, both are credited. On mismatch, a third client is assigned; if two agree, the
   odd one is flagged for reputation review.
7. When all units of an experiment are verified, the researcher's results are assembled.

## 4. What v1 deliberately does not have

- Distributed databases. One relational database is enough for the pilot.
- Custom peer-to-peer transport. HTTPS and a signed envelope are enough.
- Blockchain of any kind. The append-only ledger is a database table with a hash chain at
  most.
- A mobile client.
- Multi-region anything.

## 5. Building on BOINC instead of rebuilding it

BOINC is the twenty-year-old open-source volunteer computing platform behind SETI@home and
Foldit. It is licensed under the LGPL, which means we can build a commercial product on top of
it without opening our own code. Before writing the coordinator and runner from scratch, the
question to answer is: how much of section 1 does BOINC already give us?

**What BOINC provides, and we should not rebuild:**

- *Coordinator / server.* A working project server: work unit generation, scheduling, result
  collection, and credit accounting. We run it; we do not write it.
- *Runner / client.* The BOINC client runs on Windows, macOS, Linux and Android, and already
  honors user-activity pause, battery, thermal and schedule rules. That is the resource-ceiling
  problem in section 1, solved and battle-tested.
- *Verification.* Replication and quorum validation (the duplicate-unit pattern in section 3)
  are first-class features, including the "third client on mismatch" fallback.
- *Experiment submission.* The science gateway layer lets a researcher submit jobs to the
  server programmatically, from a Python script or a web form, without touching server internals.

**What BOINC does not provide, and is genuinely ours to build:**

- *No hosted public API.* There is no service where you POST a job and get results back. Every
  BOINC project runs its own server. So "we'll just call their API" is false: we stand up and
  operate the server, and the science gateway is how researchers reach it.
- *The paying layer.* Escrow, real-dollar pricing, batched payouts, the electricity floor rule
  from ECONOMICS.md, tax and identity paperwork, dispute handling. BOINC knows credits, not money.
- *The researcher portal.* A portal a biologist can use without a sysadmin. BOINC's server admin
  tools assume a volunteer-run project, not a customer.
- *The container sandbox.* BOINC has app-level sandboxing and lets projects ship their own
  containers in newer versions, but the isolation guarantees in section 2 are ours to state and
  enforce. This is the piece that most needs a security review either way.
- *The trust narrative.* Section 6's promises in plain language, and the "see what is running"
  contract with crunchers.

**Preference for the pilot:** do not fork BOINC and do not rewrite it. Run a stock BOINC server
for Phase 1, put our science-gateway submission layer in front of it so researchers never touch
BOINC directly, keep the ledger as our own append-only record that *references* BOINC results
by their hashes, and wrap the whole thing in the researcher portal. The alternate path — our own
minimal HTTP/JSON coordinator — stays as a fallback for a single narrow experiment where
carrying a full BOINC server is more overhead than the experiment is worth.

**Not settled until Phase 0.5.** The preference above is a hypothesis. Stock BOINC does not meet
the sandbox promise in section 2. Its client sandbox and optional containers are real, and they
are not host-enforced CPU, memory, and wall-clock limits, a default of no network from the job,
or a cruncher who can always see what is running. The Phase 0.5 verdict says one of two things:
how those guarantees are enforced on top of a stock server, or why this pilot falls back to our
own runner. Until that page exists, "we will use BOINC" is not a decision.

**Risk to watch:** BOINC's assumptions leak. Its credit system, its volunteer-facing brand and
its "project" vocabulary are all visible to users unless we hide them well. Decide early what a
cruncher sees: "a BOINC project" or "Pale Blue Dot." If it is Pale Blue Dot, the science gateway
and portal have to be complete, not decorative. The sandbox gap above is the larger risk. A
brand leak is embarrassing. A job that can touch the host is the promise broken.

## 6. The one thing to build first

A single script that takes an experiment package and a unit of input, runs it, and returns
a verifiable result. Everything else is plumbing around that loop. If the loop does not
work, no amount of architecture saves it.

## 7. Security posture summary

- Researcher code is untrusted by crunchers, and cruncher returns are untrusted by the
  coordinator. Both directions are stated in code, not in prose.
- Secrets never live on crunchers' machines; a work unit gets only what it needs.
- The operator's admin access to the ledger is audited and logged.
