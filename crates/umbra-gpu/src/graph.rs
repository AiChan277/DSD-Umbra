//! Frame render graph (`docs/ARCHITECTURE.md` §6.5, §9.5 ME-1, HR-05).
//!
//! Passes declare virtual image reads and writes in SSA form. [`RenderGraph::compile`]
//! culls dead passes, schedules live passes deterministically in topological order
//! (ties broken by declaration order), computes transient lifetimes, and checks
//! peak aliased memory via [`crate::budget::peak_aliased_bytes`]. Execution uses a
//! single `CommandEncoder` and a single `queue.submit` per frame.

use crate::budget::{self, Lifetime};
use crate::device::GpuDevice;
use crate::error::GpuError;
use crate::pool::{TextureHandle, TextureKey, TexturePool};
use crate::shader_cache::{
    BindGroupLayoutKey, BindingKind, LayoutEntryKey, PipelineLayoutKey, ShaderCache,
};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};
use std::sync::mpsc;

/// Handle to a virtual image node inside a [`RenderGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VirtualImageId(pub usize);

type ExecutionOutput = Result<(TextureHandle, Option<Vec<[f32; 4]>>), GpuError>;

/// Description of a virtual image in the render graph (HR-05 enforces `Rgba32Float`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageDesc {
    pub width: u32,
    pub height: u32,
    pub format: wgpu::TextureFormat,
    pub label: String,
}

impl ImageDesc {
    #[must_use]
    pub fn rgba32f(width: u32, height: u32, label: impl Into<String>) -> Self {
        Self { width, height, format: wgpu::TextureFormat::Rgba32Float, label: label.into() }
    }
}

/// Resource bound to a compute pass slot.
#[derive(Debug, Clone)]
pub enum BindingResourceDesc {
    SampledTexture(VirtualImageId),
    /// Pooled non-virtual input texture (e.g. staged media plane uploaded prior to passes).
    PoolSampledTexture(TextureHandle),
    /// Zero-copy external texture view owned by an [`crate::interop::ImportedYuvFrame`].
    ExternalSampledView(std::sync::Arc<wgpu::TextureView>),
    StorageWriteTexture(VirtualImageId),
    Uniform(Vec<u8>),
}

/// Buffer-to-texture staging copy scheduled before compute passes on the frame's `CommandEncoder`.
#[derive(Debug)]
pub struct BufferToTextureUpload {
    pub buffer: wgpu::Buffer,
    pub bytes_per_row: u32,
    pub rows_per_image: u32,
    pub dst: TextureHandle,
    pub width: u32,
    pub height: u32,
}

/// Binding entry inside a compute pass.
#[derive(Debug, Clone)]
pub struct PassBindingDesc {
    pub group: u32,
    pub binding: u32,
    pub resource: BindingResourceDesc,
}

/// Compute pass declaration.
#[derive(Debug, Clone)]
pub struct ComputePassDesc {
    pub name: String,
    pub shader_path: String,
    pub entry_point: String,
    pub dispatch: [u32; 3],
    pub bindings: Vec<PassBindingDesc>,
}

/// Deterministic compilation plan produced by [`RenderGraph::compile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledGraph {
    /// Scheduled pass indices (in original `RenderGraph` declaration index).
    pub order: Vec<usize>,
    /// Virtual image lifetime `[first_topo_pass, last_topo_pass]` per virtual image, if used.
    pub lifetimes: Vec<Option<(usize, usize)>>,
    /// Peak aliased texture bytes across the scheduled passes (`budget::peak_aliased_bytes`).
    pub peak_bytes: u64,
}

/// Directed acyclic render graph for one frame.
#[derive(Debug, Default)]
pub struct RenderGraph {
    images: Vec<ImageDesc>,
    passes: Vec<ComputePassDesc>,
    uploads: Vec<BufferToTextureUpload>,
    external_syncs: Vec<std::sync::Arc<dyn crate::interop::InteropSubmitGuard>>,
}

impl RenderGraph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a zero-copy external resource sync + lifetime guard executed around `submit` (`ARCH §9.1`).
    pub fn add_external_submit_guard(
        &mut self,
        guard: std::sync::Arc<dyn crate::interop::InteropSubmitGuard>,
    ) {
        self.external_syncs.push(guard);
    }

    /// Declare a virtual `Rgba32Float` image node (HR-05 rejects other formats).
    pub fn create_image(&mut self, desc: ImageDesc) -> Result<VirtualImageId, GpuError> {
        if desc.format != wgpu::TextureFormat::Rgba32Float {
            return Err(GpuError::InvalidGraph(format!(
                "HR-05 violation: virtual image '{}' has format {:?}, expected Rgba32Float",
                desc.label, desc.format
            )));
        }
        if desc.width == 0 || desc.height == 0 {
            return Err(GpuError::InvalidGraph(format!(
                "virtual image '{}' has zero dimension {}x{}",
                desc.label, desc.width, desc.height
            )));
        }
        let id = VirtualImageId(self.images.len());
        self.images.push(desc);
        Ok(id)
    }

    /// Enqueue a 256-byte-aligned staging buffer upload onto the frame's `CommandEncoder`.
    pub fn add_texture_upload(&mut self, upload: BufferToTextureUpload) {
        self.uploads.push(upload);
    }

    /// Add a compute pass to the graph.
    pub fn add_compute_pass(&mut self, pass: ComputePassDesc) -> Result<usize, GpuError> {
        if pass.dispatch.contains(&0) {
            return Err(GpuError::InvalidGraph(format!(
                "pass '{}' has zero workgroup dispatch {:?}",
                pass.name, pass.dispatch
            )));
        }
        for b in &pass.bindings {
            match b.resource {
                BindingResourceDesc::SampledTexture(id)
                | BindingResourceDesc::StorageWriteTexture(id) => {
                    if id.0 >= self.images.len() {
                        return Err(GpuError::InvalidGraph(format!(
                            "pass '{}' references unknown VirtualImageId({})",
                            pass.name, id.0
                        )));
                    }
                }
                BindingResourceDesc::PoolSampledTexture(_)
                | BindingResourceDesc::ExternalSampledView(_) => {}
                BindingResourceDesc::Uniform(ref data) => {
                    if data.is_empty() {
                        return Err(GpuError::InvalidGraph(format!(
                            "pass '{}' has empty uniform buffer at group {} binding {}",
                            pass.name, b.group, b.binding
                        )));
                    }
                }
            }
        }
        let idx = self.passes.len();
        self.passes.push(pass);
        Ok(idx)
    }

    #[must_use]
    pub fn image_desc(&self, id: VirtualImageId) -> Option<&ImageDesc> {
        self.images.get(id.0)
    }

    /// Validate, cull unreachable passes, schedule topologically, and compute lifetimes.
    pub fn compile(&self, output: VirtualImageId) -> Result<CompiledGraph, GpuError> {
        if output.0 >= self.images.len() {
            return Err(GpuError::InvalidGraph(format!(
                "output VirtualImageId({}) out of range",
                output.0
            )));
        }
        let num_images = self.images.len();
        let num_passes = self.passes.len();

        let mut writer_of: Vec<Option<usize>> = vec![None; num_images];
        for (pass_idx, pass) in self.passes.iter().enumerate() {
            let mut reads = Vec::new();
            let mut writes = Vec::new();
            for b in &pass.bindings {
                match b.resource {
                    BindingResourceDesc::SampledTexture(id) => reads.push(id),
                    BindingResourceDesc::StorageWriteTexture(id) => {
                        if let Some(prev) = writer_of[id.0] {
                            return Err(GpuError::InvalidGraph(format!(
                                "virtual image '{}' written by multiple passes ({prev} and {pass_idx})",
                                self.images[id.0].label
                            )));
                        }
                        writer_of[id.0] = Some(pass_idx);
                        writes.push(id);
                    }
                    BindingResourceDesc::Uniform(_)
                    | BindingResourceDesc::PoolSampledTexture(_)
                    | BindingResourceDesc::ExternalSampledView(_) => {}
                }
            }
            for w in writes {
                if reads.contains(&w) {
                    return Err(GpuError::InvalidGraph(format!(
                        "GV-2 violation: pass '{}' reads and writes '{}'",
                        pass.name, self.images[w.0].label
                    )));
                }
            }
        }

        let root_pass = writer_of[output.0].ok_or_else(|| {
            GpuError::InvalidGraph(format!(
                "output image '{}' has no producing pass",
                self.images[output.0].label
            ))
        })?;

        // Build full DAG adjacency (producer -> consumers) and check cycles on live subgraph.
        let mut deps: Vec<Vec<usize>> = vec![Vec::new(); num_passes];
        let mut consumers: Vec<Vec<usize>> = vec![Vec::new(); num_passes];
        for (pass_idx, pass) in self.passes.iter().enumerate() {
            for b in &pass.bindings {
                if let BindingResourceDesc::SampledTexture(id) = b.resource {
                    let prod = writer_of[id.0].ok_or_else(|| {
                        GpuError::InvalidGraph(format!(
                            "pass '{}' reads '{}' which has no producer",
                            pass.name, self.images[id.0].label
                        ))
                    })?;
                    if !deps[pass_idx].contains(&prod) {
                        deps[pass_idx].push(prod);
                        consumers[prod].push(pass_idx);
                    }
                }
            }
        }

        // Cull passes that do not contribute to `output`.
        let mut live = vec![false; num_passes];
        let mut queue = VecDeque::new();
        live[root_pass] = true;
        queue.push_back(root_pass);
        while let Some(p) = queue.pop_front() {
            for &d in &deps[p] {
                if !live[d] {
                    live[d] = true;
                    queue.push_back(d);
                }
            }
        }

        // Deterministic Kahn's topological sort breaking ties by declaration index.
        let mut indegree = vec![0usize; num_passes];
        let mut live_count = 0usize;
        let mut ready = BinaryHeap::new();
        for p in 0..num_passes {
            if !live[p] {
                continue;
            }
            live_count += 1;
            indegree[p] = deps[p].iter().filter(|&&d| live[d]).count();
            if indegree[p] == 0 {
                ready.push(Reverse(p));
            }
        }

        let mut order = Vec::with_capacity(live_count);
        while let Some(Reverse(p)) = ready.pop() {
            order.push(p);
            for &c in &consumers[p] {
                if live[c] {
                    indegree[c] -= 1;
                    if indegree[c] == 0 {
                        ready.push(Reverse(c));
                    }
                }
            }
        }
        if order.len() != live_count {
            return Err(GpuError::InvalidGraph("cycle detected in render graph".to_owned()));
        }

        // Compute lifetimes `[first_topo_pass, last_topo_pass]`.
        let mut topo_of = vec![0usize; num_passes];
        for (topo_idx, &pass_idx) in order.iter().enumerate() {
            topo_of[pass_idx] = topo_idx;
        }
        let mut lifetimes: Vec<Option<(usize, usize)>> = vec![None; num_images];
        for (topo_idx, &pass_idx) in order.iter().enumerate() {
            for b in &self.passes[pass_idx].bindings {
                match b.resource {
                    BindingResourceDesc::StorageWriteTexture(id) => {
                        let slot = &mut lifetimes[id.0];
                        *slot = Some(match *slot {
                            Some((f, l)) => (f.min(topo_idx), l.max(topo_idx)),
                            None => (topo_idx, topo_idx),
                        });
                    }
                    BindingResourceDesc::SampledTexture(id) => {
                        let prod_topo = writer_of[id.0].map_or(topo_idx, |p| topo_of[p]);
                        let slot = &mut lifetimes[id.0];
                        *slot = Some(match *slot {
                            Some((f, l)) => (f.min(prod_topo), l.max(topo_idx)),
                            None => (prod_topo, topo_idx),
                        });
                    }
                    BindingResourceDesc::Uniform(_)
                    | BindingResourceDesc::PoolSampledTexture(_)
                    | BindingResourceDesc::ExternalSampledView(_) => {}
                }
            }
        }
        // Keep the requested output alive past the final scheduled pass.
        if let Some((first, last)) = lifetimes[output.0] {
            lifetimes[output.0] = Some((first, last.max(order.len())));
        }

        let budget_lifetimes: Vec<Lifetime> = lifetimes
            .iter()
            .enumerate()
            .filter_map(|(img_idx, lt)| {
                lt.map(|(first, last)| Lifetime {
                    first,
                    last,
                    bytes: budget::texture_bytes(
                        self.images[img_idx].width,
                        self.images[img_idx].height,
                    ),
                })
            })
            .collect();
        let peak_bytes = budget::peak_aliased_bytes(&budget_lifetimes);

        Ok(CompiledGraph { order, lifetimes, peak_bytes })
    }

    /// Execute the graph in one submit, leaving the `output` texture leased in `pool`.
    pub fn execute(
        &self,
        gpu: &GpuDevice,
        pool: &mut TexturePool,
        shaders: &mut ShaderCache,
        output: VirtualImageId,
    ) -> Result<TextureHandle, GpuError> {
        let (handle, _) = self.execute_inner(gpu, pool, shaders, output, false)?;
        Ok(handle)
    }

    /// Execute the graph and read back the `output` `Rgba32Float` pixels in **one submit**.
    pub fn execute_and_readback_rgba32f(
        &self,
        gpu: &GpuDevice,
        pool: &mut TexturePool,
        shaders: &mut ShaderCache,
        output: VirtualImageId,
    ) -> Result<Vec<[f32; 4]>, GpuError> {
        let (handle, maybe_pixels) = self.execute_inner(gpu, pool, shaders, output, true)?;
        pool.release(handle);
        maybe_pixels.ok_or_else(|| GpuError::Readback("missing readback buffer".to_owned()))
    }

    /// Execute the graph, keep `output` leased in `pool`, and return its pixels too.
    pub fn execute_keep_and_readback_rgba32f(
        &self,
        gpu: &GpuDevice,
        pool: &mut TexturePool,
        shaders: &mut ShaderCache,
        output: VirtualImageId,
    ) -> Result<(TextureHandle, Vec<[f32; 4]>), GpuError> {
        let (handle, maybe_pixels) = self.execute_inner(gpu, pool, shaders, output, true)?;
        let pixels =
            maybe_pixels.ok_or_else(|| GpuError::Readback("missing readback buffer".to_owned()))?;
        Ok((handle, pixels))
    }

    fn execute_inner(
        &self,
        gpu: &GpuDevice,
        pool: &mut TexturePool,
        shaders: &mut ShaderCache,
        output: VirtualImageId,
        readback: bool,
    ) -> ExecutionOutput {
        gpu.check_health()?;
        let compiled = self.compile(output)?;
        let device = gpu.device();

        // Interval-based physical texture assignment across scheduled passes (ME-1).
        let num_passes = compiled.order.len();
        let mut image_handles: Vec<Option<TextureHandle>> = vec![None; self.images.len()];
        let mut active_by_end: Vec<(usize, TextureHandle)> = Vec::new();

        for t in 0..num_passes {
            // Release images whose last pass was `t - 1` (`last + 1 == t`) so pass `t` can reuse them.
            let mut i = 0;
            while i < active_by_end.len() {
                if active_by_end[i].0 + 1 == t {
                    let (_, handle) = active_by_end.swap_remove(i);
                    pool.release(handle);
                } else {
                    i += 1;
                }
            }
            for (img_idx, lt) in compiled.lifetimes.iter().enumerate() {
                if let Some((first, last)) = *lt
                    && first == t
                {
                    let desc = &self.images[img_idx];
                    let handle = pool.acquire(
                        device,
                        TextureKey::rgba32f(desc.width, desc.height),
                        &desc.label,
                    )?;
                    image_handles[img_idx] = Some(handle);
                    if last < num_passes {
                        active_by_end.push((last, handle));
                    }
                }
            }
        }
        for (_, handle) in active_by_end {
            pool.release(handle);
        }

        let output_handle = image_handles[output.0].ok_or_else(|| {
            GpuError::InvalidGraph("output virtual image was not allocated".to_owned())
        })?;

        // Pack all pass uniforms into one uniform buffer aligned to device limits.
        let align = device.limits().min_uniform_buffer_offset_alignment.max(256) as usize;
        let mut uniform_blob = Vec::<u8>::new();
        let mut pass_uniform_slices: Vec<Vec<(u32, u32, u64, u64)>> =
            Vec::with_capacity(num_passes);
        for &pass_idx in &compiled.order {
            let mut entries = Vec::new();
            for b in &self.passes[pass_idx].bindings {
                if let BindingResourceDesc::Uniform(data) = &b.resource {
                    let padded_offset = uniform_blob.len().div_ceil(align) * align;
                    uniform_blob.resize(padded_offset, 0);
                    let start = uniform_blob.len() as u64;
                    uniform_blob.extend_from_slice(data);
                    entries.push((b.group, b.binding, start, data.len() as u64));
                }
            }
            pass_uniform_slices.push(entries);
        }

        let uniform_buffer = if uniform_blob.is_empty() {
            None
        } else {
            // Pad total buffer to 16-byte multiple for copy_buffer / shader alignment.
            let padded_len = uniform_blob.len().div_ceil(16) * 16;
            uniform_blob.resize(padded_len, 0);
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("umbra-graph-uniforms"),
                size: uniform_blob.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue().write_buffer(&buf, 0, &uniform_blob);
            Some(buf)
        };

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("umbra-render-graph"),
        });

        for u in &self.uploads {
            let dst_tex = pool.get(u.dst).ok_or_else(|| {
                GpuError::InvalidGraph(
                    "missing destination texture handle for staging upload".to_owned(),
                )
            })?;
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &u.buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(u.bytes_per_row),
                        rows_per_image: Some(u.rows_per_image),
                    },
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &dst_tex.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d { width: u.width, height: u.height, depth_or_array_layers: 1 },
            );
        }

        for (topo_idx, &pass_idx) in compiled.order.iter().enumerate() {
            let pass = &self.passes[pass_idx];
            let layout_key = build_pipeline_layout_key(&pass.bindings)?;
            let (pipeline, bg_layouts) = shaders.get_or_create_compute_pipeline(
                device,
                &pass.shader_path,
                &pass.entry_point,
                &layout_key,
            )?;

            // Group bindings by group index so we construct BindGroups in `0..groups` order.
            let mut grouped: BTreeMap<u32, Vec<&PassBindingDesc>> = BTreeMap::new();
            for b in &pass.bindings {
                grouped.entry(b.group).or_default().push(b);
            }
            let mut bind_groups = Vec::with_capacity(grouped.len());
            for (group_idx, entries) in grouped {
                let mut bg_entries = Vec::with_capacity(entries.len());
                for b in entries {
                    let resource = match &b.resource {
                        BindingResourceDesc::SampledTexture(id)
                        | BindingResourceDesc::StorageWriteTexture(id) => {
                            let h = image_handles[id.0].ok_or_else(|| {
                                GpuError::InvalidGraph(format!(
                                    "missing physical texture for '{}'",
                                    self.images[id.0].label
                                ))
                            })?;
                            let tex = pool.get(h).ok_or_else(|| {
                                GpuError::InvalidGraph(
                                    "released physical handle in graph".to_owned(),
                                )
                            })?;
                            wgpu::BindingResource::TextureView(&tex.view)
                        }
                        BindingResourceDesc::PoolSampledTexture(h) => {
                            let tex = pool.get(*h).ok_or_else(|| {
                                GpuError::InvalidGraph(
                                    "missing or released pooled texture handle in graph".to_owned(),
                                )
                            })?;
                            wgpu::BindingResource::TextureView(&tex.view)
                        }
                        BindingResourceDesc::ExternalSampledView(view) => {
                            wgpu::BindingResource::TextureView(view.as_ref())
                        }
                        BindingResourceDesc::Uniform(_) => {
                            let buf = uniform_buffer.as_ref().ok_or_else(|| {
                                GpuError::InvalidGraph("missing uniform buffer".to_owned())
                            })?;
                            let (_, _, offset, size) = pass_uniform_slices[topo_idx]
                                .iter()
                                .copied()
                                .find(|(g, bind, _, _)| *g == b.group && *bind == b.binding)
                                .ok_or_else(|| {
                                    GpuError::InvalidGraph("missing uniform slice".to_owned())
                                })?;
                            let nz = std::num::NonZeroU64::new(size).ok_or_else(|| {
                                GpuError::InvalidGraph("zero-size uniform buffer".to_owned())
                            })?;
                            wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: buf,
                                offset,
                                size: Some(nz),
                            })
                        }
                    };
                    bg_entries.push(wgpu::BindGroupEntry { binding: b.binding, resource });
                }
                let bgl = bg_layouts.get(group_idx as usize).ok_or_else(|| {
                    GpuError::InvalidGraph(format!(
                        "non-contiguous bind group {group_idx} in pass '{}'",
                        pass.name
                    ))
                })?;
                bind_groups.push((
                    group_idx,
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some(&pass.name),
                        layout: bgl,
                        entries: &bg_entries,
                    }),
                ));
            }

            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(&pass.name),
                timestamp_writes: None,
            });
            cpass.set_pipeline(&pipeline);
            for (group_idx, bg) in &bind_groups {
                cpass.set_bind_group(*group_idx, bg, &[]);
            }
            cpass.dispatch_workgroups(pass.dispatch[0], pass.dispatch[1], pass.dispatch[2]);
        }

        let readback_info = if readback {
            let out_desc = &self.images[output.0];
            let out_tex = pool
                .get(output_handle)
                .ok_or_else(|| GpuError::Readback("missing output texture".to_owned()))?;
            let unpadded = out_desc.width * 16;
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded = unpadded.div_ceil(align) * align;
            let total_bytes = u64::from(padded) * u64::from(out_desc.height);
            let staging = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("umbra-readback-staging"),
                size: total_bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &out_tex.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(out_desc.height),
                    },
                },
                wgpu::Extent3d {
                    width: out_desc.width,
                    height: out_desc.height,
                    depth_or_array_layers: 1,
                },
            );
            Some((staging, out_desc.width, out_desc.height, unpadded as usize, padded as usize))
        } else {
            None
        };

        for guard in &self.external_syncs {
            guard.prepare_submit(gpu)?;
        }
        gpu.queue().submit(std::iter::once(encoder.finish()));
        if !self.external_syncs.is_empty() {
            let held_syncs = self.external_syncs.clone();
            gpu.queue().on_submitted_work_done(move || drop(held_syncs));
        }

        let pixels = if let Some((staging, width, height, unpadded, padded)) = readback_info {
            let (tx, rx) = mpsc::channel();
            staging.slice(..).map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|e| GpuError::Readback(format!("device poll failed: {e}")))?;
            rx.recv()
                .map_err(|e| GpuError::Readback(format!("map channel closed: {e}")))?
                .map_err(|e| GpuError::Readback(format!("buffer map failed: {e}")))?;

            let mapped = staging
                .slice(..)
                .get_mapped_range()
                .map_err(|e| GpuError::Readback(format!("get_mapped_range failed: {e}")))?;
            let mut out = Vec::with_capacity(width as usize * height as usize);
            for y in 0..height as usize {
                let row = &mapped[y * padded..y * padded + unpadded];
                let floats: &[f32] = bytemuck::cast_slice(row);
                let (pixels_chunked, _) = floats.as_chunks::<4>();
                for px in pixels_chunked {
                    out.push(*px);
                }
            }
            drop(mapped);
            staging.unmap();
            Some(out)
        } else {
            None
        };

        gpu.check_health()?;
        Ok((output_handle, pixels))
    }

    /// Blit a pooled `Rgba32Float` display image onto a caller-owned `Rgba8Unorm` storage view
    /// using `color/viewer_blit.wgsl` (`ARCH 7`, `GV-5`).
    pub fn blit_handle_to_rgba8_storage(
        gpu: &GpuDevice,
        pool: &TexturePool,
        shaders: &mut ShaderCache,
        src_handle: TextureHandle,
        dst_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        gpu.check_health()?;
        if width == 0 || height == 0 {
            return Err(GpuError::InvalidGraph("zero-size viewer blit target".to_owned()));
        }
        let src_tex = pool.get(src_handle).ok_or_else(|| {
            GpuError::InvalidGraph("missing source handle for viewer blit".to_owned())
        })?;
        let layout_key = vec![vec![
            LayoutEntryKey { binding: 0, kind: BindingKind::SampledTexture2d },
            LayoutEntryKey { binding: 1, kind: BindingKind::StorageWriteRgba8Unorm },
        ]];
        let (pipeline, bg_layouts) = shaders.get_or_create_compute_pipeline(
            gpu.device(),
            "color/viewer_blit.wgsl",
            "cs_main",
            &layout_key,
        )?;
        let bg = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("umbra-viewer-blit-bg"),
            layout: &bg_layouts[0],
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_tex.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(dst_view),
                },
            ],
        });
        let mut encoder = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("umbra-viewer-blit-encoder"),
        });
        {
            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("umbra-viewer-blit-pass"),
                timestamp_writes: None,
            });
            cpass.set_pipeline(&pipeline);
            cpass.set_bind_group(0, &bg, &[]);
            cpass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        }
        gpu.queue().submit(std::iter::once(encoder.finish()));
        gpu.check_health()?;
        Ok(())
    }
}

fn build_pipeline_layout_key(bindings: &[PassBindingDesc]) -> Result<PipelineLayoutKey, GpuError> {
    let mut groups: BTreeMap<u32, BindGroupLayoutKey> = BTreeMap::new();
    for b in bindings {
        let kind = match b.resource {
            BindingResourceDesc::SampledTexture(_)
            | BindingResourceDesc::PoolSampledTexture(_)
            | BindingResourceDesc::ExternalSampledView(_) => BindingKind::SampledTexture2d,
            BindingResourceDesc::StorageWriteTexture(_) => BindingKind::StorageWriteRgba32f,
            BindingResourceDesc::Uniform(_) => BindingKind::UniformBuffer,
        };
        groups.entry(b.group).or_default().push(LayoutEntryKey { binding: b.binding, kind });
    }
    let expected = groups.len() as u32;
    for (idx, g) in groups.keys().enumerate() {
        if *g != idx as u32 {
            return Err(GpuError::InvalidGraph(format!(
                "bind groups must be dense 0..{expected}, found group {g}"
            )));
        }
    }
    Ok(groups
        .into_values()
        .map(|mut v| {
            v.sort_by_key(|e| e.binding);
            v
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_pass(name: &str, reads: &[VirtualImageId], write: VirtualImageId) -> ComputePassDesc {
        let mut bindings = Vec::new();
        for (i, &r) in reads.iter().enumerate() {
            bindings.push(PassBindingDesc {
                group: 0,
                binding: i as u32,
                resource: BindingResourceDesc::SampledTexture(r),
            });
        }
        bindings.push(PassBindingDesc {
            group: 0,
            binding: reads.len() as u32,
            resource: BindingResourceDesc::StorageWriteTexture(write),
        });
        ComputePassDesc {
            name: name.to_owned(),
            shader_path: "compositing/generator.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [1, 1, 1],
            bindings,
        }
    }

    #[test]
    fn compile_culls_dead_passes_and_aliases_serial_chain() -> Result<(), GpuError> {
        let mut g = RenderGraph::new();
        let a = g.create_image(ImageDesc::rgba32f(1920, 1080, "a"))?;
        let b = g.create_image(ImageDesc::rgba32f(1920, 1080, "b"))?;
        let c = g.create_image(ImageDesc::rgba32f(1920, 1080, "c"))?;
        let dead = g.create_image(ImageDesc::rgba32f(1920, 1080, "dead"))?;

        // Declare passes out of order; dead pass must be culled.
        g.add_compute_pass(dummy_pass("dead_pass", &[], dead))?;
        g.add_compute_pass(dummy_pass("make_b", &[a], b))?;
        g.add_compute_pass(dummy_pass("make_a", &[], a))?;
        g.add_compute_pass(dummy_pass("make_c", &[b], c))?;

        let compiled = g.compile(c)?;
        assert_eq!(compiled.order, vec![2, 1, 3]);
        assert_eq!(compiled.peak_bytes, 2 * budget::texture_bytes(1920, 1080));
        Ok(())
    }

    #[test]
    fn compile_rejects_non_rgba32f_and_cycles() -> Result<(), GpuError> {
        let mut g = RenderGraph::new();
        let bad = ImageDesc {
            width: 64,
            height: 64,
            format: wgpu::TextureFormat::Rgba8Unorm,
            label: "bad".to_owned(),
        };
        assert!(g.create_image(bad).is_err());

        let a = g.create_image(ImageDesc::rgba32f(64, 64, "a"))?;
        let b = g.create_image(ImageDesc::rgba32f(64, 64, "b"))?;
        g.add_compute_pass(dummy_pass("p0", &[b], a))?;
        g.add_compute_pass(dummy_pass("p1", &[a], b))?;
        assert!(g.compile(b).is_err());
        Ok(())
    }
}
