# Phase 0.5 verdict — the BOINC decision

**Decision: reuse stock BOINC for the Phase 1 pilot loop. Do not fall back to our own coordinator.**

BOINC already gives the plumbing ROADMAP.md asked about: a project server, scheduling, replication and quorum, a client that pauses on user activity, battery, and schedule, and a science-gateway RPC path that can submit a job and return a verified result without touching server internals.

Reuse is allowed only with the sandbox answer below. Stock BOINC does not meet ARCHITECTURE.md section 2. Phase 1 ships a Pale Blue Dot wrapper that does. A brand leak is embarrassing. A job that can touch the host is the promise broken.

The harness is in `boinc-pilot/`. Live-VM numbers, if this draft was produced on a machine that could run Docker, are recorded at the end of this page.

---

## 1. The question

Does a stock BOINC server give us the pilot loop, so we write the paying layer instead of the plumbing?

Yes, for scheduling, verification, and the client. No, for the sandbox, the money, the researcher portal, and the trust story. Those stay ours.

The fallback in ARCHITECTURE.md section 5 — a minimal HTTP/JSON coordinator — is the wrong trade for Phase 1. Twenty hand-recruited crunchers still need assignment, retry, replication, and a client that gets out of the way when the laptop is in use. Writing that badly costs more than operating one BOINC server. The fallback stays on the shelf for a later single-machine experiment that cannot carry a project server.

---

## 2. What stock BOINC covers

### Scheduling

A stock server holds the work queue, assigns units to attached clients, retries lost results, and collects uploads. We run it. We do not write it.

The Phase 0.5 harness builds server release 1.6.3 (November 2026) from source. The older `boinc-server-docker` images still start, and they are the wrong pin: last published 2019, server line 1.2, Debian Stretch. Current BOINC is the stock we should operate.

There is no hosted public API. "We'll just call their API" remains false. Every project runs its own server. The science gateway is how a researcher, or our portal, reaches that server.

### Replication and quorum

Replication is a first-class work-unit setting: `min_quorum`, `target_nresults`, `max_error_results`, `max_total_results`. The sample bitwise validator accepts a unit when replicas agree byte for byte. On mismatch BOINC issues further replicas, which is the "third client" path in ARCHITECTURE.md section 3.

Phase 1 keeps 100% duplication, matching TRUST.md and ECONOMICS.md. The harness sets `min_quorum = 2` and `target_nresults = 2` and uses `sample_bitwise_validator`.

BUDA, BOINC's newer Docker job path, currently uses the trivial validator: any successful instance is treated as correct. That is the wrong validator for this project. Phase 1 does not use BUDA's trivial validator. Replication stays on.

A matching pair of wrong results is still possible if the algorithm is wrong. TRUST.md already assigns output sanity checks to the researcher. BOINC does not replace that.

### Client pause, battery, thermal, schedule

The BOINC client on Windows, macOS, Linux, and Android already honors:

- pause when the machine is in use
- pause on battery, if the volunteer asks
- computing hours and network hours
- CPU percentage and CPU-count ceilings
- RAM and disk ceilings at the client level
- suspend and resume from the Manager or `boinccmd`

That is the "pause instantly" requirement in SPEC.md, solved and in the field for twenty years. Phase 1 does not rewrite it.

These are client preferences and client-level throttles. They are not the per-job host sandbox in section 2.

### Science-gateway submission

Remote job submission is XML over HTTP to `submit_rpc_handler.php`, with account lookup on `lookup_account.php` and output download on `get_output.php`. A submitter authenticates with an account authenticator and never needs a shell on the server.

`boinc-pilot/gateway/submit_and_verify.py` is that path: create a batch, submit an inline work unit, poll quorum, download the canonical output, check the digest.

### LGPL commercial layering

BOINC is LGPL v3. The University of California's own overview says it may be used for any purpose, including commercial, and that applications need not be open source.

What that allows:

- Run an unmodified BOINC server and an unmodified BOINC client.
- Keep Pale Blue Dot's paying layer, ledger, portal, and sandbox wrapper proprietary.
- Ship our own science apps under whatever license the researcher and we agree.

What that requires if we distribute BOINC binaries:

- Keep the LGPL notices.
- If we modify BOINC itself, those modifications stay under the LGPL and the source of the modified BOINC pieces is available to recipients.

Phase 1 rule: do not fork BOINC. Ship our wrapper as our app. If a later change to BOINC is unavoidable, it is a last resort and it is LGPL.

This is not legal advice. LEGAL.md still wants counsel before money moves. The license does not block the commercial product.

---

## 3. Closing the sandbox gap

ARCHITECTURE.md section 2 is non-negotiable:

- container isolation, no host mounts beyond scratch
- no network from the job by default; results return through the runner
- hard CPU, memory, GPU memory, and wall-clock limits enforced by the host
- kill on thermal or power signals where the client already has them
- a cruncher who can always see what is running

Reuse without that answer is not a verdict. Here is the answer.

### What stock BOINC enforces today

**Account sandbox.** On Linux distribution installs, macOS, and Android, project apps can run as an unprivileged user. That limits casual reads of the volunteer's home directory. It is not a container, and on Windows it is off by default because many GPU apps will not run without it.

**Client resource checks.** The client periodically measures CPU time, disk, and elapsed time and can abort a task that runs too long. The per-work-unit memory abort in `client/app_control.cpp` is compiled out; the live check is against the volunteer's overall RAM preference, not a hard cgroup on the job. Issue 7100 (May 2026) recorded Docker tasks whose real memory was gigabytes while the client reported tens of megabytes.

**Native apps.** A native BOINC app is a normal process. Code signing proves the project shipped the binary. It does not stop that binary from opening sockets or reading files the account can read.

**`docker_wrapper` 25 (December 2026).** This is the current container path. Read from the released source, not from older wiki pages:

- It builds or reuses an image, then `docker create`s a container.
- It always mounts the slot directory at `/app` and the project directory at `/project` read-only.
- It sets `--cpus` only when the job asked for more than one CPU.
- It sets `--gpus all` when the job asks for a GPU.
- It can publish ports if `job.toml` asks.
- It does **not** pass `--memory`, `--memory-swap`, `--pids-limit`, `--network=none`, `--read-only`, `--cap-drop`, or a wall-clock kill of its own.
- `create_args` existed in 2025 and is **not** in wrapper 25. There is no supported `job.toml` knob today that injects `--network=none`.
- Image build needs network. That is acceptable on the host side. The science process must not inherit that network.
- Docker or Podman on the volunteer machine is itself a large privilege. A volunteer who installs Docker to run our jobs is trusting the engine as well as the app.

**vboxwrapper** can disable guest network and set a job duration. It is a full VM, heavier, and still a project-controlled guest rather than the section 2 contract.

So: containers exist. The isolation guarantees do not.

### What remains open

| Section 2 requirement | Stock BOINC today |
|---|---|
| Scratch-only filesystem | Slot is writable; project dir is also mounted. Native apps see whatever the account sees. |
| `--network=none` by default | Container gets the engine's default network. |
| Host-enforced CPU limit | Only `--cpus` when `ncpus > 1`. Client throttle is preference-level. |
| Host-enforced RAM limit | Not set on the container. Client RAM check is coarse and, for Docker, mis-measured. |
| Host-enforced GPU memory | Not set. `--gpus all` is all or nothing. |
| Host-enforced wall clock | Client elapsed-time abort exists. Container is not independently capped. |
| Cruncher sees what is running | Manager shows project, app, and task. It does not show image digest, mounts, network mode, or limits. |

### The Phase 1 enforcement design

Do not fork the client. Do not wait for `docker_wrapper` to grow the missing flags. Ship a Pale Blue Dot wrapper as the BOINC app. BOINC still schedules, pauses, replicates, and collects. The wrapper is the sandbox.

On each work unit the wrapper:

1. Reads a signed manifest: image digest, CPU, RAM, GPU memory, wall clock, network policy. Default network policy is `none`.
2. Refuses to start if the local policy file is weaker than the manifest, or if the image digest does not match.
3. Creates the container with host flags the engine enforces:

```text
--network=none
--memory=<manifest>
--memory-swap=<same as memory>
--cpus=<manifest>
--pids-limit=256
--read-only
--cap-drop=ALL
--security-opt=no-new-privileges
--mount type=bind,src=<slot scratch>,dst=/scratch
```

4. Mounts nothing else. No project directory. No home directory. No Docker socket.
5. Passes GPU access only when the manifest asks, and then with the vendor's memory cap where the driver exposes one. If the host cannot enforce a GPU memory cap, the job does not get a GPU on that host.
6. Starts a wall-clock timer in the wrapper process. On expiry: `docker kill`, report failure. Do not trust the science process to exit.
7. On BOINC pause, battery, or thermal suspend: `docker pause` or `docker kill`, matching the client's existing signals.
8. Writes stdout/stderr and the result file back through the slot directory. The container never uploads.
9. Writes a local `pbd-job.json` the portal and a small tray view can show: experiment name, image digest, CPU/RAM/GPU caps, network=none, start time, elapsed time. That is "see what is running."

`boinc-pilot/experiment/container/sandbox-run.sh` applies the CPU, RAM, network, and scratch flags locally so the policy is a command, not a paragraph.

Phase 1 crunchers are twenty people recruited by hand. They can be required to install Docker or Podman. That shrinks a public crowd. It is acceptable for the paper pilot. It is not acceptable as a silent requirement later; the portal has to say it.

If the wrapper cannot be made to start a locked-down container on the three desktop platforms, Phase 1 stops and the fallback runner is reconsidered. Until that failure is measured, the fallback is not the plan.

Native unsigned apps are out. A Phase 1 unit runs in the wrapper or it does not run.

---

## 4. Brand and UX

**Phase 1 crunchers see Pale Blue Dot.** They do not see "a BOINC project" as the product.

What leaks if we do not hide it:

- BOINC Manager: project list, BOINC credits, "BOINC" in the window title, attach-to-project URLs
- The stock project website: forums, leaderboards, "create an account", BOINC help links
- Credit as the unit of account, which is not money and is not our ledger
- The word "project" where SPEC.md says experiment and cause

Phase 1 is twenty people from the garage crew. They can install the stock client if we tell them the truth. The public face still has to be ours before anyone outside that circle is asked to join.

Concrete Phase 1 UX:

- Researcher: our portal, or at minimum our science-gateway script plus a results page. A biologist does not get `submit_rpc_handler.php`.
- Cruncher: a Pale Blue Dot page that says which experiment is running, what the machine is allowed to use, and how to pause. BOINC Manager may sit underneath for the garage crew. It is not the product.
- Do not list the pilot on public BOINC project directories.
- Do not show BOINC credit as earnings. Simulated credits in Phase 1 are ours, derived from verified units.

If the portal is decorative and the cruncher lives in BOINC Manager, we chose the leak. ARCHITECTURE.md already said the gateway and portal have to be complete if the answer is Pale Blue Dot. That work is Phase 1, not a later polish pass.

---

## 5. Setup cost

BOINC's own server notes ask for 8 GB RAM and 40 GB disk before a public project. A Phase 0.5 / Phase 1 pilot does not need that.

| Item | Pilot figure |
|---|---|
| VM | 2 vCPU, 4 GB RAM, 40 GB disk, Ubuntu 24.04 |
| Price | About $20–40 per month on a cheap cloud VM; $0 on a spare machine |
| Software | Docker, this harness, stock BOINC 1.6.3, MariaDB |
| First build | Tens of minutes, mostly compiling BOINC |
| Bring-up after the image exists | Under an hour if the harness scripts hold |
| Operator time to a verified unit | Half a day, including reading logs the first time |

The harness README is the step-by-step. The smoke test is `boinc-pilot/scripts/smoke.sh`.

A public Phase 2 server wants TLS, a real hostname, off-box code-signing keys, and backups. That is not Phase 0.5.

---

## 6. Phase 1 build list

BOINC does not give us these. They are the real Phase 1 work.

1. **Paying and escrow layer.** Simulated credits with a real dollar figure, as ROADMAP.md Phase 1 requires. Escrow before posting. No funds, no job. BOINC credit is not this layer.
2. **Append-only ledger** that references BOINC work units and canonical result hashes. Balances derived, not stored as mutable numbers. Exportable.
3. **Researcher portal.** Post an experiment, see progress, download verified results and the provenance record. No server login.
4. **Cruncher portal.** Choose the research, see what is running, see simulated earnings, pause instructions.
5. **Sandbox policy enforcement.** The wrapper in section 3, signed, with the manifest, the host flags, the wall-clock kill, and the local job view.
6. **Science-gateway service** in front of the BOINC RPCs, so the portal never exposes BOINC vocabulary or a submitter authenticator to a researcher.
7. **Trust copy.** Plain language: what runs, what is verified, what a cruncher is paid, who owns the result. TRUST.md written for a person, not for us.

Still BOINC's job in Phase 1: queue, assign, replicate, validate, retry, client pause.

---

## 7. What would reverse this verdict

- The wrapper cannot enforce `--network=none` and memory/CPU caps on the machines our twenty crunchers actually have.
- Stock replication cannot be made to work with the wrapper app.
- Operating the server for one narrow experiment costs more operator time than a throwaway coordinator, and the experiment will never need a second machine class.

None of those is known to be true today. The harness exists so the first two can be measured instead of argued.

---

## 8. Live verification record

Run on 25 December 2026 in the Phase 0.5 workspace VM.

- Unit tests: 6 passed (`boinc-pilot/scripts/test.sh`).
- Lint: passed (`boinc-pilot/scripts/lint.sh`).
- Stock server: BOINC 1.6.3 built from source, MariaDB 11.4, project `pbd`.
- Science gateway: `submit_and_verify.py` submitted batch 5 through public RPCs only.
- Quorum: `min_quorum = 2`, job status `done`, canonical instance 25.
- Digest match: `c36108d63d3be6fa79d0e12f2d8c2010270947e016f80f47dc0343e14eb69645`.
- Result SHA-256: `472fd84a5592b003c0dfc0832301aa1eefc3582ce805fb733b5679d824b6a6ff`.
- Container sandbox demo: `sandbox-run.sh` produced the same digest under `--network=none`, memory, CPU, and scratch-only flags.

Two harness facts showed up only on the live run, and both are now in the scripts:

- BOINC clients reject a project URL whose hostname has no dot. The compose network name is `boinc.local`.
- PHP 8 makes `libxml_disable_entity_loader(true)` break the next `simplexml_load_file()`. Remote submission then cannot read the input template. The harness turns that call off in the project copy of `util_basic.inc`.

This VM's Docker daemon also failed to install FORWARD accepts for the compose bridge. That is a host firewall defect, not a BOINC defect. The harness does not depend on it.
