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

## 5. The one thing to build first

A single script that takes an experiment package and a unit of input, runs it, and returns
a verifiable result. Everything else is plumbing around that loop. If the loop does not
work, no amount of architecture saves it.

## 6. Security posture summary

- Researcher code is untrusted by crunchers, and cruncher returns are untrusted by the
  coordinator. Both directions are stated in code, not in prose.
- Secrets never live on crunchers' machines; a work unit gets only what it needs.
- The operator's admin access to the ledger is audited and logged.
