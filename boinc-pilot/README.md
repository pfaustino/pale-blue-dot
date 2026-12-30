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
| `PBD_LEASE_AUDIT_SEC` | `60` | How often the coordinator audits live leases and refreshes the in-memory lease metrics. |
| `PBD_LEASE_AUDIT_MAX_PER_DEVICE` | `2` | Warn when one device holds more than this many active leases at once. |
| `PBD_BUNDLE_REFRESH_SEC` | `60` | How often a release-backed coordinator checks `pilot-latest` for a new bundle. No Railway change is required. |
| `PBD_ADMIN_TOKEN` | empty | Shared secret for the read-only admin dashboard. If unset, `/admin/api/*` returns 503. |

### What the coordinator serves

- `GET /health` — Railway health check. Also reports in-memory `live_leases`, `active_leases_per_device_avg`, and `active_leases_per_device_max` without taking the store lock.
- `GET /boinc-manifest.json` — workload URL, SHA-256, causes, endpoints.
- `GET /workloads/pale-blue-dot-workloads.zip` — runtime bundle.
- `GET /workloads/pale-blue-dot-workloads.zip.sha256` — checksum.
- `POST /api/boinc/register` — `device_id`, `contributor_id`, capabilities, optional `cause_id`.
- `POST /api/boinc/lease` — next unit for `causeId`. Stay-on-cause is strict. Two replicas of one unit go to two different `device_id`s. A device holds at most one live lease; a repeat request returns and renews that lease. The runner must send `bundle_sha256` for the workload bundle it actually loaded.
- `POST /api/boinc/submit` — result hash. An accepted submit releases the lease immediately. Two matching hashes verify the unit. A mismatch opens a third tie-breaker replica. `bundle_sha256` must match the loaded bundle. New runners may also send the result document (`result_gzip_b64`); the coordinator checks that those bytes hash to `result_sha256`. Old runners that send only the hash still work.
- `POST /api/boinc/result` — late upload of a verified result document. Accepted when the bytes hash to `verified_sha256`. Used to backfill units that were verified before result storage existed.
- `POST /api/boinc/results/needed` — given up to 200 `work_unit_ids`, returns verified units that still lack a stored result. Rate-limited so backfill cannot overload the coordinator.
- `GET /results` — public page for researchers to browse and download verified results by cause.
- `GET /api/results/causes` — counts of verified units and stored results per cause and tier.
- `GET /api/results?cause=&tier=&dataset=&limit=&cursor=` — paginated public result metadata. Add `include_result=1` to embed the document.
- `GET /api/results/{work_unit_id}` — one stored result plus license, study title, slice, agreeing-device count, and compute lanes. Device IDs, contributor IDs, and hostnames are omitted.
- `GET /api/results/export?cause=&tier=&format=csv|ndjson` — streaming download. CSV defaults to metadata plus a result link; NDJSON includes the result document. Exports are concurrency- and rate-limited.
- `GET /api/boinc/stats` — active volunteers, verified units, quorum pass rate, per-cause progress, recent verified results, and live-lease metrics (`live_leases`, average and max active leases per device).
- `GET /admin` — read-only admin page. The page asks for `PBD_ADMIN_TOKEN` and keeps it in memory only.
- `GET /admin/api/clients` — paginated device list. Optional filters: `online`, `cause`, `lane`, `page`, `page_size`. Requires `Authorization: Bearer $PBD_ADMIN_TOKEN`.
- `GET /admin/api/clients/{device_id}` — one device, recent results, and quorum history. Same bearer token.
- `GET /admin/api/leases` — live leases grouped by cause, with start and expiry. Optional `cause` filter. Same bearer token.

Verified rows are appended to `/data/verified.jsonl`. Lease state lives in `/data/coordinator.sqlite`. Canonical result documents are stored compressed in the same SQLite database, one copy per verified unit. The Railway volume must have room for that growth: the live pilot currently has about 23,000 verified epilepsy units, and local result files on one volunteer PC are about 0.1 GB for ~13,000 slices. After gzip, expect on the order of a few hundred megabytes once runners backfill, plus replica copies held only until quorum. No Railway volume change is required for the first backfill if the existing volume still has free space; watch `/data` after deploy.

### Admin dashboard

The admin page is for operators who need to see which devices are online and
what work each one currently holds. It is read-only: there are no kick, ban,
requeue, or payout actions.

1. On the Railway coordinator service, add a variable named `PBD_ADMIN_TOKEN`.
   Use a long random value, for example the output of `openssl rand -hex 32`.
2. Redeploy or restart the service so the process picks up the variable.
3. Open `https://<your-coordinator-host>/admin` and enter the same token.
   The public coordinator URL for this pilot is
   `https://coordinator-production-5ed09ed3.up.railway.app/admin`.

If `PBD_ADMIN_TOKEN` is missing, the HTML page still loads, but the admin API
fails closed with 503. A missing or wrong bearer token returns 401. Repeated
failed attempts are rate-limited. Admin responses do not allow cross-origin
reads and are marked `Cache-Control: no-store`.

A device is online when `last_seen` is within 300 seconds, matching
`GET /api/boinc/stats`. The runner does not yet report a version or commit, so
the dashboard shows version as unknown.

On startup the coordinator also drops `idx_replicas_status_expires` if that
index is present and creates the lease-selection indexes. That migration is
idempotent and does not require a manual production step. `GET /health` does
not take the bundle lock or touch SQLite.

When the Railway image cannot pack locally, the coordinator downloads the
`pilot-latest` manifest and zip at startup and then polls that release in the
background. A refresh is adopted only when the zip SHA-256 matches the
manifest and a second manifest read still names the same digest. A partial
republish, checksum mismatch, or download failure leaves the current bundle
in place and retries on the next interval. Manifest, checksum, and zip
responses are served from one snapshot so a client never sees a checksum
that disagrees with the bundle.

Each cause can expose multiple catalog tiers. Tier 1 stays a small packed
pilot slice. Later tiers may include a `records` block; the coordinator then
downloads the public listing at runtime (ChEMBL pages, PhysioNet `RECORDS`,
OpenNeuro S3 keys, NOAA NDBC stdmet indexes, JARVIS JSON) and materializes
work units from those real records. A catalog refresh follows the existing
bundle SHA / generation archive path, so adding a tier does not require a
Windows installer rebuild.

A bundle change starts a new work generation. In-flight leases from the
previous bundle are invalidated, unverified units are archived, and the
catalog is rematerialized from the new `project.json`. Quorum compares
replicas only inside one bundle SHA-256. Verified rows already written to
`verified.jsonl` stay there as history and are not reopened or mixed with
results from the new bundle. Startup reconciles the stored generation with
the loaded bundle the same way a live refresh does. A pre-PR #6 database
with empty bundle SHAs is stamped only when the previous on-disk zip matches
the loaded bundle; otherwise those units are archived and rematerialized.

Lease and submit require the runner to send the SHA-256 of the bundle it
loaded. A mismatch is refused. The already-published PR #5 runner does not
send this field, so the coordinator refuses those requests with a message to
update rather than accepting unverifiable results. The Rust runner re-reads
the coordinator manifest on each tick, reloads the bundle when the SHA-256
changes, and drops leases that the coordinator retired. When a coordinator
is configured, the runner keeps the coordinator bundle if the coordinator is
briefly unavailable; it does not install the GitHub release bundle in that
window, because that release can be a different SHA.

### Local run

```bash
cd boinc-pilot
PBD_DATA_DIR=./data PORT=8080 PBD_ADMIN_TOKEN=local-dev-token python3 -m coordinator
curl -fsS http://127.0.0.1:8080/health
curl -fsS http://127.0.0.1:8080/boinc-manifest.json
# then open http://127.0.0.1:8080/admin and enter local-dev-token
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
