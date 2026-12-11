//! `--mem-report` and the Help > Memory panel: per-pool GPU accounting, process RAM, the OS view
//! of video memory and the wgpu allocator cross-check (`ARCHITECTURE.md` 9.3, 9.5 ME-10,
//! `VG-MEM-001`).

use umbra_ffi::{DxgiAdapterMemoryInfo, ProcessMemoryInfo, process_memory_info};
use umbra_gpu::device::GpuDevice;
use umbra_gpu::memory::MemReport;
use umbra_gpu::wgpu;

use crate::hardware;

/// The wgpu allocator's view of device memory, compared with the ledger.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AllocatorSummary {
    /// Sum of all live sub-allocations reported by the backend allocator.
    pub allocated_bytes: u64,
    /// Sum of all memory blocks the allocator reserved.
    pub reserved_bytes: u64,
    /// Allocated bytes not in the ledger (wgpu internals such as zero-init and query buffers);
    /// backend allocators do not all keep resource names, so this is the difference of totals.
    pub untracked_bytes: u64,
    pub allocation_count: usize,
}

/// Targets of `ARCHITECTURE.md` 9.5 ("Memory targets").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemTarget {
    /// Idle app, empty project: <= 350 MB RAM, <= 300 MB VRAM.
    Idle,
    /// 4K UHD timeline, one H.265 10-bit track, playing: <= 1.6 GB VRAM, <= 2.0 GB RAM.
    Playback4k,
}

impl MemTarget {
    /// `(ram_bytes, vram_bytes)` limits (decimal megabytes and gigabytes, as written in 9.5).
    #[must_use]
    pub const fn limits(self) -> (u64, u64) {
        match self {
            Self::Idle => (350_000_000, 300_000_000),
            Self::Playback4k => (2_000_000_000, 1_600_000_000),
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Playback4k => "4k_playback",
        }
    }
}

/// One `--mem-report` snapshot.
#[derive(Debug, Clone)]
pub struct MemSnapshot {
    pub adapter: String,
    pub backend: wgpu::Backend,
    pub ledger: MemReport,
    pub process: ProcessMemoryInfo,
    pub dxgi: DxgiAdapterMemoryInfo,
    pub allocator: Option<AllocatorSummary>,
}

impl MemSnapshot {
    /// Take a snapshot of `gpu` and this process.
    #[must_use]
    pub fn capture(gpu: &GpuDevice) -> Self {
        let (dxgi, _, _) = hardware::query_adapter_memory(gpu.info());
        Self {
            adapter: gpu.info().name.clone(),
            backend: gpu.info().backend,
            ledger: gpu.ledger().report(),
            process: process_memory_info(),
            dxgi,
            allocator: allocator_summary(gpu.device(), gpu.ledger().report().total_live_bytes),
        }
    }

    /// Video memory used by this process as the OS counts it (DXGI local segment current usage);
    /// `None` when the OS did not report it.
    #[must_use]
    pub const fn vram_bytes(&self) -> Option<u64> {
        if self.dxgi.found && self.dxgi.local.queried {
            Some(self.dxgi.local.current_usage_bytes)
        } else {
            None
        }
    }

    /// Resident RAM of this process (working set); `None` when the OS did not report it.
    #[must_use]
    pub const fn ram_bytes(&self) -> Option<u64> {
        if self.process.queried { Some(self.process.working_set_bytes) } else { None }
    }

    /// Check the 9.5 target; `Err` names the exceeded limit. Unreported values fail the check.
    pub fn check_target(&self, target: MemTarget) -> Result<(), String> {
        let (ram_limit, vram_limit) = target.limits();
        let ram = self.ram_bytes().ok_or("process RAM not reported by the OS")?;
        let vram = self.vram_bytes().ok_or("video memory usage not reported by the OS")?;
        let mut errs = Vec::new();
        if ram > ram_limit {
            errs.push(format!("RAM {} > {}", mb(ram), mb(ram_limit)));
        }
        if vram > vram_limit {
            errs.push(format!("VRAM {} > {}", mb(vram), mb(vram_limit)));
        }
        if errs.is_empty() { Ok(()) } else { Err(errs.join(", ")) }
    }

    /// Human-readable report (CLI and Help > Memory).
    #[must_use]
    pub fn to_text(&self) -> String {
        use std::fmt::Write as _;
        let mut s = String::new();
        let _ = writeln!(s, "mem-report: adapter=\"{}\" backend={:?}", self.adapter, self.backend);
        let _ = writeln!(
            s,
            "  {:<16} {:>12} {:>12} {:>12} {:>6} {:>8}",
            "pool", "live", "peak", "budget", "count", "allocs"
        );
        for p in &self.ledger.pools {
            let _ = writeln!(
                s,
                "  {:<16} {:>12} {:>12} {:>12} {:>6} {:>8}",
                p.pool.name(),
                mb(p.live_bytes),
                mb(p.peak_bytes),
                p.budget_bytes.map_or_else(|| "-".to_owned(), mb),
                p.live_count,
                p.total_allocations
            );
        }
        let _ = writeln!(
            s,
            "  ledger_total={} live_allocations={} budget_generation={}",
            mb(self.ledger.total_live_bytes),
            self.ledger.live_allocations,
            self.ledger.budget_generation
        );
        match self.allocator {
            Some(a) => {
                let _ = writeln!(
                    s,
                    "  allocator: allocated={} reserved={} untracked={} allocations={}",
                    mb(a.allocated_bytes),
                    mb(a.reserved_bytes),
                    mb(a.untracked_bytes),
                    a.allocation_count
                );
            }
            None => {
                let _ = writeln!(s, "  allocator: not reported by this backend");
            }
        }
        let opt = |v: Option<u64>| v.map_or_else(|| "n/a".to_owned(), mb);
        let _ = writeln!(
            s,
            "  process: ram_working_set={} ram_peak={} ram_private={} vram_os_usage={} vram_os_budget={}",
            opt(self.ram_bytes()),
            opt(self.process.queried.then_some(self.process.peak_working_set_bytes)),
            opt(self.process.queried.then_some(self.process.private_bytes)),
            opt(self.vram_bytes()),
            opt(self.dxgi.local.queried.then_some(self.dxgi.local.budget_bytes)),
        );
        s
    }

    /// Data of the Help > Memory panel.
    #[must_use]
    pub fn to_panel(&self) -> umbra_ui::hardware::MemoryPanelSnapshot {
        umbra_ui::hardware::MemoryPanelSnapshot {
            pools: self
                .ledger
                .pools
                .iter()
                .map(|p| umbra_ui::hardware::MemoryPoolRow {
                    name: p.pool.name().to_owned(),
                    live_bytes: p.live_bytes,
                    peak_bytes: p.peak_bytes,
                    budget_bytes: p.budget_bytes,
                    live_count: p.live_count,
                })
                .collect(),
            ledger_total_bytes: self.ledger.total_live_bytes,
            ram_working_set_bytes: self.ram_bytes(),
            vram_os_usage_bytes: self.vram_bytes(),
            allocator_untracked_bytes: self.allocator.map(|a| a.untracked_bytes),
        }
    }

    /// Machine-readable report (`--mem-report --json`).
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        let pools: Vec<serde_json::Value> = self
            .ledger
            .pools
            .iter()
            .map(|p| {
                serde_json::json!({
                    "pool": p.pool.name(),
                    "live_bytes": p.live_bytes,
                    "peak_bytes": p.peak_bytes,
                    "budget_bytes": p.budget_bytes,
                    "live_count": p.live_count,
                    "total_allocations": p.total_allocations,
                })
            })
            .collect();
        serde_json::json!({
            "adapter": self.adapter,
            "backend": format!("{:?}", self.backend),
            "pools": pools,
            "ledger_total_bytes": self.ledger.total_live_bytes,
            "live_allocations": self.ledger.live_allocations,
            "allocator": self.allocator.map(|a| serde_json::json!({
                "allocated_bytes": a.allocated_bytes,
                "reserved_bytes": a.reserved_bytes,
                "untracked_bytes": a.untracked_bytes,
                "allocation_count": a.allocation_count,
            })),
            "ram_working_set_bytes": self.ram_bytes(),
            "ram_peak_working_set_bytes": self.process.queried.then_some(self.process.peak_working_set_bytes),
            "ram_private_bytes": self.process.queried.then_some(self.process.private_bytes),
            "vram_os_usage_bytes": self.vram_bytes(),
        })
    }
}

/// Summarise `wgpu::Device::generate_allocator_report` against the ledger total (`None` when the
/// backend has no report). Imported surfaces (FFmpeg decoder textures) are in the ledger but not in
/// the allocator, so they can make the ledger larger than the allocator total.
#[must_use]
pub fn allocator_summary(
    device: &wgpu::Device,
    ledger_total_bytes: u64,
) -> Option<AllocatorSummary> {
    let report = device.generate_allocator_report()?;
    Some(AllocatorSummary {
        allocated_bytes: report.total_allocated_bytes,
        reserved_bytes: report.total_reserved_bytes,
        untracked_bytes: report.total_allocated_bytes.saturating_sub(ledger_total_bytes),
        allocation_count: report.allocations.len(),
    })
}

/// `1234.5 MB` (decimal megabytes, as the 9.5 targets are written).
#[must_use]
pub fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_gpu::GpuRenderer;
    use crate::scenes;
    use std::path::{Path, PathBuf};
    use umbra_gpu::device::GpuConfig;
    use umbra_gpu::memory::MemPool;

    /// Prefix of every Umbra GPU allocation label in the ledger (ME-10).
    const LABEL_PREFIX: &str = "umbra-";

    fn shaders_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders")
    }

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// Scenes of the golden set; the media scene joins when the test media exists.
    fn golden_scenes() -> Vec<(String, umbra_core::project::Project, Option<PathBuf>, i64)> {
        let mut out = Vec::new();
        for name in ["solid_grey", "gradient_over_solid"] {
            if let Ok(p) = scenes::build(name) {
                out.push((name.to_owned(), p, None, 0));
            }
        }
        let media_scene = repo_root().join("tests/scenes/media_testsrc2.umbra");
        let media_file = repo_root().join("target/test-media/prores_hq_10bit.mov");
        if umbra_ffi::media_backend_info().ffmpeg_enabled
            && media_file.is_file()
            && let Ok(p) = umbra_core::io::load(&media_scene)
        {
            let dir = media_scene.parent().map(Path::to_path_buf);
            out.push(("media_testsrc2".to_owned(), p, dir, 47));
        }
        out
    }

    fn bits(px: &[[f32; 4]]) -> Vec<u32> {
        px.iter().flat_map(|p| p.iter().map(|c| c.to_bits())).collect()
    }

    /// VG-MEM-001: per-pool accounting equals the sum of the live allocations, every label is
    /// prefixed, and the backend allocator holds little beyond the ledger.
    #[test]
    fn mem_vg_mem_001_ledger_matches_live_allocations() -> Result<(), Box<dyn std::error::Error>> {
        let mut r = GpuRenderer::new(&GpuConfig::from_env()?, shaders_root())?;
        for (name, project, dir, frame) in golden_scenes() {
            let _ = r.render_frame_rgba32f(&project, frame, dir.as_deref())?;
            let snap = MemSnapshot::capture(r.gpu());
            let live = r.gpu().ledger().live_allocations();
            for p in &snap.ledger.pools {
                let sum: u64 = live.iter().filter(|a| a.pool == p.pool).map(|a| a.bytes).sum();
                let count = live.iter().filter(|a| a.pool == p.pool).count();
                assert_eq!(p.live_bytes, sum, "{name}: pool {} bytes", p.pool.name());
                assert_eq!(p.live_count, count, "{name}: pool {} count", p.pool.name());
                assert!(p.peak_bytes >= p.live_bytes);
            }
            let total: u64 = live.iter().map(|a| a.bytes).sum();
            assert_eq!(snap.ledger.total_live_bytes, total, "{name}: ledger total");
            for a in &live {
                assert!(a.label.starts_with(LABEL_PREFIX), "{name}: unprefixed label {}", a.label);
            }
            assert!(snap.ledger.pools[MemPool::RenderGraph.index()].budget_bytes.is_some());
            if let Some(alloc) = snap.allocator {
                // wgpu keeps small internal buffers (zero-init, queries) outside the ledger.
                assert!(
                    alloc.untracked_bytes <= 64 << 20,
                    "{name}: {} allocated outside the ledger",
                    mb(alloc.untracked_bytes)
                );
            }
            println!("{name}: {}", snap.to_text());
        }
        Ok(())
    }

    /// VG-MEM-002: forced tiling (3, 4 and 7 strips) renders the golden scenes bit-exactly as the
    /// untiled render, and a render graph budget below the working set tiles automatically.
    #[test]
    fn mem_vg_mem_002_forced_tiling_is_bit_exact() -> Result<(), Box<dyn std::error::Error>> {
        let mut r = GpuRenderer::new(&GpuConfig::from_env()?, shaders_root())?;
        for (name, project, dir, frame) in golden_scenes() {
            r.set_forced_tiles(0);
            let (w, h, untiled) = r.render_frame_rgba32f(&project, frame, dir.as_deref())?;
            assert_eq!(r.last_tile_count(), 1, "{name}: untiled run");
            let reference = bits(&untiled);
            for tiles in [3u32, 4, 7] {
                r.set_forced_tiles(tiles);
                let (tw, th, px) = r.render_frame_rgba32f(&project, frame, dir.as_deref())?;
                assert_eq!((tw, th), (w, h));
                assert_eq!(r.last_tile_count(), tiles, "{name}: tile count");
                assert!(bits(&px) == reference, "{name}: {tiles} tiles differ from untiled");
            }
            r.set_forced_tiles(0);

            r.set_forced_tiles(0);
            if dir.is_some() {
                // Media scenes upload decoder planes at source size: those images are computed
                // whole and must fit the budget themselves, so only forced tiling applies here.
                println!("{name}: {w}x{h} bit-exact at 3/4/7 forced tiles");
                continue;
            }
            // Automatic tiling: room for the assembled output plus little more than one strip.
            let frame_bytes = umbra_gpu::budget::texture_bytes(w, h);
            r.set_render_graph_budget(frame_bytes * 2);
            let (_, _, px) = r.render_frame_rgba32f(&project, frame, dir.as_deref())?;
            assert!(r.last_tile_count() > 1, "{name}: budget below the working set must tile");
            assert!(bits(&px) == reference, "{name}: automatic tiling differs from untiled");
            r.set_render_graph_budget(u64::MAX / 4);
            println!("{name}: {w}x{h} bit-exact at 3/4/7 forced tiles and automatic tiling");
        }
        Ok(())
    }

    /// VG-MEM-003: 4K HEVC 10-bit playback with the clip cache filling; the OS budget is halved at
    /// runtime: the cache shrinks to the new budget, the render graph pool follows, and playback
    /// continues without an out-of-memory error.
    #[test]
    fn mem_vg_mem_003_budget_halved_during_4k_playback() -> Result<(), Box<dyn std::error::Error>> {
        use umbra_app::media_color::{
            WorkingColorTarget, create_shared_hw_device, describe_decoded_frame,
            enqueue_gpu_frame_to_working_rgb,
        };
        use umbra_color::ycbcr::InputTransfer;
        use umbra_ffi::{DecodeOptions, DecodePreference, MediaReader, probe_media};
        use umbra_gpu::budget::OsMemorySnapshot;
        use umbra_gpu::cache::GpuFrameCache;
        use umbra_gpu::graph::RenderGraph;
        use umbra_gpu::pool::TexturePool;
        use umbra_gpu::shader_cache::ShaderCache;

        if !umbra_ffi::media_backend_info().ffmpeg_enabled {
            eprintln!("skip: FFmpeg backend not built (VG-MEM-003 runs in ci.ps1 -Full)");
            return Ok(());
        }
        let media = repo_root().join("target/test-media/hevc_4k_10bit.mp4");
        if !media.is_file() {
            let status = std::process::Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(repo_root().join("tools/generate_test_media.ps1"))
                .status()?;
            assert!(status.success(), "generate_test_media.ps1 failed");
        }
        let path = media.to_string_lossy().into_owned();
        let probe = probe_media(&path)?;

        let gpu = GpuDevice::new(&GpuConfig::from_env()?)?;
        let (_, _, budgets) = hardware::query_adapter_memory(gpu.info());
        gpu.ledger().apply_budgets(&budgets);
        let mut pool = TexturePool::new(budgets.render_graph_bytes);
        let mut shaders = ShaderCache::new(shaders_root());
        let mut cache: GpuFrameCache<i64> = GpuFrameCache::new(budgets.gpu_cache_bytes);
        let _ = cache.sync_budget(gpu.ledger());

        let opts = DecodeOptions {
            target_fps_num: probe.fps_num.max(1),
            target_fps_den: probe.fps_den.max(1),
            preference: DecodePreference::HardwareAuto,
            prefer_vulkan_video: matches!(gpu.info().backend, wgpu::Backend::Vulkan),
            force_hw_failure_after_frames: -1,
        };
        // Adapters without a hardware decoder (WARP) use the software twin, the visible fallback
        // of HR-13; the budget behaviour under test is the same.
        let (mut reader, shared_hw) = match create_shared_hw_device(&gpu) {
            Ok(shared) => {
                (MediaReader::open_with_shared_device(&path, opts, &shared)?, Some(shared))
            }
            Err(e) => {
                eprintln!("VG-MEM-003: no shared hardware decoder ({e}); software decode");
                let sw = DecodeOptions { preference: DecodePreference::SoftwareOnly, ..opts };
                (MediaReader::open_with_options(&path, sw)?, None)
            }
        };
        let hw_reader = shared_hw.is_some();
        let total = probe.duration_frames.max(1);
        let target = WorkingColorTarget {
            dst_primaries: Some(&umbra_color::gamut::REC709),
            out_transfer: InputTransfer::Linear,
            ref_white_nits: 100.0,
        };
        let mut copied = 0u64;
        let mut play = |frames: std::ops::Range<i64>,
                        pool: &mut TexturePool,
                        cache: &mut GpuFrameCache<i64>|
         -> Result<(), Box<dyn std::error::Error>> {
            for i in frames {
                let frm = if hw_reader {
                    reader.read_frame_gpu(i % total)?
                } else {
                    umbra_ffi::GpuDecodedVideoFrame {
                        is_gpu_surface: false,
                        backend_kind: 0,
                        sw_pix_fmt: String::new(),
                        dxgi_format: 0,
                        d3d12_resource: 0,
                        d3d12_subresource: 0,
                        d3d12_fence: 0,
                        d3d12_fence_value: 0,
                        dx12_lease: None,
                        vk_lease: None,
                        cpu_frame: reader.read_frame(i % total)?,
                    }
                };
                let desc = describe_decoded_frame(&frm.cpu_frame, "")?;
                pool.begin_frame();
                let mut graph = RenderGraph::new();
                let out = enqueue_gpu_frame_to_working_rgb(
                    &gpu,
                    pool,
                    &mut graph,
                    &desc,
                    &frm,
                    &target,
                    &mut copied,
                )?;
                let handle = graph.execute(&gpu, pool, &mut shaders, out)?;
                let (w, h) = (desc.width, desc.height);
                let view = &pool.get(handle).ok_or("released output")?.view;
                let _ = cache.insert_from_rgba32f(&gpu, &mut shaders, i, view, w, h)?;
                pool.release(handle);
                pool.end_frame();
                // Playback pipeline depth: wait for the frame before the previous one.
                let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
                assert!(cache.stats().used_bytes <= cache.stats().budget_bytes);
            }
            Ok(())
        };

        play(0..48, &mut pool, &mut cache)?;
        let before = cache.stats();
        // Halve the effective OS budget the adapter's budgets derive from (the CPU adapter caps
        // the raw OS figure, so halving the raw snapshot alone may not move its budget).
        let half_os = budgets.os_budget_bytes / 2;
        let half = OsMemorySnapshot {
            local_budget_bytes: half_os,
            non_local_budget_bytes: half_os,
            dedicated_vram_bytes: half_os,
            shared_sys_bytes: half_os,
        };
        let halved = gpu.budgets_with_os(half);
        gpu.ledger().apply_budgets(&halved);
        pool.set_budget(halved.render_graph_bytes);
        assert!(cache.sync_budget(gpu.ledger()), "cache must follow the budget change");
        let shrunk = cache.stats();
        assert!(halved.gpu_cache_bytes < budgets.gpu_cache_bytes);
        assert_eq!(shrunk.budget_bytes, halved.gpu_cache_bytes);
        assert!(shrunk.used_bytes <= halved.gpu_cache_bytes);
        if before.used_bytes > halved.gpu_cache_bytes {
            assert!(shrunk.evictions > before.evictions, "cache must evict when the budget drops");
        }
        play(48..96, &mut pool, &mut cache)?;
        let after = cache.stats();
        assert!(after.used_bytes <= halved.gpu_cache_bytes);
        if reader.stats().zero_copy {
            assert_eq!(copied, 0, "zero-copy decode must not copy frames through the CPU");
        } else {
            println!(
                "VG-MEM-003: software decode on this adapter ({copied} frames through the CPU)"
            );
        }
        assert!(
            gpu.ledger().live_bytes(MemPool::FrameCache) == after.used_bytes,
            "ledger frame cache bytes match the cache"
        );
        println!(
            "VG-MEM-003: cache {} -> {} (budget {} -> {}), evictions {}, 96 frames played",
            mb(before.used_bytes),
            mb(after.used_bytes),
            mb(budgets.gpu_cache_bytes),
            mb(halved.gpu_cache_bytes),
            after.evictions
        );
        Ok(())
    }

    #[test]
    fn targets_match_architecture_9_5() {
        assert_eq!(MemTarget::Idle.limits(), (350_000_000, 300_000_000));
        assert_eq!(MemTarget::Playback4k.limits(), (2_000_000_000, 1_600_000_000));
    }

    #[test]
    fn mb_formats_decimal_megabytes() {
        assert_eq!(mb(1_500_000), "1.5 MB");
        assert_eq!(mb(0), "0.0 MB");
    }
}
