//! Pooled GPU texture allocator with frame-scoped leases and VRAM budget
//! enforcement (`docs/ARCHITECTURE.md` §6.2, §6.5, §9.3, §9.5 ME-1/ME-2/ME-10).

use crate::budget;
use crate::device::GpuDevice;
use crate::error::GpuError;
use crate::memory::{GpuTexture, MemPool};
use slotmap::{SlotMap, new_key_type};

new_key_type! {
    /// Handle to a physical texture owned by [`TexturePool`].
    pub struct TextureHandle;
}

/// Default usages for `Rgba32Float` render-graph pipeline textures.
/// Note: `RENDER_ATTACHMENT` is omitted because WebGPU core `rgba32float` is
/// compute/storage only (ARCH §6.1.1 GV-2, §6.3).
pub const PIPELINE_TEXTURE_USAGES: wgpu::TextureUsages = wgpu::TextureUsages::TEXTURE_BINDING
    .union(wgpu::TextureUsages::STORAGE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::COPY_DST);

/// Pool lookup key: size, format and usage flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureKey {
    pub width: u32,
    pub height: u32,
    pub format: wgpu::TextureFormat,
    pub usages: wgpu::TextureUsages,
}

impl TextureKey {
    /// Standard scene-referred `Rgba32Float` storage + sampled texture key.
    #[must_use]
    pub const fn rgba32f(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            format: wgpu::TextureFormat::Rgba32Float,
            usages: PIPELINE_TEXTURE_USAGES,
        }
    }

    /// Planar/packed sampled media input texture key (`TEXTURE_BINDING | COPY_DST`, `ARCH §9.1`).
    #[must_use]
    pub const fn plane(width: u32, height: u32, format: wgpu::TextureFormat) -> Self {
        Self {
            width,
            height,
            format,
            usages: wgpu::TextureUsages::TEXTURE_BINDING.union(wgpu::TextureUsages::COPY_DST),
        }
    }
}

/// Physical GPU texture plus cached view held in [`TexturePool`].
#[derive(Debug)]
pub struct PooledTexture {
    pub texture: GpuTexture,
    pub view: wgpu::TextureView,
    pub key: TextureKey,
    pub bytes: u64,
    pub label: String,
    leased: bool,
    frame_scoped: bool,
    last_used_frame: u64,
}

/// Snapshot of pool memory and reuse counters (ME-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PoolStats {
    pub budget_bytes: u64,
    pub allocated_bytes: u64,
    pub live_bytes: u64,
    pub peak_live_bytes: u64,
    pub total_allocations: u64,
    pub frame_allocations: u64,
    pub frame_reuses: u64,
    pub texture_count: usize,
    pub free_count: usize,
}

/// Pool of GPU textures keyed by `(width, height, format, usages)`.
#[derive(Debug)]
pub struct TexturePool {
    textures: SlotMap<TextureHandle, PooledTexture>,
    mem_pool: MemPool,
    budget_bytes: u64,
    allocated_bytes: u64,
    live_bytes: u64,
    peak_live_bytes: u64,
    total_allocations: u64,
    frame_allocations: u64,
    frame_reuses: u64,
    frame_index: u64,
}

impl TexturePool {
    /// Create a texture pool capped at `budget_bytes`.
    #[must_use]
    pub fn new(budget_bytes: u64) -> Self {
        Self::for_pool(MemPool::RenderGraph, budget_bytes)
    }

    /// Create a texture pool whose textures are accounted in ledger pool `mem_pool`.
    #[must_use]
    pub fn for_pool(mem_pool: MemPool, budget_bytes: u64) -> Self {
        Self {
            textures: SlotMap::with_key(),
            mem_pool,
            budget_bytes,
            allocated_bytes: 0,
            live_bytes: 0,
            peak_live_bytes: 0,
            total_allocations: 0,
            frame_allocations: 0,
            frame_reuses: 0,
            frame_index: 0,
        }
    }

    /// Update the VRAM budget and evict unused textures if currently over budget.
    pub fn set_budget(&mut self, budget_bytes: u64) {
        self.budget_bytes = budget_bytes;
        self.evict_free_until(0);
    }

    /// Start a new render frame: resets per-frame allocation and reuse counters.
    pub fn begin_frame(&mut self) {
        self.frame_index = self.frame_index.saturating_add(1);
        self.frame_allocations = 0;
        self.frame_reuses = 0;
    }

    /// Acquire a frame-scoped texture lease matching `key`. Reuses an idle
    /// matching texture if one exists; otherwise allocates within budget.
    pub fn acquire(
        &mut self,
        gpu: &GpuDevice,
        key: TextureKey,
        label: &str,
    ) -> Result<TextureHandle, GpuError> {
        self.acquire_inner(gpu, key, label, true)
    }

    /// Acquire a texture that remains leased across `end_frame()` until explicitly released.
    pub fn acquire_persistent(
        &mut self,
        gpu: &GpuDevice,
        key: TextureKey,
        label: &str,
    ) -> Result<TextureHandle, GpuError> {
        self.acquire_inner(gpu, key, label, false)
    }

    fn acquire_inner(
        &mut self,
        gpu: &GpuDevice,
        key: TextureKey,
        label: &str,
        frame_scoped: bool,
    ) -> Result<TextureHandle, GpuError> {
        if key.width == 0 || key.height == 0 {
            return Err(GpuError::InvalidGraph(format!(
                "texture '{label}' has zero dimension {}x{}",
                key.width, key.height
            )));
        }

        if let Some((handle, entry)) =
            self.textures.iter_mut().find(|(_, t)| !t.leased && t.key == key)
        {
            entry.leased = true;
            entry.frame_scoped = frame_scoped;
            entry.last_used_frame = self.frame_index;
            entry.label.clear();
            entry.label.push_str(label);
            self.live_bytes += entry.bytes;
            self.peak_live_bytes = self.peak_live_bytes.max(self.live_bytes);
            self.frame_reuses += 1;
            return Ok(handle);
        }

        let bytes = bytes_for_key(key)?;
        if self.allocated_bytes + bytes > self.budget_bytes {
            self.evict_free_until(bytes);
        }
        if self.allocated_bytes + bytes > self.budget_bytes {
            return Err(GpuError::BudgetExceeded {
                requested: bytes,
                allocated: self.allocated_bytes,
                budget: self.budget_bytes,
            });
        }

        // Ledger labels carry the `umbra-` prefix (ME-10); graph image names do not.
        let label = format!("umbra-graph-{label}");
        let texture = gpu.alloc_texture(
            self.mem_pool,
            &wgpu::TextureDescriptor {
                label: Some(&label),
                size: wgpu::Extent3d {
                    width: key.width,
                    height: key.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: key.format,
                usage: key.usages,
                view_formats: &[],
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        self.allocated_bytes += bytes;
        self.live_bytes += bytes;
        self.peak_live_bytes = self.peak_live_bytes.max(self.live_bytes);
        self.total_allocations += 1;
        self.frame_allocations += 1;

        let handle = self.textures.insert(PooledTexture {
            texture,
            view,
            key,
            bytes,
            label: label.to_owned(),
            leased: true,
            frame_scoped,
            last_used_frame: self.frame_index,
        });
        Ok(handle)
    }

    /// Return a texture handle to the pool for reuse (called automatically at
    /// lifetime expiration and `end_frame` for frame-scoped leases).
    pub fn release(&mut self, handle: TextureHandle) {
        if let Some(entry) = self.textures.get_mut(handle)
            && entry.leased
        {
            entry.leased = false;
            entry.frame_scoped = false;
            self.live_bytes = self.live_bytes.saturating_sub(entry.bytes);
        }
    }

    /// End the current frame and return all remaining frame-scoped leases to the free pool.
    pub fn end_frame(&mut self) {
        for (_, entry) in &mut self.textures {
            if entry.leased && entry.frame_scoped {
                entry.leased = false;
                entry.frame_scoped = false;
                self.live_bytes = self.live_bytes.saturating_sub(entry.bytes);
            }
        }
    }

    /// Borrow a pooled texture by handle.
    #[must_use]
    pub fn get(&self, handle: TextureHandle) -> Option<&PooledTexture> {
        self.textures.get(handle)
    }

    /// Drop all pooled textures (for device-loss recovery).
    pub fn clear(&mut self) {
        self.textures.clear();
        self.allocated_bytes = 0;
        self.live_bytes = 0;
    }

    #[must_use]
    pub fn stats(&self) -> PoolStats {
        let free_count = self.textures.values().filter(|t| !t.leased).count();
        PoolStats {
            budget_bytes: self.budget_bytes,
            allocated_bytes: self.allocated_bytes,
            live_bytes: self.live_bytes,
            peak_live_bytes: self.peak_live_bytes,
            total_allocations: self.total_allocations,
            frame_allocations: self.frame_allocations,
            frame_reuses: self.frame_reuses,
            texture_count: self.textures.len(),
            free_count,
        }
    }

    fn evict_free_until(&mut self, needed_headroom: u64) {
        while self.allocated_bytes + needed_headroom > self.budget_bytes {
            let lru = self
                .textures
                .iter()
                .filter(|(_, t)| !t.leased)
                .min_by_key(|(_, t)| t.last_used_frame)
                .map(|(h, _)| h);
            let Some(handle) = lru else { break };
            if let Some(removed) = self.textures.remove(handle) {
                self.allocated_bytes = self.allocated_bytes.saturating_sub(removed.bytes);
            }
        }
    }
}

/// Compute exact byte footprint of a 2D texture key.
pub fn bytes_for_key(key: TextureKey) -> Result<u64, GpuError> {
    if key.format == wgpu::TextureFormat::Rgba32Float {
        return Ok(budget::texture_bytes(key.width, key.height));
    }
    let bpp = u64::from(key.format.block_copy_size(None).ok_or_else(|| {
        GpuError::InvalidGraph(format!("unsupported pooled texture format {:?}", key.format))
    })?);
    Ok(u64::from(key.width) * u64::from(key.height) * bpp)
}
