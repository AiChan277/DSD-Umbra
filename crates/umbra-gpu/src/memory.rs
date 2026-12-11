//! GPU memory ledger (`docs/ARCHITECTURE.md` §9.3, §9.5 ME-10, HR-14).
//!
//! Every GPU buffer and texture Umbra creates goes through [`crate::device::GpuDevice::alloc_buffer`],
//! [`crate::device::GpuDevice::alloc_texture`] or, for textures imported from a hardware decoder,
//! [`MemoryLedger::register`]. Each allocation carries a label and a [`MemPool`]; the ledger keeps
//! the live bytes, peak and budget of every pool, so `umbra-app --mem-report` and Help > Memory show
//! exactly what is alive. Dropping a [`GpuBuffer`] or [`GpuTexture`] removes its entry.
//! `tools/check_gates.py` rejects `create_buffer`, `create_buffer_init` and `create_texture` calls
//! anywhere else in the sources.

use crate::budget::AdapterMemoryBudgets;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Accounting pool of a GPU allocation (`ARCH §9.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MemPool {
    /// Transient `Rgba32Float` render-graph textures and staged media planes (ME-1).
    RenderGraph,
    /// Hardware decode and encode surfaces imported zero-copy, and their copy targets (`ARCH §9.1`, §9.2).
    VideoSurfaces,
    /// ProRes and DNxHR GPU codec buffers (M2-13).
    Codec,
    /// GPU clip and node frame caches, `Rgba16Float` only (ME-2).
    FrameCache,
    /// Upload, uniform and readback staging buffers.
    Staging,
    /// Viewer, UI and diagnostic textures.
    Viewer,
    /// Neural Engine models and tiles (M9).
    Neural,
}

impl MemPool {
    /// Every pool in report order.
    pub const ALL: [Self; 7] = [
        Self::RenderGraph,
        Self::VideoSurfaces,
        Self::Codec,
        Self::FrameCache,
        Self::Staging,
        Self::Viewer,
        Self::Neural,
    ];

    /// Stable name used in `--mem-report` and Help > Memory.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::RenderGraph => "render_graph",
            Self::VideoSurfaces => "video_surfaces",
            Self::Codec => "codec",
            Self::FrameCache => "gpu_frame_cache",
            Self::Staging => "staging",
            Self::Viewer => "viewer_ui",
            Self::Neural => "neural",
        }
    }

    /// Position of this pool in [`Self::ALL`] and in [`MemReport::pools`].
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::RenderGraph => 0,
            Self::VideoSurfaces => 1,
            Self::Codec => 2,
            Self::FrameCache => 3,
            Self::Staging => 4,
            Self::Viewer => 5,
            Self::Neural => 6,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct PoolCounters {
    live_bytes: u64,
    peak_bytes: u64,
    live_count: usize,
    total_allocations: u64,
    budget_bytes: Option<u64>,
}

#[derive(Debug)]
struct Entry {
    pool: MemPool,
    label: String,
    bytes: u64,
}

#[derive(Debug, Default)]
struct LedgerState {
    next_id: u64,
    live: BTreeMap<u64, Entry>,
    pools: [PoolCounters; MemPool::ALL.len()],
    budget_generation: u64,
}

/// Shared, thread-safe ledger of live GPU allocations. Cloning shares the same ledger.
#[derive(Debug, Clone, Default)]
pub struct MemoryLedger {
    state: Arc<Mutex<LedgerState>>,
}

/// One live allocation as listed by [`MemoryLedger::live_allocations`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveAllocation {
    pub pool: MemPool,
    pub label: String,
    pub bytes: u64,
}

/// Per-pool line of a [`MemReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolReport {
    pub pool: MemPool,
    pub live_bytes: u64,
    pub peak_bytes: u64,
    pub budget_bytes: Option<u64>,
    pub live_count: usize,
    pub total_allocations: u64,
}

/// Snapshot of the ledger (ME-10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemReport {
    pub pools: Vec<PoolReport>,
    pub total_live_bytes: u64,
    pub live_allocations: usize,
    pub budget_generation: u64,
}

impl MemoryLedger {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, LedgerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Record a live allocation of `bytes` in `pool`; the entry lives as long as the returned
    /// [`GpuAllocation`]. Used directly only for memory created outside wgpu's allocation calls
    /// (hardware decoder surfaces imported through `wgpu-hal`).
    #[must_use]
    pub fn register(&self, pool: MemPool, label: &str, bytes: u64) -> GpuAllocation {
        let mut st = self.lock();
        let id = st.next_id;
        st.next_id += 1;
        st.live.insert(id, Entry { pool, label: label.to_owned(), bytes });
        let c = &mut st.pools[pool.index()];
        c.live_bytes += bytes;
        c.peak_bytes = c.peak_bytes.max(c.live_bytes);
        c.live_count += 1;
        c.total_allocations += 1;
        GpuAllocation { ledger: self.clone(), id }
    }

    fn unregister(&self, id: u64) {
        let mut st = self.lock();
        if let Some(e) = st.live.remove(&id) {
            let c = &mut st.pools[e.pool.index()];
            c.live_bytes = c.live_bytes.saturating_sub(e.bytes);
            c.live_count = c.live_count.saturating_sub(1);
        }
    }

    /// Set (or clear) the byte budget of `pool` and bump the budget generation, which caches watch
    /// to shrink when the OS budget drops (ME-6).
    pub fn set_budget(&self, pool: MemPool, budget_bytes: Option<u64>) {
        let mut st = self.lock();
        st.pools[pool.index()].budget_bytes = budget_bytes;
        st.budget_generation += 1;
    }

    /// Apply the `ARCH §9.3` budgets derived from the OS budget.
    pub fn apply_budgets(&self, budgets: &AdapterMemoryBudgets) {
        let mut st = self.lock();
        st.pools[MemPool::RenderGraph.index()].budget_bytes = Some(budgets.render_graph_bytes);
        st.pools[MemPool::FrameCache.index()].budget_bytes = Some(budgets.gpu_cache_bytes);
        st.pools[MemPool::Neural.index()].budget_bytes = Some(budgets.neural_bytes);
        st.budget_generation += 1;
    }

    /// Budget of `pool`, if it has one.
    #[must_use]
    pub fn budget(&self, pool: MemPool) -> Option<u64> {
        self.lock().pools[pool.index()].budget_bytes
    }

    /// Counter bumped by every budget change (change notification for pools and caches).
    #[must_use]
    pub fn budget_generation(&self) -> u64 {
        self.lock().budget_generation
    }

    /// Live bytes of `pool`.
    #[must_use]
    pub fn live_bytes(&self, pool: MemPool) -> u64 {
        self.lock().pools[pool.index()].live_bytes
    }

    /// Every live allocation in creation order.
    #[must_use]
    pub fn live_allocations(&self) -> Vec<LiveAllocation> {
        self.lock()
            .live
            .values()
            .map(|e| LiveAllocation { pool: e.pool, label: e.label.clone(), bytes: e.bytes })
            .collect()
    }

    /// Per-pool usage, peak and budget.
    #[must_use]
    pub fn report(&self) -> MemReport {
        let st = self.lock();
        let pools = MemPool::ALL
            .iter()
            .map(|&pool| {
                let c = st.pools[pool.index()];
                PoolReport {
                    pool,
                    live_bytes: c.live_bytes,
                    peak_bytes: c.peak_bytes,
                    budget_bytes: c.budget_bytes,
                    live_count: c.live_count,
                    total_allocations: c.total_allocations,
                }
            })
            .collect::<Vec<_>>();
        MemReport {
            total_live_bytes: pools.iter().map(|p| p.live_bytes).sum(),
            live_allocations: st.live.len(),
            budget_generation: st.budget_generation,
            pools,
        }
    }
}

/// Ledger entry of one live allocation; dropping it removes the entry.
#[derive(Debug)]
pub struct GpuAllocation {
    ledger: MemoryLedger,
    id: u64,
}

impl Drop for GpuAllocation {
    fn drop(&mut self) {
        self.ledger.unregister(self.id);
    }
}

/// A `wgpu::Buffer` accounted in the [`MemoryLedger`]; derefs to the buffer.
#[derive(Debug)]
pub struct GpuBuffer {
    buffer: wgpu::Buffer,
    _alloc: GpuAllocation,
}

impl GpuBuffer {
    pub(crate) fn new(buffer: wgpu::Buffer, alloc: GpuAllocation) -> Self {
        Self { buffer, _alloc: alloc }
    }

    /// The underlying buffer.
    #[must_use]
    pub const fn raw(&self) -> &wgpu::Buffer {
        &self.buffer
    }
}

impl std::ops::Deref for GpuBuffer {
    type Target = wgpu::Buffer;
    fn deref(&self) -> &wgpu::Buffer {
        &self.buffer
    }
}

/// A `wgpu::Texture` accounted in the [`MemoryLedger`]; derefs to the texture.
#[derive(Debug)]
pub struct GpuTexture {
    texture: wgpu::Texture,
    _alloc: GpuAllocation,
}

impl GpuTexture {
    pub(crate) fn new(texture: wgpu::Texture, alloc: GpuAllocation) -> Self {
        Self { texture, _alloc: alloc }
    }

    /// The underlying texture.
    #[must_use]
    pub const fn raw(&self) -> &wgpu::Texture {
        &self.texture
    }

    /// Split into the texture and its ledger entry (for owners that share the texture in an `Arc`).
    #[must_use]
    pub fn into_parts(self) -> (wgpu::Texture, GpuAllocation) {
        (self.texture, self._alloc)
    }
}

impl std::ops::Deref for GpuTexture {
    type Target = wgpu::Texture;
    fn deref(&self) -> &wgpu::Texture {
        &self.texture
    }
}

/// Bytes of one mip level of a 2D texture of `format` (multi-planar formats sum their planes).
#[must_use]
pub fn texture_level_bytes(format: wgpu::TextureFormat, width: u32, height: u32) -> u64 {
    let (w, h) = (u64::from(width), u64::from(height));
    match format {
        wgpu::TextureFormat::NV12 => w * h + w.div_ceil(2) * h.div_ceil(2) * 2,
        wgpu::TextureFormat::P010 => (w * h + w.div_ceil(2) * h.div_ceil(2) * 2) * 2,
        _ => {
            let (bw, bh) = format.block_dimensions();
            let block = u64::from(format.block_copy_size(None).unwrap_or(4));
            w.div_ceil(u64::from(bw)) * h.div_ceil(u64::from(bh)) * block
        }
    }
}

/// Bytes a texture described by `desc` occupies (all mips, layers and samples).
#[must_use]
pub fn texture_desc_bytes(desc: &wgpu::TextureDescriptor<'_>) -> u64 {
    let layers = u64::from(desc.size.depth_or_array_layers.max(1));
    let samples = u64::from(desc.sample_count.max(1));
    let mut total = 0u64;
    for mip in 0..desc.mip_level_count.max(1) {
        let w = (desc.size.width >> mip).max(1);
        let h = (desc.size.height >> mip).max(1);
        total += texture_level_bytes(desc.format, w, h);
    }
    total * layers * samples
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ledger_tracks_live_peak_and_drop() {
        let ledger = MemoryLedger::new();
        let a = ledger.register(MemPool::Codec, "umbra-a", 1000);
        let b = ledger.register(MemPool::Codec, "umbra-b", 500);
        let c = ledger.register(MemPool::Staging, "umbra-c", 64);
        assert_eq!(ledger.live_bytes(MemPool::Codec), 1500);
        drop(a);
        assert_eq!(ledger.live_bytes(MemPool::Codec), 500);
        let r = ledger.report();
        let codec = r.pools.iter().find(|p| p.pool == MemPool::Codec).copied();
        assert_eq!(codec.map(|p| (p.live_bytes, p.peak_bytes, p.live_count)), Some((500, 1500, 1)));
        assert_eq!(r.total_live_bytes, 564);
        assert_eq!(r.live_allocations, 2);
        let sum: u64 = ledger.live_allocations().iter().map(|e| e.bytes).sum();
        assert_eq!(sum, r.total_live_bytes);
        drop((b, c));
        assert_eq!(ledger.report().total_live_bytes, 0);
    }

    #[test]
    fn budgets_bump_generation() {
        let ledger = MemoryLedger::new();
        let g0 = ledger.budget_generation();
        ledger.set_budget(MemPool::FrameCache, Some(1 << 20));
        assert_eq!(ledger.budget(MemPool::FrameCache), Some(1 << 20));
        assert!(ledger.budget_generation() > g0);
    }

    #[test]
    fn texture_bytes_match_formats() {
        let desc = wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 3840, height: 2160, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        assert_eq!(texture_desc_bytes(&desc), 3840 * 2160 * 8);
        assert_eq!(texture_level_bytes(wgpu::TextureFormat::P010, 3840, 2160), 3840 * 2160 * 3);
        assert_eq!(texture_level_bytes(wgpu::TextureFormat::NV12, 1920, 1080), 1920 * 1080 * 3 / 2);
    }
}
