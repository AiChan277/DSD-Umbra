//! Frame caches (`docs/ARCHITECTURE.md` §6.6, §9.3, §9.5 ME-2 and ME-6).
//!
//! * [`GpuFrameCache`] keeps clip and node renders on the GPU as `Rgba16Float` (ME-2: never the
//!   `Rgba32Float` processing format), allocated in [`MemPool::FrameCache`].
//! * [`RamFrameCache`] keeps decoded frames in system RAM as chroma-subsampled YUV planes (never
//!   RGBA float).
//!
//! Both are LRU caches with a byte budget. They follow the ledger's budget for their pool: when the
//! OS budget drops ([`MemoryLedger::budget_generation`] changes) they shrink first (ME-6).

use crate::device::GpuDevice;
use crate::error::GpuError;
use crate::memory::{GpuTexture, MemPool, MemoryLedger, texture_level_bytes};
use crate::shader_cache::{BindingKind, LayoutEntryKey, ShaderCache};
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

/// Storage format of every GPU cache entry (ME-2).
pub const GPU_CACHE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// One cached GPU frame.
#[derive(Debug)]
pub struct GpuCacheEntry {
    texture: GpuTexture,
    view: Arc<wgpu::TextureView>,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    last_use: u64,
    pub pinned: bool,
}

impl GpuCacheEntry {
    /// Sampled view of the cached `Rgba16Float` frame.
    #[must_use]
    pub fn view(&self) -> &Arc<wgpu::TextureView> {
        &self.view
    }

    /// The cached texture.
    #[must_use]
    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }
}

/// Counters of a frame cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheStats {
    pub budget_bytes: u64,
    pub used_bytes: u64,
    pub entries: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub rejected: u64,
}

/// LRU cache of `Rgba16Float` frames on the GPU (clip render cache and node cache, `ARCH §6.6`).
#[derive(Debug)]
pub struct GpuFrameCache<K: Eq + Hash + Clone> {
    entries: HashMap<K, GpuCacheEntry>,
    clock: u64,
    stats: CacheStats,
    budget_generation: Option<u64>,
}

impl<K: Eq + Hash + Clone> GpuFrameCache<K> {
    #[must_use]
    pub fn new(budget_bytes: u64) -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
            stats: CacheStats { budget_bytes, ..CacheStats::default() },
            budget_generation: None,
        }
    }

    #[must_use]
    pub const fn stats(&self) -> CacheStats {
        self.stats
    }

    /// Set the byte budget and evict unpinned LRU entries until the cache fits.
    pub fn set_budget(&mut self, budget_bytes: u64) {
        self.stats.budget_bytes = budget_bytes;
        self.evict_until(0);
    }

    /// Follow the ledger's [`MemPool::FrameCache`] budget; shrinks when it dropped. Returns `true`
    /// when the budget changed.
    pub fn sync_budget(&mut self, ledger: &MemoryLedger) -> bool {
        let generation = ledger.budget_generation();
        if self.budget_generation == Some(generation) {
            return false;
        }
        self.budget_generation = Some(generation);
        match ledger.budget(MemPool::FrameCache) {
            Some(b) if b != self.stats.budget_bytes => {
                self.set_budget(b);
                true
            }
            _ => false,
        }
    }

    /// Look up `key`, marking it most recently used.
    pub fn get(&mut self, key: &K) -> Option<&GpuCacheEntry> {
        self.clock += 1;
        let clock = self.clock;
        match self.entries.get_mut(key) {
            Some(e) => {
                e.last_use = clock;
                self.stats.hits += 1;
                Some(&*e)
            }
            None => {
                self.stats.misses += 1;
                None
            }
        }
    }

    #[must_use]
    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Pin or unpin an entry (pinned entries are never evicted, as Resolve's pinned node cache).
    pub fn set_pinned(&mut self, key: &K, pinned: bool) {
        if let Some(e) = self.entries.get_mut(key) {
            e.pinned = pinned;
        }
    }

    /// Remove every entry.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.stats.used_bytes = 0;
        self.stats.entries = 0;
    }

    /// Store `src` (a sampled `Rgba32Float` view of `width` x `height`) under `key`, converting it
    /// to `Rgba16Float` with `util/cache_store_rgba16f.wgsl`. Evicts LRU entries to make room and
    /// returns `Ok(false)` without caching when the frame cannot fit the budget.
    pub fn insert_from_rgba32f(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        key: K,
        src: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<bool, GpuError> {
        let bytes = texture_level_bytes(GPU_CACHE_FORMAT, width, height);
        if let Some(old) = self.entries.remove(&key) {
            self.stats.used_bytes -= old.bytes;
        }
        self.evict_until(bytes);
        if self.stats.used_bytes + bytes > self.stats.budget_bytes {
            self.stats.rejected += 1;
            self.stats.entries = self.entries.len();
            return Ok(false);
        }
        let texture = gpu.alloc_texture(
            MemPool::FrameCache,
            &wgpu::TextureDescriptor {
                label: Some("umbra-frame-cache"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: GPU_CACHE_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            },
        );
        let view = Arc::new(texture.create_view(&wgpu::TextureViewDescriptor::default()));
        store_rgba16f(gpu, shaders, src, &view, width, height)?;
        self.clock += 1;
        self.entries.insert(
            key,
            GpuCacheEntry {
                texture,
                view,
                width,
                height,
                bytes,
                last_use: self.clock,
                pinned: false,
            },
        );
        self.stats.used_bytes += bytes;
        self.stats.entries = self.entries.len();
        Ok(true)
    }

    fn evict_until(&mut self, headroom: u64) {
        while self.stats.used_bytes + headroom > self.stats.budget_bytes {
            let victim = self
                .entries
                .iter()
                .filter(|(_, e)| !e.pinned)
                .min_by_key(|(_, e)| e.last_use)
                .map(|(k, _)| k.clone());
            let Some(k) = victim else { break };
            if let Some(e) = self.entries.remove(&k) {
                self.stats.used_bytes -= e.bytes;
                self.stats.evictions += 1;
            }
        }
        self.stats.entries = self.entries.len();
    }
}

/// Convert a sampled `Rgba32Float` view into a `Rgba16Float` storage view of the same size.
fn store_rgba16f(
    gpu: &GpuDevice,
    shaders: &mut ShaderCache,
    src: &wgpu::TextureView,
    dst: &wgpu::TextureView,
    width: u32,
    height: u32,
) -> Result<(), GpuError> {
    let layout_key = vec![vec![
        LayoutEntryKey { binding: 0, kind: BindingKind::SampledTexture2d },
        LayoutEntryKey { binding: 1, kind: BindingKind::StorageWriteRgba16Float },
    ]];
    let (pipeline, bg_layouts) = shaders.get_or_create_compute_pipeline(
        gpu.device(),
        "util/cache_store_rgba16f.wgsl",
        "cs_main",
        &layout_key,
    )?;
    let bg = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("umbra-frame-cache-store-bg"),
        layout: &bg_layouts[0],
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(dst) },
        ],
    });
    let mut encoder = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("umbra-frame-cache-store"),
    });
    {
        let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("umbra-frame-cache-store"),
            timestamp_writes: None,
        });
        cpass.set_pipeline(&pipeline);
        cpass.set_bind_group(0, &bg, &[]);
        cpass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }
    gpu.queue().submit(std::iter::once(encoder.finish()));
    gpu.check_health()
}

/// A decoded frame in system RAM as YUV planes (`ARCH §9.3`: compressed YUV, never RGBA float).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RamYuvFrame {
    pub width: u32,
    pub height: u32,
    /// Bits per sample (8 stores one byte per sample, more stores two).
    pub bit_depth: u8,
    /// Horizontal and vertical chroma subsampling shifts (4:2:0 is `(1, 1)`, 4:2:2 is `(1, 0)`).
    pub chroma_shift: (u8, u8),
    /// Y, Cb and Cr planes, tightly packed.
    pub planes: [Vec<u8>; 3],
}

impl RamYuvFrame {
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.planes.iter().map(|p| p.len() as u64).sum()
    }
}

#[derive(Debug)]
struct RamEntry {
    frame: Arc<RamYuvFrame>,
    last_use: u64,
}

/// LRU cache of decoded YUV frames in system RAM (decoded frame cache, `ARCH §6.6`).
#[derive(Debug)]
pub struct RamFrameCache<K: Eq + Hash + Clone> {
    entries: HashMap<K, RamEntry>,
    clock: u64,
    stats: CacheStats,
}

impl<K: Eq + Hash + Clone> RamFrameCache<K> {
    #[must_use]
    pub fn new(budget_bytes: u64) -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
            stats: CacheStats { budget_bytes, ..CacheStats::default() },
        }
    }

    /// Default RAM cache budget of `ARCH §9.3`: 15 % of system RAM (10 % with an integrated GPU).
    #[must_use]
    pub fn default_budget(system_ram_bytes: u64, integrated_gpu: bool) -> u64 {
        let pct = if integrated_gpu { 10 } else { 15 };
        ((u128::from(system_ram_bytes) * pct) / 100) as u64
    }

    #[must_use]
    pub const fn stats(&self) -> CacheStats {
        self.stats
    }

    /// Set the byte budget and evict LRU entries until the cache fits.
    pub fn set_budget(&mut self, budget_bytes: u64) {
        self.stats.budget_bytes = budget_bytes;
        self.evict_until(0);
    }

    /// Look up `key`, marking it most recently used.
    pub fn get(&mut self, key: &K) -> Option<Arc<RamYuvFrame>> {
        self.clock += 1;
        let clock = self.clock;
        if let Some(e) = self.entries.get_mut(key) {
            e.last_use = clock;
            self.stats.hits += 1;
            Some(Arc::clone(&e.frame))
        } else {
            self.stats.misses += 1;
            None
        }
    }

    /// Store a frame, evicting LRU entries; returns `false` when it cannot fit the budget.
    pub fn insert(&mut self, key: K, frame: Arc<RamYuvFrame>) -> bool {
        let bytes = frame.bytes();
        if let Some(old) = self.entries.remove(&key) {
            self.stats.used_bytes -= old.frame.bytes();
        }
        self.evict_until(bytes);
        if self.stats.used_bytes + bytes > self.stats.budget_bytes {
            self.stats.rejected += 1;
            self.stats.entries = self.entries.len();
            return false;
        }
        self.clock += 1;
        self.entries.insert(key, RamEntry { frame, last_use: self.clock });
        self.stats.used_bytes += bytes;
        self.stats.entries = self.entries.len();
        true
    }

    fn evict_until(&mut self, headroom: u64) {
        while self.stats.used_bytes + headroom > self.stats.budget_bytes {
            let victim =
                self.entries.iter().min_by_key(|(_, e)| e.last_use).map(|(k, _)| k.clone());
            let Some(k) = victim else { break };
            if let Some(e) = self.entries.remove(&k) {
                self.stats.used_bytes -= e.frame.bytes();
                self.stats.evictions += 1;
            }
        }
        self.stats.entries = self.entries.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yuv(n: u8) -> Arc<RamYuvFrame> {
        Arc::new(RamYuvFrame {
            width: 16,
            height: 16,
            bit_depth: 10,
            chroma_shift: (1, 1),
            planes: [vec![n; 512], vec![n; 128], vec![n; 128]],
        })
    }

    #[test]
    fn ram_cache_is_lru_with_byte_budget() {
        let mut c = RamFrameCache::new(3 * 768);
        for i in 0..3u8 {
            assert!(c.insert(i, yuv(i)));
        }
        assert!(c.get(&0).is_some()); // 1 is now least recently used
        assert!(c.insert(3, yuv(3)));
        assert!(c.get(&1).is_none());
        assert!(c.get(&0).is_some() && c.get(&2).is_some() && c.get(&3).is_some());
        assert_eq!(c.stats().used_bytes, 3 * 768);
        c.set_budget(768);
        assert_eq!(c.stats().entries, 1);
        assert!(c.get(&3).is_some(), "the most recently used entry survives a shrink");
        assert!(!c.insert(
            9,
            Arc::new(RamYuvFrame { planes: [vec![0; 4096], vec![], vec![]], ..(*yuv(9)).clone() })
        ));
    }

    #[test]
    fn ram_budget_defaults_follow_arch_9_3() {
        assert_eq!(RamFrameCache::<u32>::default_budget(32 << 30, false), (32u64 << 30) * 15 / 100);
        assert_eq!(RamFrameCache::<u32>::default_budget(8 << 30, true), (8u64 << 30) / 10);
    }
}
