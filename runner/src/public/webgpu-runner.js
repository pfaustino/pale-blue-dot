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
  };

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
    state.pipeline = state.device.createComputePipeline({
      layout: "auto",
      compute: { module, entryPoint: "main" },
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
      for (let t = 0; t < iterations; t++) {
        if (hooks && hooks.beforeStep) await hooks.beforeStep(completed, totalSteps);
        const bind = device.createBindGroup({
          layout: state.pipeline.getBindGroupLayout(0),
          entries: [
            { binding: 0, resource: { buffer: bufA } },
            { binding: 1, resource: { buffer: bufB } },
            { binding: 2, resource: { buffer: uniform } },
          ],
        });
        const encoder = device.createCommandEncoder();
        const pass = encoder.beginComputePass();
        pass.setPipeline(state.pipeline);
        pass.setBindGroup(0, bind);
        pass.dispatchWorkgroups(wg, wg);
        pass.end();
        device.queue.submit([encoder.finish()]);
        const tmp = bufA;
        bufA = bufB;
        bufB = tmp;
        completed += 1;
        if (t % 32 === 0 || t === iterations - 1) {
          await device.queue.onSubmittedWorkDone();
        }
        if (hooks && hooks.afterStep) await hooks.afterStep(completed, totalSteps);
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

  async function pump(getStatus) {
    if (!state.available || state.busy) return;
    const status = await getStatus();
    if (!status || status.paused) return;
    if (!status.active || status.active.computeLane !== "webgpu") return;
    if (state.currentUnit === status.active.unitId + ":" + status.active.role) return;
    state.busy = true;
    state.currentUnit = status.active.unitId + ":" + status.active.role;
    try {
      const unitRes = await fetch("/api/work-units/" + status.active.unitId);
      const unit = await unitRes.json();
      const output = await runSweep(unit.input, {
        async beforeStep() {
          for (;;) {
            const live = await fetch("/api/status").then((r) => r.json());
            if (!live.paused) break;
            await new Promise((r) => setTimeout(r, 40));
          }
        },
        async afterStep(completed, totalSteps) {
          if (completed % 64 !== 0 && completed !== totalSteps) return;
          await fetch("/api/work-units/" + unit.unitId + "/progress", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({
              completedSteps: completed,
              totalSteps,
              percent: Math.floor((completed * 1000) / totalSteps) / 10,
            }),
          });
        },
      });
      await fetch("/api/work-units/" + unit.unitId + "/result", {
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
      console.error("webgpu pump", err);
      state.currentUnit = null;
    } finally {
      state.busy = false;
    }
  }

  window.PBDWebGPU = {
    state,
    initWebGPU,
    hello,
    pump,
    runSweep,
  };
})();
