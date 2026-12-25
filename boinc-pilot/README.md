# Phase 0.5 BOINC pilot harness

This directory stands up one stock BOINC server, runs a trivial deterministic
experiment through it, and retrieves a verified result through BOINC's
science-gateway RPCs. It is the artifact ROADMAP.md Phase 0.5 asks for.

The verdict that uses this harness is [`../BOINC-VERDICT.md`](../BOINC-VERDICT.md).

## What you get

- A BOINC server built from `server_release/1.6/1.6.3`, plus MariaDB.
- Two optional cruncher containers so a work unit can reach `min_quorum = 2`.
- A hash-sweep experiment: same input, same SHA-256 digest, every time.
- A container image of that same computation, plus a local `sandbox-run.sh`
  that applies the host-enforced flags stock `docker_wrapper` does not.
- `gateway/submit_and_verify.py`, which talks only to public project HTTP
  endpoints. It does not open the database or run server binaries.

The widely cited `boinc-server-docker` images last moved in 2019 and ship a
1.2-era server. This harness builds the current server release instead.

## Requirements

- Linux host with Docker Engine and Docker Compose v2
- About 4 GB RAM and 10 GB disk for the image build
- Outbound network on first build (clone BOINC, pull base images)

Default project URL **inside** the compose network:

```
http://boinc.local/pbd/
```

Host port `8080` is mapped for inspection. BOINC clients must use the URL
the server was created with, and that hostname must contain a dot, so the
project URL is `http://boinc.local/pbd/`. The smoke test runs the gateway
on the compose network rather than through `localhost:8080`.

Pilot credentials (local only, not for a public server):

| Role | Email | Password |
|---|---|---|
| Submitter | `submitter@palebluedot.local` | `pilot-submitter` |
| Cruncher | `cruncher@palebluedot.local` | `pilot-cruncher` |

## Spin up

From this directory:

```bash
cp .env.example .env   # optional
docker compose up -d --build mariadb boinc-server
```

The first build compiles BOINC from source and takes several minutes.
Wait until the project page answers:

```bash
docker compose exec boinc-server curl -fsS http://127.0.0.1/pbd/ | head
```

Start two crunchers (needed for quorum 2):

```bash
docker compose --profile smoke up -d --build cruncher-a cruncher-b
```

## Submit a test job and verify quorum

```bash
docker compose --profile smoke run --rm gateway
```

On success the script prints JSON that includes `match: true`, the
canonical digest, `result_sha256`, and the quorum fields BOINC returned.

One-shot smoke test, including build:

```bash
./scripts/smoke.sh
```

## Local checks that do not need the server

```bash
./scripts/lint.sh
./scripts/test.sh
python3 experiment/hash_sweep.py --in experiment/sample-input.txt --out /tmp/pbd-out
cat /tmp/pbd-out
```

Container sandbox demonstration (needs Docker):

```bash
./experiment/container/sandbox-run.sh experiment/sample-input.txt
```

## Tear down

```bash
docker compose --profile smoke down -v
# or
./scripts/down.sh
```

## What this harness does not do

- It does not hide BOINC's project pages or Manager vocabulary.
- It does not enforce the ARCHITECTURE.md section 2 sandbox on volunteer
  hosts. The live loop uses BOINC's wrapper and a Python app so two stock
  clients can finish a replicated unit. The sandbox design is in the verdict.
- It is not the paying layer, the ledger, or the researcher portal.
