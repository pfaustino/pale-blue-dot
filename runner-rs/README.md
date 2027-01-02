# Pale Blue Dot native runner (`pale-blue-dot-rs`)

Rust port of the Pale Blue Dot runner shell and Universal Loader compute layer.
The Node `runner/` tree is unchanged. Research causes, catalog tiers, datasets,
and `.wgsl` shaders stay on the BOINC server / release side and are fetched and
SHA-256-verified at runtime into the local data cache. Nothing scientific is
compiled into this binary.

New catalog tiers are added in `boinc-server/catalog.js` and packed into
`project.json` by `boinc-server/pack.js`. Pilot tiers can ship slice lists in
the workload bundle. The Neglected Tropical Diseases sample is a CPU AutoDock
Vina lane: the runner downloads the official Vina binary at runtime and reads
prepared PDBQT inputs from the workload bundle. See `DOCKING-SAMPLE.md`. Larger tiers publish a `records` spec (PhysioNet,
OpenNeuro, ChEMBL, NOAA NDBC, JARVIS) and the coordinator or runner downloads
those listings at runtime. Publishing a new `pilot-latest` bundle is enough;
the Windows installer does not need a rebuild and must not contain datasets,
workloads, or shaders.

## Build

```bash
cd runner-rs
cargo test
cargo build --release
```

The release binary is `runner-rs/target/release/pale-blue-dot-rs` (`pale-blue-dot-rs.exe` on Windows).

## Windows

From a checkout of this repository:

```bat
cd runner-rs
cargo build --release
target\release\pale-blue-dot-rs.exe bench
target\release\pale-blue-dot-rs.exe run --port 4180
```

`bench` and `run` print the selected adapter, for example
`GPU: NVIDIA GeForce RTX 4070 SUPER (Dx12)`. On Windows the loader prefers a
discrete D3D12 adapter and falls back to Vulkan if D3D12 is unavailable.
Linux prefers Vulkan; macOS uses Metal.

`bench` runs a head-to-head multi-threaded Rust CPU vs persistent `wgpu` GPU
comparison with bit-exact SHA-256 parity checks and prints `speedup`
(`cpu_ms / gpu_ms`) for every workload. Lung Cancer batches include 1, 4, 32,
and 121 ligands. Live mode fetches ChEMBL pages and PubChem 3D SDFs; set
`PBD_OFFLINE=1` only when the local fixtures are enough for a smaller run.

`run` starts continuous mode, honors the stay-on-cause rule, takes a
single-instance lockfile, appends the JSONL ledger, refreshes the BOINC
manifest/bundle, and serves the Pale Blue Dot dashboard UI plus API on port 4180.
Each tick re-reads the coordinator manifest and reloads the workload bundle when
its SHA-256 changes, so a newly published release is not computed with stale
shaders or catalog slices. Lease and submit send that loaded bundle SHA-256.
If the coordinator is configured but briefly unreachable, the runner keeps the
cached coordinator bundle instead of switching to the GitHub release:

- `GET /api/status` — dashboard snapshot. Includes live verified-slice pace
  and the last device-test result. `units` and `ledger` are capped;

  `unitsTotal` / `ledgerLength` report the full history. Slice maps still
  include per-slice status for the current tier.
- `GET /api/units?offset=0&limit=50` — paged unit history
- `GET /api/ledger` — full append-only ledger
- `POST /api/research-cause`
- `POST /api/device-benchmark/start` — run the click-only device test
- `POST /api/device-benchmark/cancel` — cancel a running device test

Open [http://localhost:4180](http://localhost:4180) for the dashboard.

Useful environment variables match the Node runner: `PBD_DATA_DIR`,
`PBD_OFFLINE`, `PBD_BOINC_SERVER_URL`, `PBD_BOINC_MANIFEST_URL`,
`PBD_RESEARCH_CAUSE`, `PBD_COMPUTE_LANE`, `PBD_FIXTURE_DIR`.

## Power and comfort

The dashboard hero shows whether this device is lending, which cause and
slice it is on, and how close that cause is to finished. Power and comfort
settings live under **Details** and are stored in `state.json`. Defaults:

- Keep this computer awake while work is running, when plugged in: **on**.
  Windows uses a system wake request and does **not** keep the display on.
  The wake lock is released when lending is paused, when the runner is idle
  with no work, and when the app exits.
- Also keep awake on battery: **off**. A laptop on battery may sleep.
- Keep working on battery: **off**. Heavy CPU/GPU work waits until the
  machine is plugged in, unless you turn this on.
- Pause while I'm using this computer: **on**. Recent mouse or keyboard
  input pauses new work and eases off CPU/GPU between compute chunks so the
  machine stays responsive. Full speed resumes after **2 minutes** of no
  input (adjustable from 1 to 30 minutes). The current research cause does
  not change. An in-flight GPU dispatch is allowed to finish; leases keep
  renewing while work is held. Pause, Unpause/Pause, and Stop lending still
  register this device, fetch the cause list and catalog, and heartbeat so
  the dashboard stays populated. They do not lease or compute new work.
- Live status **Unpause** / **Pause**: a session-only override for demos.
  **Unpause** keeps computing even while you use the mouse or keyboard.
  **Pause** holds computing the same way an activity pause does. **Use
  automatic pause** restores the saved "pause while in use" behavior. This
  choice is not written to `state.json`; restarting the runner returns to
  automatic pause. **Stop lending** still stops lending entirely. Continuous
  Mode keeps work flowing without a Queue button and lives under Details.

Non-Windows builds compile the same settings and dashboard; OS wake-lock
and idle detection are no-ops there.

Downloaded research datasets are a re-downloadable cache, not installer
payload. The runner keeps that cache under `PBD_DATASET_CACHE_GB` (default
20). Least-recently-used files are removed before a download and after each
unit finishes, except files needed by the active or queued units and files
another runner on the same machine has marked in use. If one required file is
larger than the cap, that file is kept and everything else evictable is
removed. The dashboard **Storage location** setting shows the current download
folder, how much space those files use, and free space on that drive. **Change
folder…** lets a volunteer pick another folder or drive, then either move the
existing downloads or start fresh. The choice is saved in that runner's data
directory, so a second instance with its own data dir keeps its own folder.
`PBD_DATASET_CACHE_DIR` still overrides the saved folder for a shared cache.
The default remains `<dataDir>/datasets`. `PBD_DATASET_MIN_FREE_GB` (default 5)
triggers aggressive eviction and a dashboard warning when the cache volume is
low on free space. `/api/status` includes `datasetCache` and `storage`.

The Windows desktop host still defaults `PBD_DATA_DIR` to
`%LOCALAPPDATA%\PaleBlueDot\data`. It does not switch the cache to a shared
folder automatically, because existing installs already store hundreds of
gigabytes under each runner's data directory and a silent move would
re-download on a nearly full disk. To share one cache, or to put datasets on
another drive, set `PBD_DATASET_CACHE_DIR` (for example
`D:\PaleBlueDot\dataset-cache`) and optionally `PBD_DATA_DIR` before starting
the runner. The desktop host honors `PBD_DATA_DIR` when that variable is
already set. Volunteers can also use **Storage location** on the dashboard
instead of a junction or environment variable.

Silent installs and in-app updates reopen Pale Blue Dot through a launch path
that does not inherit the installer's Windows Redirection Guard flag. That
keeps a user-created dataset junction readable, matching a normal Start-menu
launch.

Installed Windows desktop builds (`PBD_INSTALLED=1`) read
`client-update.json` from the `pilot-latest` GitHub release, compare the
published commit and installer SHA-256 with the local client, and can apply
the matching installer after the active work unit finishes. The dashboard
shows when a newer version is ready and can install it with one click.
Silent installs reopen the desktop app. Auto-update stays off when
`PBD_OFFLINE=1` or `PBD_NO_AUTO_UPDATE=1`.

To cross-verify with other devices, point the runner at a coordinator:

```bash
PBD_BOINC_SERVER_URL=https://coordinator.example run --port 4180
```

If that variable is unset, the runner reads `coordinatorUrl` from the
pilot-latest `boinc-manifest.json` at runtime. The coordinator address is
not compiled into `pale-blue-dot-rs`. If the coordinator is down during a
deploy, the runner keeps the cached workloads, shows that status on the
dashboard, and retries.
