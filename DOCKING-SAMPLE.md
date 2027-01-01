# AutoDock Vina timed-slice sample

This is the timed slice named in `PILOT-OFFER.md`: a small public docking job,
split into bounded work units, leased by the coordinator, and verified when two
independent devices return the same SHA-256.

It is a sample for outreach. It is not a collaboration with Carolina Horta
Andrade, Fidele Ntie-Kang, or any other lab, and it does not reuse their
unpublished libraries or unpublished protocols.

## Why AutoDock Vina

AutoDock Vina 1.2.5 is the default engine. It is the CPU docking program already
used in published Zika and African natural-product screens, including OpenZika
and several Ntie-Kang lab papers. CmDock and gnina were left out of this sample:
CmDock is a smaller volunteer-computing niche, and gnina is GPU-first. Home
devices that lend a CPU can run Vina without a discrete GPU.

The Windows installer still ships only the runner. Vina is downloaded at
runtime from the official Apache-2.0 release, checked by SHA-256, and cached
under the runner data directory. Receptor and ligand PDBQT files travel in the
downloadable workload bundle, the same way shaders and catalog slices already
do. Adding a later ligand batch does not require an `.exe` rebuild.

## Public inputs

| Input | Source | License / attribution |
|---|---|---|
| Receptor structure | [RCSB PDB 5U04](https://www.rcsb.org/structure/5U04), Zika virus NS5 RNA-dependent RNA polymerase, Godoy et al., *Nat Commun* 2017, 8, 14764. File SHA-256 `559d7895c432d7a0771e350c404a1aa12b38a2ebf8c12f457a38ae042a14c5db`. | PDB data are CC0 1.0. |
| Prepared receptor | `boinc-server/docking/5U04_receptor.pdbqt`, SHA-256 `aa83f3e061b535c7b568be37916e9eb4e933b7e8a9f17c5d271c4d8624aff68f`. Protein ATOM records only; waters, zinc, and phosphate removed. Prepared with Meeko 0.9 / RDKit, Gasteiger charges. Fifteen incomplete residues that failed Meeko templates were dropped. | Derived from the CC0 PDB entry. |
| Ligands | PubChem 3D SDF records: Favipiravir CID 492405, Ribavirin CID 37542, Galidesivir CID 10445549, Acyclovir CID 135398513, NITD008 CID 44633776, Cidofovir CID 60613, Sofosbuvir CID 45375808, Remdesivir CID 121304016. Prepared to PDBQT with Meeko. | NCBI PubChem public data. |
| Engine | [AutoDock Vina 1.2.5](https://github.com/ccsb-scripps/AutoDock-Vina/releases/tag/v1.2.5). Cite Eberhardt et al., *J. Chem. Inf. Model.* 2021, and Trott & Olson, *J. Comput. Chem.* 2010. | Apache-2.0. |

The search box is centered on the NS5 RdRp catalytic GDD motif
(Gly664-Asp665-Asp666): center `(20.089, 69.569, 96.362)`, size `24 × 24 × 24` Å.

These scores are a docking sample, not a claim that any ligand is a Zika drug.

## Work units

Cause id: `neglected-diseases`. User-facing name: **Neglected Tropical Diseases**.

- Live tier 1: one unit docks all 8 ligands, Vina exhaustiveness 16, `--cpu 1`, seed 1701.
- Live tier 2: the same 8 ligands at exhaustiveness 32.
- Offline / test catalog: one ligand per unit at exhaustiveness 1, so tests finish in seconds.

`--cpu 1` is required for quorum. Multi-thread Vina is not bit-stable across machines.
The hashed result keeps ligand ids, input SHA-256 values, and affinities as integer
milli-kcal/mol. Two independent runs of the same unit produced the same digest.

A local coordinator with `PBD_OFFLINE=1` leased `neglected-diseases-t1-0000` to two
devices. Matching digests verified the unit. Production coordinator data was not
changed.

A coordinator that cannot pack locally still starts from the currently published
`pilot-latest` bundle. That published bundle keeps serving the previous causes
until a new bundle that contains this sample is republished. This change does
not publish that bundle and does not deploy the coordinator.

## Measured throughput and cost

Measured on 1 January 2027 on this Linux VM: Intel Xeon, 4 cores, Vina pinned to
**one CPU thread**. Treat that single thread as a mid-range home-CPU proxy. A
slower laptop core will take longer; a faster desktop core will take less.

| Measurement | Result |
|---|---|
| Live tier-1 unit, 8 ligands, exhaustiveness 16 | **13.12 minutes** wall time |
| Same 8 ligands at exhaustiveness 8 | 6.63 minutes |
| Best live score | Sofosbuvir, −7.529 kcal/mol |
| Raw throughput | about 4.6 units / hour on one thread |
| Verified throughput, 2-of-2 quorum | about 2.3 verified units / hour on one thread |

Cost assumptions, labeled as estimates:

- Extra power while one core is busy: 45 W.
- Electricity price: $0.16 / kWh.
- Cloud stand-in: $0.0425 per vCPU-hour, about half of a small 2-vCPU on-demand instance.

| Cost | Per raw unit | Per verified unit (2 replicas) |
|---|---|---|
| Electricity | about $0.0016 | about $0.0031 |
| Cloud-equivalent | about $0.0093 | about $0.019 |

A 100-unit timed slice at this size is about 22 core-hours of raw compute, or
about 44 core-hours after quorum. At the cloud stand-in that is roughly $1.90
before coordinator overhead. Home electricity is lower and is the volunteer's
cost, not a payout. Real payouts and escrow stay parked for Phase 2.

## How to run the sample locally

```bash
# pack is automatic when the coordinator starts from this checkout
cd boinc-pilot
PBD_OFFLINE=1 PBD_DATA_DIR=./data PORT=8080 python3 -m coordinator

# in another shell, run one offline test unit
PBD_OFFLINE=1 node -e '
  const { runCause } = require("../boinc-server/workloads");
  const { sliceAt } = require("../runner/src/catalog");
  const { loadProjectForTests } = require("../runner/tests/load-project");
  loadProjectForTests();
  runCause({
    unitId: "wu-vina",
    researchCause: "neglected-diseases",
    seed: 1701,
    slice: sliceAt("neglected-diseases", 0),
  }, {
    dataDir: "./data-vina",
    offline: true,
    progress: console.log,
    paused: () => false,
    waitWhilePaused: async () => {},
  }).then((out) => console.log(out.sha256, out.summary));
'
```

The first run downloads the official Vina binary unless `PBD_VINA_PATH` already
points at it. Do not point this sample at the production coordinator.
