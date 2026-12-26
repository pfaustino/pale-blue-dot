# Pale Blue Dot Runner + Local Pilot Coordinator

This folder is a self-contained Phase 1 pilot: one machine runs a real scientific
work unit, a local coordinator duplicate-verifies the SHA-256 hash, and an
append-only ledger records every assignment, return, verification, and simulated
credit.

It does not replace the BOINC decision in `ARCHITECTURE.md`. It is the fallback
path that document already names: a small HTTP/JSON coordinator and our own
runner, with the sandbox rules in section 2.

## One-step launch

Install [Node.js 18 or newer](https://nodejs.org) if it is not already on the machine.

**Windows:** double-click `start-windows.bat`

**macOS / Linux:**

```bash
cd runner
chmod +x start.sh
./start.sh
```

The dashboard opens at [http://localhost:4180](http://localhost:4180).

No `npm install` is required. The runner uses only the Node.js standard library.

## What you should see

1. Hardware profile for this computer (OS, CPU, cores, RAM).
2. GPU model, VRAM, live utilization and temperature when the machine exposes them.
3. Compute Lane: **Auto (GPU preferred)**, **GPU Only**, or **CPU Only**.
4. Sandbox mode:
   - **Docker `--network=none`** when Docker is installed and running.
   - **Local Process Mode (install Docker for full container isolation)** otherwise.
5. A live 2D heat-diffusion parameter sweep. Auto uses a GPU lane when one is
   available: Docker GPU (`docker-gpu`) or the dashboard WebGPU shader (`webgpu`).
   Chrome or Edge on Windows can light up the GPU with no CUDA toolkit.
6. Instant **Pause** / **Resume**. Pause freezes the worker immediately.
7. **Queue +3 Units** adds more work at any time. **Continuous Mode** is on by
   default and queues a fresh unit whenever the current queue drains.
8. After the first pass, the same unit is recomputed. Matching hashes mark it
   `verified` and grant simulated Phase 1 credits with a dollar equivalent.
9. The append-only ledger, with CSV and JSON export.

## Sandbox

Primary mode follows `ARCHITECTURE.md` §2:

- `--network=none`
- `--read-only`
- `--cpus`, `--memory`, `--pids-limit`
- wall-clock timeout
- a single ephemeral scratch mount for input and output

The container cannot reach the network. Results come back through the runner.

If Docker is missing, the same workload still runs as a bounded child process so
you can watch real crunching, pause/resume, and hash verification immediately.

## GPU lanes

- `docker-gpu`: `docker run --gpus all --network=none --read-only` with memory
  and PID limits, when NVIDIA container passthrough works.
- `webgpu`: a WGSL compute shader in the dashboard. The page fetches
  `/api/work-units/...`, runs the same integer heat stencil on the GPU, and
  posts the result plus SHA-256 back to the coordinator.
- `docker-cpu` / `local-cpu`: the original CPU runner.

GPU and CPU lanes use the same fixed-point milli-unit update, so duplicate
verification can compare a GPU result with a CPU reference hash.

## Workload duration

Default demo units target roughly 10–20 seconds. Override with:

```bash
PBD_PRESET=demo    # default, ~10-20s
PBD_PRESET=medium  # longer slice
PBD_PRESET=long    # up to about an hour, depending on the CPU
PBD_QUEUE=3        # number of units
```

On Windows, set those variables before launching, for example:

```bat
set PBD_PRESET=medium
start-windows.bat
```

## Tests

```bash
cd runner
npm test
```

The tests start the coordinator, run a real unit, check the duplicate hash,
validate the ledger chain, and confirm pause/resume freezes progress.

## Ledger and credits

The ledger is JSONL with a SHA-256 hash chain. Balances are derived from
`credit_granted` events. Phase 1 credits are simulated: `$0.20` posted per
compute-hour, 85% to the cruncher, with a real dollar figure shown beside the
credits. Export from the dashboard or:

- `http://localhost:4180/api/export.csv`
- `http://localhost:4180/api/export.json`

Runtime state lives in `runner/data/` and is not committed.
