# Pale Blue Dot coordinator and Phase 0.5 harness

This directory now holds two things:

1. **Phase 1 coordinator** — a small HTTP service for Railway. Volunteer
   runners point `PBD_BOINC_SERVER_URL` at the Railway URL. The service
   leases work units, requires two different devices to return the same
   SHA-256, and appends verified results to a ledger on a volume.
2. **Phase 0.5 stock BOINC harness** — the original server, crunchers, and
   science-gateway script used for `BOINC-VERDICT.md`.

The coordinator is the live multi-volunteer path. It is not a stock BOINC
project server. The Phase 0.5 verdict still stands for scheduling reuse;
this service is the cheap coordination layer for the paper pilot.

## Railway deploy

Target footprint: one small Railway service, about $5/month, plus a volume.

1. Create a Railway service from this repository.
2. Set the service root directory to `boinc-pilot`.
3. Railway will build `boinc-pilot/Dockerfile`. If the root stays at the
   repo root, set `RAILWAY_DOCKERFILE_PATH=boinc-pilot/Dockerfile`.
4. Attach a volume mounted at `/data`.
5. Set the health check path to `/health`.
6. Generate a public domain. After this coordinator is live, the
   pilot-latest runtime manifest advertises that address as `coordinatorUrl`.
   Runners can also override it with `PBD_BOINC_SERVER_URL`.

`railway.json` records the Dockerfile builder and `/health` check for
services that still read config-as-code. On newer Railway projects, set
the same health check in the dashboard.

### Environment variables

| Name | Default | Purpose |
|---|---|---|
| `PORT` | `8080` | Injected by Railway. The process listens on this port. |
| `PBD_DATA_DIR` | `/data` | SQLite database, JSONL ledger, and workload zip. |
| `PBD_UPSTREAM_MANIFEST_URL` | empty | Optional upstream manifest to merge into `GET /boinc-manifest.json`. |
| `PBD_PUBLIC_BASE_URL` | empty | Public URL written into the manifest. If empty, the request Host is used. |
| `PBD_LEASE_TTL_SEC` | `120` | Seconds before an unfinished lease returns to the queue. |

### What the coordinator serves

- `GET /health` — Railway health check.
- `GET /boinc-manifest.json` — workload URL, SHA-256, causes, endpoints.
- `GET /workloads/pale-blue-dot-workloads.zip` — runtime bundle.
- `GET /workloads/pale-blue-dot-workloads.zip.sha256` — checksum.
- `POST /api/boinc/register` — `device_id`, `contributor_id`, capabilities, optional `cause_id`.
- `POST /api/boinc/lease` — next unit for `causeId`. Stay-on-cause is strict. Two replicas of one unit go to two different `device_id`s.
- `POST /api/boinc/submit` — result hash. Two matching hashes verify the unit. A mismatch opens a third tie-breaker replica.
- `GET /api/boinc/stats` — active volunteers, verified units, quorum pass rate, per-cause progress, recent verified results.

Verified rows are appended to `/data/verified.jsonl`. Lease state lives in `/data/coordinator.sqlite`.

### Local run

```bash
cd boinc-pilot
PBD_DATA_DIR=./data PORT=8080 python3 -m coordinator
curl -fsS http://127.0.0.1:8080/health
curl -fsS http://127.0.0.1:8080/boinc-manifest.json
```

Docker:

```bash
docker build -t pbd-coordinator ./boinc-pilot
docker run --rm -p 8080:8080 -v pbd-data:/data -e PORT=8080 pbd-coordinator
# or from the repository root:
# docker build -t pbd-coordinator -f boinc-pilot/Dockerfile .
```

## Phase 0.5 stock BOINC harness

The sections below are the original harness. They still stand a stock
BOINC server up and push one replicated unit through the science-gateway
RPCs.

### What you get

- A BOINC server built from `server_release/1.6/1.6.3`, plus MariaDB.
- Two optional cruncher containers so a work unit can reach `min_quorum = 2`.
- A hash-sweep experiment: same input, same SHA-256 digest, every time.
- `gateway/submit_and_verify.py`, which talks only to public project HTTP endpoints.

### Requirements

- Linux host with Docker Engine and Docker Compose v2
- About 4 GB RAM and 10 GB disk for the image build

Default project URL inside the compose network:

```
http://boinc.local/pbd/
```

### Spin up

```bash
docker compose up -d --build mariadb boinc-server
docker compose --profile smoke up -d --build cruncher-a cruncher-b
docker compose --profile smoke run --rm gateway
```

One-shot:

```bash
./scripts/smoke.sh
```

### Local checks

```bash
./scripts/lint.sh
./scripts/test.sh
```

### Tear down

```bash
./scripts/down.sh
```
