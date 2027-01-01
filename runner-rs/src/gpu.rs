use crate::canonical::sha256_hex;
use crate::progress;
use crate::resident::{PipelineCache, ResidentCache};
use anyhow::{anyhow, Result};
use std::sync::Mutex;
use wgpu::util::DeviceExt;

pub struct GpuCompute {
    pub adapter_name: String,
    pub backend: String,
    pub available: bool,
    device: Option<wgpu::Device>,
    queue: Option<wgpu::Queue>,
    pipelines: PipelineCache<wgpu::ComputePipeline>,
    resident: ResidentCache<wgpu::Buffer>,
}

impl GpuCompute {
    pub fn summary_line(&self) -> String {
        if self.available {
            format!("GPU: {} ({})", self.adapter_name, self.backend)
        } else {
            "GPU: CPU fallback".into()
        }
    }
}

impl GpuCompute {
    pub fn new() -> Self {
        match pollster::block_on(Self::init()) {
            Ok(gpu) => gpu,
            Err(_) => Self {
                adapter_name: "CPU fallback".into(),
                backend: "none".into(),
                available: false,
                device: None,
                queue: None,
                pipelines: PipelineCache::new(),
                resident: ResidentCache::new(256 * 1024 * 1024),
            },
        }
    }

    async fn init() -> Result<Self> {
        if cfg!(windows) {
            if let Ok(gpu) = Self::init_with(wgpu::Backends::DX12).await {
                return Ok(gpu);
            }
            return Self::init_with(wgpu::Backends::VULKAN).await;
        }
        Self::init_with(preferred_backends()).await
    }

    async fn init_with(backends: wgpu::Backends) -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        let mut adapters = instance.enumerate_adapters(backends);
        adapters.sort_by_key(|adapter| match adapter.get_info().device_type {
            wgpu::DeviceType::DiscreteGpu => 0,
            wgpu::DeviceType::IntegratedGpu => 1,
            wgpu::DeviceType::VirtualGpu => 2,
            _ => 3,
        });
        let adapter = adapters
            .into_iter()
            .next()
            .or(instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    compatible_surface: None,
                    force_fallback_adapter: false,
                })
                .await);
        let adapter = adapter.ok_or_else(|| anyhow!("no GPU adapter"))?;
        let info = adapter.get_info();
        let adapter_limits = adapter.limits();
        // downlevel_defaults caps storage bindings at 128 MiB. A capped Siena
        // slice such as PN07-1.edf packs to about 148 MiB, and binding that
        // buffer panics the worker. Ask for the adapter's own buffer limits.
        let mut required_limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter_limits.clone());
        required_limits.max_buffer_size = adapter_limits.max_buffer_size;
        required_limits.max_storage_buffer_binding_size = adapter_limits.max_storage_buffer_binding_size;
        required_limits.max_compute_workgroups_per_dimension =
            adapter_limits.max_compute_workgroups_per_dimension;
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("pale-blue-dot"),
                    required_features: wgpu::Features::empty(),
                    required_limits,
                    memory_hints: wgpu::MemoryHints::Performance,
                },
                None,
            )
            .await?;
        let max_buffer = device.limits().max_storage_buffer_binding_size as usize;
        Ok(Self {
            adapter_name: if info.name.is_empty() {
                format!("{:?}", info.backend)
            } else {
                info.name
            },
            backend: format!("{:?}", info.backend),
            available: true,
            device: Some(device),
            queue: Some(queue),
            pipelines: PipelineCache::new(),
            resident: ResidentCache::new(max_buffer.min(256 * 1024 * 1024)),
        })
    }

    pub fn run(
        &mut self,
        shader_id: &str,
        source: &str,
        input: &[u8],
        output_bytes: usize,
        dispatch: [u32; 3],
        uniform: Option<&[u8]>,
        resident_key: Option<&str>,
    ) -> Result<Vec<u8>> {
        if !self.available {
            return Err(anyhow!("GPU adapter is unavailable"));
        }
        crate::power::wait_while_throttled();
        let device = self.device.as_ref().unwrap();
        let queue = self.queue.as_ref().unwrap();
        let binding_limit = device.limits().max_storage_buffer_binding_size as usize;
        if input.len() > binding_limit || output_bytes > binding_limit {
            return Err(anyhow!(
                "GPU buffer {} bytes exceeds the {} byte storage binding limit",
                input.len().max(output_bytes),
                binding_limit
            ));
        }
        let (_, _, resident_limit) = self.resident.stats();
        if input.len() > resident_limit {
            return Err(anyhow!(
                "GPU resident cache cannot hold a {} byte input buffer",
                input.len()
            ));
        }
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let source_hash = sha256_hex(source.as_bytes());
        if self.pipelines.get(shader_id, &source_hash).is_none() {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(shader_id),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(shader_id),
                layout: None,
                module: &module,
                entry_point: "main",
                compilation_options: Default::default(),
                cache: None,
            });
            self.pipelines.set(shader_id, &source_hash, pipeline);
        }
        let pipeline = self.pipelines.get(shader_id, &source_hash).unwrap();
        let key = resident_key
            .map(|s| s.to_string())
            .unwrap_or_else(|| sha256_hex(input));
        let input_size = input.len().max(4) as u64;
        if self.resident.get(&key).is_none() {
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("resident-input"),
                contents: if input.is_empty() { &[0, 0, 0, 0] } else { input },
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            });
            if self.resident.remember(&key, buffer, input.len()).is_none() {
                let _ = pollster::block_on(device.pop_error_scope());
                return Err(anyhow!(
                    "GPU resident cache cannot hold a {} byte input buffer",
                    input.len()
                ));
            }
        }
        let Some(input_entry) = self.resident.get(&key) else {
            let _ = pollster::block_on(device.pop_error_scope());
            return Err(anyhow!("GPU resident buffer was evicted before dispatch"));
        };
        let input_buffer = &input_entry.buffer;
        let output_size = output_bytes.max(4) as u64;
        let output_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("output"),
            size: output_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: input_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: output_buffer.as_entire_binding(),
            },
        ];
        let uniform_buffer = if let Some(bytes) = uniform {
            let mut padded = bytes.to_vec();
            while padded.len() < 32 {
                padded.push(0);
            }
            Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("uniform"),
                contents: &padded,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            }))
        } else {
            None
        };
        if let Some(buf) = &uniform_buffer {
            entries.push(wgpu::BindGroupEntry {
                binding: 2,
                resource: buf.as_entire_binding(),
            });
        }
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("compute"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: output_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(dispatch[0].max(1), dispatch[1].max(1), dispatch[2].max(1));
        }
        encoder.copy_buffer_to_buffer(&output_buffer, 0, &read, 0, output_size);
        progress::set_compute_total(dispatch[0].max(1) as u64);
        progress::note_dispatch();
        queue.submit(Some(encoder.finish()));
        let slice = read.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        loop {
            device.poll(wgpu::Maintain::Poll);
            progress::pulse();
            match rx.recv_timeout(std::time::Duration::from_millis(80)) {
                Ok(result) => {
                    result?;
                    break;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(anyhow!("GPU readback stopped before the result was ready"));
                }
            }
        }
        progress::set_compute_done(dispatch[0].max(1) as u64);
        if let Some(err) = pollster::block_on(device.pop_error_scope()) {
            return Err(anyhow!("GPU validation failed: {err}"));
        }
        let mapped = slice.get_mapped_range();
        let bytes = mapped[..output_bytes.min(mapped.len())].to_vec();
        drop(mapped);
        read.unmap();
        let _ = input_size;
        Ok(bytes)
    }

    pub fn resident_stats(&self) -> (usize, usize, usize) {
        self.resident.stats()
    }

    pub fn has_resident(&self, key: &str) -> bool {
        self.resident.contains(key)
    }
}

fn preferred_backends() -> wgpu::Backends {
    if cfg!(windows) {
        wgpu::Backends::DX12
    } else if cfg!(target_os = "macos") {
        wgpu::Backends::METAL
    } else {
        wgpu::Backends::VULKAN | wgpu::Backends::GL
    }
}

pub fn gpu_summary_line() -> String {
    let gpu = global_gpu();
    gpu.as_ref()
        .map(|g| g.summary_line())
        .unwrap_or_else(|| "GPU: CPU fallback".into())
}

pub fn bytes_from_i32(values: &[i32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn i32_from_bytes(bytes: &[u8]) -> Vec<i32> {
    bytes
        .chunks_exact(4)
        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

static GPU: Mutex<Option<GpuCompute>> = Mutex::new(None);
static GPU_SNAPSHOT: Mutex<(bool, Option<String>)> = Mutex::new((false, None));

pub fn global_gpu() -> std::sync::MutexGuard<'static, Option<GpuCompute>> {
    let mut guard = GPU.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        *guard = Some(GpuCompute::new());
        if let Some(gpu) = guard.as_ref() {
            if let Ok(mut snapshot) = GPU_SNAPSHOT.lock() {
                *snapshot = (
                    gpu.available,
                    if gpu.available {
                        Some(gpu.adapter_name.clone())
                    } else {
                        None
                    },
                );
            }
        }
    }
    guard
}

pub fn disable_gpu(reason: &str) {
    let mut guard = GPU.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some(GpuCompute {
        adapter_name: "CPU fallback".into(),
        backend: "none".into(),
        available: false,
        device: None,
        queue: None,
        pipelines: PipelineCache::new(),
        resident: ResidentCache::new(256 * 1024 * 1024),
    });
    if let Ok(mut snapshot) = GPU_SNAPSHOT.lock() {
        *snapshot = (false, None);
    }
    eprintln!("GPU disabled; falling back to CPU: {reason}");
}

pub fn ensure_gpu() {
    let _guard = global_gpu();
}

pub fn gpu_snapshot() -> (bool, Option<String>) {
    if let Ok(guard) = GPU.try_lock() {
        if let Some(gpu) = guard.as_ref() {
            let snapshot = (
                gpu.available,
                if gpu.available {
                    Some(gpu.adapter_name.clone())
                } else {
                    None
                },
            );
            if let Ok(mut cached) = GPU_SNAPSHOT.lock() {
                *cached = snapshot.clone();
            }
            return snapshot;
        }
    }
    GPU_SNAPSHOT
        .lock()
        .map(|cached| cached.clone())
        .unwrap_or((false, None))
}
