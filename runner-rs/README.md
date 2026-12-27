# Pale Blue Dot native runner (`pale-blue-dot-rs`)

Rust port of the Pale Blue Dot runner shell and Universal Loader compute layer.
The Node `runner/` tree is unchanged. Research causes, catalog tiers, datasets,
and `.wgsl` shaders stay on the BOINC server / release side and are fetched and
SHA-256-verified at runtime into the local data cache. Nothing scientific is
compiled into this binary.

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
set PBD_OFFLINE=1
target\release\pale-blue-dot-rs.exe bench
target\release\pale-blue-dot-rs.exe run --port 4180
```

`bench` runs a head-to-head multi-threaded Rust CPU vs persistent `wgpu` GPU
comparison with bit-exact SHA-256 parity checks. On a machine with an RTX 4070
SUPER the loader prefers the discrete D3D12 adapter and keeps compiled pipelines
plus resident storage buffers keyed by SHA-256 `resident_key`.

`run` starts continuous mode, honors the stay-on-cause rule, takes a
single-instance lockfile, appends the JSONL ledger, refreshes the BOINC
manifest/bundle, and serves the existing dashboard API on port 4180:

- `GET /api/status`
- `POST /api/research-cause`

Open [http://localhost:4180](http://localhost:4180) for the dashboard.

Useful environment variables match the Node runner: `PBD_DATA_DIR`,
`PBD_OFFLINE`, `PBD_BOINC_SERVER_URL`, `PBD_BOINC_MANIFEST_URL`,
`PBD_RESEARCH_CAUSE`, `PBD_COMPUTE_LANE`, `PBD_FIXTURE_DIR`.
