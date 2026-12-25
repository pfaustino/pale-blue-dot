/* global window */
(function () {
  const state = {
    available: false,
    adapterName: null,
    device: null,
    pipeline: null,
    bindLayout: null,
    shader: null,
    busy: false,
    currentUnit: null,
    paused: false,
  };

  const BATCH_SIZE = 24;

  function setPaused(paused) {
    state.paused = Boolean(paused);
  }

  async function waitWhilePaused() {
    while (state.paused) {
      await new Promise((r) => setTimeout(r, 40));
    }
  }

  function lcg(seed) {
    let s = seed >>> 0;
    return function next() {
      s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
      return s;
    };
  }

  function makeGrid(n, seed, hotspots) {
    const grid = new Int32Array(n * n);
    const rnd = lcg(seed);
    for (let i = 0; i < n; i++) {
      for (let j = 0; j < n; j++) {
        const edge = i === 0 || j === 0 || i === n - 1 || j === n - 1;
        grid[i * n + j] = edge ? 0 : 8000 + (rnd() % 400);
      }
    }
    for (const spot of hotspots || []) {
      const r = Math.max(1, spot.r | 0);
      const cx = spot.x | 0;
      const cy = spot.y | 0;
      for (let i = 1; i < n - 1; i++) {
        for (let j = 1; j < n - 1; j++) {
          const dx = i - cx;
          const dy = j - cy;
          if (dx * dx + dy * dy <= r * r) grid[i * n + j] = spot.temp | 0;
        }
      }
    }
    return grid;
  }

  function canonicalStringify(value) {
    if (value === null || typeof value !== "object") return JSON.stringify(value);
    if (Array.isArray(value)) return "[" + value.map(canonicalStringify).join(",") + "]";
    const keys = Object.keys(value).sort();
    return "{" + keys.map((k) => JSON.stringify(k) + ":" + canonicalStringify(value[k])).join(",") + "}";
  }

  async function sha256Hex(bytes) {
    const digest = await crypto.subtle.digest("SHA-256", bytes);
    return Array.from(new Uint8Array(digest))
      .map((b) => b.toString(16).padStart(2, "0"))
      .join("");
  }

  async function summarize(grid, n) {
    let sum = 0;
    let max = 0;
    let min = grid[n + 1];
    let energy = 0;
    const interior = (n - 2) * (n - 2);
    for (let i = 1; i < n - 1; i++) {
      for (let j = 1; j < n - 1; j++) {
        const v = grid[i * n + j];
        sum += v;
        energy += v * v;
        if (v > max) max = v;
        if (v < min) min = v;
      }
    }
    return {
      meanMilli: Math.trunc(sum / interior),
      minMilli: min,
      maxMilli: max,
      energy,
      fieldSha256: await sha256Hex(grid.buffer.slice(grid.byteOffset, grid.byteOffset + grid.byteLength)),
    };
  }

  async function initWebGPU() {
    if (!navigator.gpu) {
      state.available = false;
      return state;
    }
    const adapter = await navigator.gpu.requestAdapter();
    if (!adapter) {
      state.available = false;
      return state;
    }
    const info = adapter.info || {};
    state.adapterName = info.device || info.description || info.vendor || "WebGPU adapter";
    state.device = await adapter.requestDevice();
    state.shader = await fetch("/heat-diffusion.wgsl").then((r) => r.text());
    const module = state.device.createShaderModule({ code: state.shader });
    if (module.getCompilationInfo) {
      const info = await module.getCompilationInfo();
      const errors = (info.messages || []).filter((m) => m.type === "error");
      if (errors.length) {
        throw new Error(errors.map((m) => m.message).join("; "));
      }
    }
    state.pipeline = state.device.createComputePipeline({
      layout: "auto",
      compute: { module, entryPoint: "main" },
    });
    state.device.lost.then((lost) => {
      state.available = false;
      state.lastError = "WebGPU device lost: " + (lost && lost.message ? lost.message : "unknown");
    });
    state.available = true;
    return state;
  }

  async function hello() {
    await fetch("/api/webgpu/hello", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        available: state.available,
        adapterName: state.adapterName,
      }),
    });
  }

  async function runSweep(input, hooks) {
    const n = input.gridSize | 0;
    const iterations = input.iterations | 0;
    const device = state.device;
    const fields = [];
    const totalSteps = iterations * input.sweep.length;
    let completed = 0;

    for (let s = 0; s < input.sweep.length; s++) {
      let srcData = makeGrid(n, (input.seed + s * 9973) >>> 0, input.hotspots || []);
      let dstData = new Int32Array(srcData);
      const bytes = srcData.byteLength;
      let bufA = device.createBuffer({
        size: bytes,
        usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC,
      });
      let bufB = device.createBuffer({
        size: bytes,
        usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC,
      });
      device.queue.writeBuffer(bufA, 0, srcData);
      device.queue.writeBuffer(bufB, 0, dstData);

      const uniform = device.createBuffer({
        size: 16,
        usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
      });
      const params = new ArrayBuffer(16);
      new Uint32Array(params, 0, 1)[0] = n;
      new Int32Array(params, 4, 1)[0] = input.sweep[s].diffusivityMilli | 0;
      device.queue.writeBuffer(uniform, 0, params);

      const wg = Math.ceil(n / 8);
      let t = 0;
      while (t < iterations) {
        await waitWhilePaused();
        const batch = Math.min(BATCH_SIZE, iterations - t);
        const encoder = device.createCommandEncoder();
        for (let i = 0; i < batch; i++) {
          const bind = device.createBindGroup({
            layout: state.pipeline.getBindGroupLayout(0),
            entries: [
              { binding: 0, resource: { buffer: bufA } },
              { binding: 1, resource: { buffer: bufB } },
              { binding: 2, resource: { buffer: uniform } },
            ],
          });
          const pass = encoder.beginComputePass();
          pass.setPipeline(state.pipeline);
          pass.setBindGroup(0, bind);
          pass.dispatchWorkgroups(wg, wg);
          pass.end();
          const tmp = bufA;
          bufA = bufB;
          bufB = tmp;
        }
        device.queue.submit([encoder.finish()]);
        await device.queue.onSubmittedWorkDone();
        t += batch;
        completed += batch;
        if (hooks && hooks.afterBatch) await hooks.afterBatch(completed, totalSteps);
      }
      await device.queue.onSubmittedWorkDone();
      const read = device.createBuffer({
        size: bytes,
        usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
      });
      const encoder = device.createCommandEncoder();
      encoder.copyBufferToBuffer(bufA, 0, read, 0, bytes);
      device.queue.submit([encoder.finish()]);
      await read.mapAsync(GPUMapMode.READ);
      const grid = new Int32Array(read.getMappedRange().slice(0));
      read.unmap();
      fields.push(grid);
      bufA.destroy();
      bufB.destroy();
      uniform.destroy();
      read.destroy();
    }

    const results = [];
    for (let s = 0; s < input.sweep.length; s++) {
      const paramsSweep = input.sweep[s];
      const stats = await summarize(fields[s], n);
      results.push({
        sweepIndex: s,
        diffusivityMilli: paramsSweep.diffusivityMilli | 0,
        label: paramsSweep.label || "alpha-" + (paramsSweep.diffusivityMilli | 0),
        ...stats,
      });
    }
    const output = {
      schema: "pbd.heat-diffusion.v1",
      unitId: input.unitId,
      experimentId: input.experimentId,
      deterministic: true,
      gridSize: n,
      iterations,
      seed: input.seed,
      sweepCount: input.sweep.length,
      results,
    };
    const canonical = canonicalStringify(output);
    output.sha256 = await sha256Hex(new TextEncoder().encode(canonical));
    return output;
  }

  async function postProgress(unitId, payload) {
    await fetch("/api/work-units/" + unitId + "/progress", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  }

  async function pump(getStatus) {
    if (!state.available || state.busy) return;
    state.busy = true;
    let claimedId = null;
    try {
      const status = await getStatus();
      if (!status || status.paused) return;
      if (!status.active || status.active.computeLane !== "webgpu") return;
      const claimKey = status.active.unitId + ":" + status.active.role;
      if (state.currentUnit === claimKey) return;
      state.currentUnit = claimKey;
      claimedId = status.active.unitId;
      const unitRes = await fetch("/api/work-units/" + claimedId);
      const unit = await unitRes.json();
      const totalSteps = (unit.input.iterations | 0) * unit.input.sweep.length;
      await postProgress(claimedId, {
        completedSteps: 0,
        totalSteps,
        percent: 0,
        note: "WebGPU worker attached (" + (state.adapterName || "adapter") + ")",
      });
      const output = await runSweep(unit.input, {
        async afterBatch(completed, steps) {
          await postProgress(claimedId, {
            completedSteps: completed,
            totalSteps: steps,
            percent: Math.floor((completed * 1000) / steps) / 10,
          });
        },
      });
      await fetch("/api/work-units/" + claimedId + "/result", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          role: status.active.role,
          computeLane: "webgpu",
          gpuName: state.adapterName,
          output,
        }),
      });
    } catch (err) {
      const message = err && err.message ? err.message : String(err);
      console.error("webgpu pump", err);
      if (claimedId) {
        try {
          await postProgress(claimedId, {
            completedSteps: 0,
            totalSteps: 0,
            percent: 0,
            error: message,
            note: "WebGPU error: " + message,
          });
          await fetch("/api/work-units/" + claimedId + "/result", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({
              role: "compute",
              computeLane: "webgpu",
              gpuName: state.adapterName,
              error: message,
            }),
          });
        } catch (reportErr) {
          console.error("webgpu error report failed", reportErr);
        }
      }
    } finally {
      state.busy = false;
      state.currentUnit = null;
    }
  }

  window.PBDWebGPU = {
    state,
    setPaused,
    initWebGPU,
    hello,
    pump,
    runSweep,
  };
})();
