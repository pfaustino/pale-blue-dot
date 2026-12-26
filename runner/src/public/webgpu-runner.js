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
    state.pipeline = null;
    state.shaderId = null;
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

  // Universal Loader fetches and compiles any cause-specific WGSL shader
  // delivered by the BOINC workload bundle. epilepsy-line-length is one shader
  // plugged into this loader; the loader itself is not cause-specific.
  async function loadShader(shaderId) {
    const id = shaderId || "heat-diffusion";
    if (state.pipeline && state.shaderId === id) return state.pipeline;
    const response = await fetch("/api/boinc/shaders/" + encodeURIComponent(id));
    if (!response.ok) throw new Error("BOINC shader " + id + " is not available");
    const code = await response.text();
    const module = state.device.createShaderModule({ code });
    if (module.getCompilationInfo) {
      const info = await module.getCompilationInfo();
      const errors = (info.messages || []).filter((m) => m.type === "error");
      if (errors.length) throw new Error(errors.map((m) => m.message).join("; "));
    }
    state.shaderId = id;
    state.shader = code;
    state.pipeline = state.device.createComputePipeline({
      layout: "auto",
      compute: { module, entryPoint: "main" },
    });
    return state.pipeline;
  }

  async function runCompute(spec) {
    return UniversalLoader.run(spec);
  }

  const UniversalLoader = {
    name: "Universal Loader",
    id: "universal-loader",
    load: loadShader,
    async run(spec) {
    const device = state.device;
    await loadShader(spec.shaderId);
    const inputBytes = spec.input;
    const outputSize = spec.outputBytes || inputBytes.byteLength;
    const inputBuffer = device.createBuffer({
      size: inputBytes.byteLength,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC,
    });
    const outputBuffer = device.createBuffer({
      size: outputSize,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST,
    });
    device.queue.writeBuffer(inputBuffer, 0, inputBytes);
    const entries = [
      { binding: 0, resource: { buffer: inputBuffer } },
      { binding: 1, resource: { buffer: outputBuffer } },
    ];
    let uniformBuffer = null;
    if (spec.uniform) {
      uniformBuffer = device.createBuffer({
        size: spec.uniform.byteLength,
        usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
      });
      device.queue.writeBuffer(uniformBuffer, 0, spec.uniform);
      entries.push({ binding: 2, resource: { buffer: uniformBuffer } });
    }
    const bind = device.createBindGroup({
      layout: state.pipeline.getBindGroupLayout(0),
      entries,
    });
    const encoder = device.createCommandEncoder();
    const pass = encoder.beginComputePass();
    pass.setPipeline(state.pipeline);
    pass.setBindGroup(0, bind);
    const dispatch = spec.dispatch || [1, 1, 1];
    pass.dispatchWorkgroups(dispatch[0] || 1, dispatch[1] || 1, dispatch[2] || 1);
    pass.end();
    const read = device.createBuffer({
      size: outputSize,
      usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
    });
    encoder.copyBufferToBuffer(outputBuffer, 0, read, 0, outputSize);
    device.queue.submit([encoder.finish()]);
    await read.mapAsync(GPUMapMode.READ);
    const bytes = read.getMappedRange().slice(0);
    read.unmap();
    inputBuffer.destroy();
    outputBuffer.destroy();
    if (uniformBuffer) uniformBuffer.destroy();
    read.destroy();
    return bytes;
    },
  };

  async function runSweep(input, hooks) {
    await loadShader(input.shaderId);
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
      if (unit.input && unit.input.webgpu && unit.input.webgpu.shaderId === "epilepsy-line-length") {
        const eeg = await fetch("/api/work-units/" + claimedId + "/eeg").then((r) => r.arrayBuffer());
        const job = unit.input.webgpu;
        const uniform = new ArrayBuffer(32);
        const words = new Uint32Array(uniform);
        words[0] = job.channels;
        words[1] = job.samples;
        words[2] = job.window;
        words[3] = job.step;
        words[4] = job.windows;
        const bytes = await UniversalLoader.run({
          shaderId: job.shaderId,
          input: new Uint8Array(eeg),
          outputBytes: job.outputCount * 4,
          dispatch: job.dispatch,
          uniform,
        });
        await fetch("/api/work-units/" + claimedId + "/result", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            role: status.active.role,
            computeLane: "webgpu",
            gpuName: state.adapterName,
            output: { shaderId: job.shaderId, lineSums: Array.from(new Int32Array(bytes)) },
          }),
        });
        return;
      }
      if (unit.input && unit.input.webgpu) {
        const bytes = await UniversalLoader.run({
          shaderId: unit.input.webgpu.shaderId || unit.input.shaderId,
          input: Uint8Array.from(unit.input.webgpu.input || []),
          outputBytes: unit.input.webgpu.outputBytes,
          dispatch: unit.input.webgpu.dispatch,
        });
        await fetch("/api/work-units/" + claimedId + "/result", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            role: status.active.role,
            computeLane: "webgpu",
            gpuName: state.adapterName,
            output: { shaderId: unit.input.webgpu.shaderId, bytes: Array.from(new Uint8Array(bytes)) },
          }),
        });
        return;
      }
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
    runCompute,
    loadShader,
    UniversalLoader,
  };
})();
