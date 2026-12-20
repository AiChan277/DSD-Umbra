//! GPU render-graph backend for `--render-test --backend gpu` (TASKS.md M1-07).
//!
//! Translates the active timeline stack at `frame` into an `umbra_gpu::graph::RenderGraph`
//! of `Rgba32Float` compute passes (`generator.wgsl`, `blend_modes.wgsl`, `csc.wgsl`),
//! executes in one submit, and converts the display-referred readback to 8-bit PNG.

use crate::hardware;
use crate::render_ref::{FramePlan, Image, RenderError, ResolvedOutput, prepare_frame_plan};
use bytemuck::{Pod, Zeroable};
use image::Rgba;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use umbra_app::media_color::{
    WorkingColorTarget, create_shared_hw_device, enqueue_gpu_frame_to_working_rgb,
    enqueue_planes_to_working_rgb, extract_decoded_planes,
};
use umbra_app::media_source::{
    LoadedMediaFrame, load_media_source_frame, ocio_input_color_space, ocio_working_linear_space,
};
use umbra_color::gamut::{self, DMat3, DVec3};
use umbra_color::luma::BT709;
use umbra_color::transfer::{acescct, bt1886, srgb, umbra_intermediate};
use umbra_color::ycbcr::InputTransfer;
use umbra_core::project::{ColorScience, Project};
use umbra_core::timeline::{Clip, ClipSource, Generator, RetimeInterpolation};
use umbra_core::transition::Layer;
use umbra_ffi::{DxgiAdapterMemoryInfo, DxgiBudgetWatcher, SharedHwDevice};
use umbra_gpu::budget::{AdapterMemoryBudgets, OsMemorySnapshot};
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph, VirtualImageId,
};
use umbra_gpu::memory::{GpuTexture, MemPool};
use umbra_gpu::pool::{TextureHandle, TexturePool};
use umbra_gpu::shader_cache::ShaderCache;
use umbra_gpu::upload::{PlanePacking, PlaneUploadSpec, stage_plane_upload};
use umbra_gpu::wgpu;
use umbra_ui::viewer::{OutputDisplayChoice, PickedPixel, WorkingSpaceChoice};

/// Uniform of `compositing/text.wgsl` (scene-linear straight-alpha colours).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TextParams {
    fill: [f32; 4],
    stroke: [f32; 4],
    shadow: [f32; 4],
    background: [f32; 4],
    bg_rect: [f32; 4],
    /// scale (frame px per atlas px), stroke px, shadow softness, glyph count
    a: [f32; 4],
    /// shadow offset x, y, spread (atlas px), unused
    b: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GenParams {
    from_rgba: [f32; 4],
    to_rgba: [f32; 4],
    opts: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlendParams {
    a: [f32; 4],
    luma_k: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CscParams {
    m0: [f32; 4],
    m1: [f32; 4],
    m2: [f32; 4],
    tf: [f32; 4],
    mode: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct XfParams {
    rows: [[f32; 4]; 5],
}

/// Stateful GPU renderer holding the wgpu device, texture pool, shader cache, and DXGI budget watcher.
/// `pool`, `shaders`, and `shared_hw` precede `gpu` so they drop before `wgpu::Device` tears down.
pub struct GpuRenderer {
    config: GpuConfig,
    shaders_root: PathBuf,
    pool: TexturePool,
    shaders: ShaderCache,
    shared_hw: Option<SharedHwDevice>,
    gpu: GpuDevice,
    budget_watcher: DxgiBudgetWatcher,
    dxgi_info: DxgiAdapterMemoryInfo,
    recovery_count: u64,
    frames_copied_cpu: u64,
    forced_tiles: u32,
    last_tiles: u32,
}

impl GpuRenderer {
    pub fn new(config: &GpuConfig, shaders_root: PathBuf) -> Result<Self, RenderError> {
        let gpu = GpuDevice::new(config)?;
        let shared_hw = create_shared_hw_device(&gpu).ok();
        let (dxgi_info, _, budgets) = hardware::query_adapter_memory(gpu.info());
        let budget_watcher =
            DxgiBudgetWatcher::open(gpu.info().vendor, gpu.info().device, &gpu.info().name);
        gpu.ledger().apply_budgets(&budgets);
        let pool = TexturePool::new(budgets.render_graph_bytes);
        let shaders = ShaderCache::new(shaders_root.clone());
        Ok(Self {
            config: config.clone(),
            shaders_root,
            gpu,
            shared_hw,
            pool,
            shaders,
            budget_watcher,
            dxgi_info,
            recovery_count: 0,
            frames_copied_cpu: 0,
            forced_tiles: 0,
            last_tiles: 1,
        })
    }

    /// Render every frame in `tiles` vertical strips (`--debug-force-tiles`, VG-MEM-002); `0` or
    /// `1` restores automatic tiling (ME-4).
    pub fn set_forced_tiles(&mut self, tiles: u32) {
        self.forced_tiles = tiles;
    }

    /// Set only the render graph pool budget (tests of automatic tiling, ME-4).
    #[cfg(test)]
    pub fn set_render_graph_budget(&mut self, bytes: u64) {
        self.pool.set_budget(bytes);
    }

    /// Strips the last rendered frame used (1 when untiled).
    #[must_use]
    pub const fn last_tile_count(&self) -> u32 {
        self.last_tiles
    }

    /// Apply a new OS memory budget: ledger pool budgets (caches watch its generation) and the
    /// render graph pool (`ARCH 9.3`, ME-6). Called on DXGI budget-change notifications and by
    /// tests that halve the budget at runtime (VG-MEM-003).
    pub fn apply_os_budget(&mut self, os: OsMemorySnapshot) -> AdapterMemoryBudgets {
        let budgets = self.gpu.budgets_with_os(os);
        self.gpu.ledger().apply_budgets(&budgets);
        self.pool.set_budget(budgets.render_graph_bytes);
        budgets
    }

    #[must_use]
    pub const fn gpu(&self) -> &GpuDevice {
        &self.gpu
    }

    #[must_use]
    pub const fn recovery_count(&self) -> u64 {
        self.recovery_count
    }

    #[must_use]
    pub const fn frames_copied_cpu(&self) -> u64 {
        self.frames_copied_cpu
    }

    #[must_use]
    pub fn pool_budget_bytes(&self) -> u64 {
        self.pool.stats().budget_bytes
    }

    /// Simulate a device loss (used by `--debug-lose-device-after` and unit tests).
    pub fn simulate_device_loss(&self, reason: &str) {
        self.gpu.mark_lost(reason);
    }

    /// Rebuild `GpuDevice`, `TexturePool`, `ShaderCache`, and DXGI watcher after device loss (`GV-9`).
    pub fn recover(&mut self) -> Result<(), RenderError> {
        tracing::warn!(
            adapter = %self.gpu.info().name,
            reason = ?self.gpu.lost_reason(),
            "recovering headless GpuRenderer after device loss"
        );
        let new_gpu = GpuDevice::new(&self.config)?;
        let new_shared_hw = create_shared_hw_device(&new_gpu).ok();
        let (dxgi_info, _, budgets) = hardware::query_adapter_memory(new_gpu.info());
        let watcher = DxgiBudgetWatcher::open(
            new_gpu.info().vendor,
            new_gpu.info().device,
            &new_gpu.info().name,
        );
        // Drop old `shared_hw`, `pool`, and `shaders` before dropping the old `GpuDevice`.
        self.shared_hw = None;
        new_gpu.ledger().apply_budgets(&budgets);
        self.pool = TexturePool::new(budgets.render_graph_bytes);
        self.shaders = ShaderCache::new(self.shaders_root.clone());
        self.gpu = new_gpu;
        self.shared_hw = new_shared_hw;
        self.dxgi_info = dxgi_info;
        self.budget_watcher = watcher;
        self.recovery_count += 1;
        Ok(())
    }

    /// Check OS DXGI budget changes and recover automatically if the GPU device was lost.
    pub fn poll_budget_and_recover(&mut self) -> Result<bool, RenderError> {
        if let Some(updated) = self.budget_watcher.poll_changed() {
            let _ = self.apply_os_budget(hardware::dxgi_to_os_snapshot(&updated));
            self.dxgi_info = updated;
        }
        if self.gpu.is_lost() {
            self.recover()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn render_frame(
        &mut self,
        project: &Project,
        frame: i64,
        base_dir: Option<&Path>,
    ) -> Result<Image, RenderError> {
        let (w, h, pixels) = self.render_frame_rgba32f(project, frame, base_dir)?;
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let px = pixels[(y * w + x) as usize];
                let r = (f64::from(px[0]).clamp(0.0, 1.0) * 255.0).round() as u8;
                let g = (f64::from(px[1]).clamp(0.0, 1.0) * 255.0).round() as u8;
                let b = (f64::from(px[2]).clamp(0.0, 1.0) * 255.0).round() as u8;
                let a = (f64::from(px[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                img.put_pixel(x, y, Rgba([r, g, b, a]));
            }
        }
        Ok(img)
    }

    #[allow(clippy::type_complexity)]
    fn build_frame_graph(
        &mut self,
        project: &Project,
        frame: i64,
        base_dir: Option<&Path>,
        apply_display: bool,
        transparent_bg: bool,
    ) -> Result<(u32, u32, RenderGraph, VirtualImageId), RenderError> {
        let _ = self.poll_budget_and_recover()?;
        let plan = prepare_frame_plan(project, frame)?;
        let (w, h) = (plan.width, plan.height);
        let bg = if transparent_bg { [0.0, 0.0, 0.0, 0.0] } else { [0.0, 0.0, 0.0, 1.0] };

        let mut graph = RenderGraph::new();
        graph.set_forced_tiles(self.forced_tiles);
        self.pool.begin_frame();
        let build_res = (|| -> Result<VirtualImageId, RenderError> {
            let acc = add_scene_passes(
                &self.gpu,
                self.shared_hw.as_ref(),
                &mut self.pool,
                &mut graph,
                project,
                &plan,
                frame,
                base_dir,
                bg,
                &mut self.frames_copied_cpu,
            )?;
            if !apply_display {
                return Ok(acc);
            }

            let out_img = graph.create_image(ImageDesc::rgba32f(w, h, "display_out"))?;
            match &plan.output {
                ResolvedOutput::Analytic(xf) => {
                    add_csc_pass_with_mode(
                        &mut graph,
                        acc,
                        out_img,
                        "output_csc",
                        xf.matrix,
                        [0.0, xf.transfer.shader_id() as f32, 0.0, xf.ref_white_nits as f32],
                        xf.shader_mode(),
                    )?;
                }
                ResolvedOutput::Ocio { view, .. } => {
                    let src_space = ocio_working_linear_space(plan.color_science);
                    enqueue_ocio_lut_pass(
                        &self.gpu,
                        &mut graph,
                        acc,
                        out_img,
                        "output_ocio_lut",
                        &plan.ocio_config,
                        src_space,
                        view,
                        true,
                    )?;
                }
            }
            Ok(out_img)
        })();
        match build_res {
            Ok(out_img) => Ok((w, h, graph, out_img)),
            Err(e) => {
                self.pool.end_frame();
                Err(e)
            }
        }
    }

    fn readback_frame(
        &mut self,
        project: &Project,
        frame: i64,
        base_dir: Option<&Path>,
        apply_display: bool,
        transparent_bg: bool,
    ) -> Result<(u32, u32, Vec<[f32; 4]>), RenderError> {
        let (w, h, graph, out_img) =
            self.build_frame_graph(project, frame, base_dir, apply_display, transparent_bg)?;
        let res = graph.execute_and_readback_rgba32f(
            &self.gpu,
            &mut self.pool,
            &mut self.shaders,
            out_img,
        );
        self.pool.end_frame();
        self.last_tiles = graph.last_tile_count();
        Ok((w, h, res?))
    }

    /// Render `frame` and read back the display-encoded `Rgba32Float` pixels, row-major.
    pub fn render_frame_rgba32f(
        &mut self,
        project: &Project,
        frame: i64,
        base_dir: Option<&Path>,
    ) -> Result<(u32, u32, Vec<[f32; 4]>), RenderError> {
        self.readback_frame(project, frame, base_dir, true, false)
    }

    /// Render `frame` over transparent background (`alpha = 0` where uncovered) with display
    /// encoding for RGBA PNG and ProRes 4444 delivery (`A7-03`).
    pub fn render_frame_rgba32f_with_alpha(
        &mut self,
        project: &Project,
        frame: i64,
        base_dir: Option<&Path>,
    ) -> Result<(u32, u32, Vec<[f32; 4]>), RenderError> {
        self.readback_frame(project, frame, base_dir, true, true)
    }

    /// Render `frame` in working scene-linear `Rgba32Float` (premultiplied RGBA, before display
    /// output transform) for OpenEXR half/float image sequences (`A7-03`, `R-11`).
    pub fn render_frame_scene_linear_rgba32f(
        &mut self,
        project: &Project,
        frame: i64,
        base_dir: Option<&Path>,
        transparent_bg: bool,
    ) -> Result<(u32, u32, Vec<[f32; 4]>), RenderError> {
        self.readback_frame(project, frame, base_dir, false, transparent_bg)
    }

    /// Access the active GPU device and shader cache so GPU encoders reuse the session cache.
    pub fn gpu_and_shaders(&mut self) -> (&GpuDevice, &mut ShaderCache) {
        (&self.gpu, &mut self.shaders)
    }

    /// Execute `frame` into the texture pool (zero host RGBA readback) and invoke `consume` with
    /// the pooled output [`wgpu::TextureView`] before releasing it (`M7-15`).
    pub fn with_rendered_frame_view<R, F>(
        &mut self,
        project: &Project,
        frame: i64,
        base_dir: Option<&Path>,
        apply_display: bool,
        transparent_bg: bool,
        consume: F,
    ) -> Result<R, RenderError>
    where
        F: FnOnce(&GpuDevice, &mut ShaderCache, &wgpu::TextureView) -> R,
    {
        let (_, _, graph, out_img) =
            self.build_frame_graph(project, frame, base_dir, apply_display, transparent_bg)?;
        let handle = match graph.execute(&self.gpu, &mut self.pool, &mut self.shaders, out_img) {
            Ok(h) => h,
            Err(e) => {
                self.pool.end_frame();
                return Err(e.into());
            }
        };
        let res = self
            .pool
            .get(handle)
            .map(|tex| consume(&self.gpu, &mut self.shaders, &tex.view))
            .ok_or_else(|| {
                RenderError::Gpu(umbra_gpu::error::GpuError::InvalidGraph(
                    "missing pooled render output texture".to_owned(),
                ))
            });
        self.pool.release(handle);
        self.pool.end_frame();
        self.last_tiles = graph.last_tile_count();
        res
    }

    /// Execute `frame` on GPU without copying the frame back to host RAM (playback bench).
    pub fn render_frame_gpu_only(
        &mut self,
        project: &Project,
        frame: i64,
        base_dir: Option<&Path>,
    ) -> Result<(), RenderError> {
        let (_, _, graph, out_img) =
            self.build_frame_graph(project, frame, base_dir, true, false)?;
        let res = graph.execute(&self.gpu, &mut self.pool, &mut self.shaders, out_img);
        self.pool.end_frame();
        let _ = res?;
        let _ = self
            .gpu
            .device()
            .poll(umbra_gpu::wgpu::PollType::Wait { submission_index: None, timeout: None });
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn add_scene_passes(
    gpu: &GpuDevice,
    shared_hw: Option<&SharedHwDevice>,
    pool: &mut TexturePool,
    graph: &mut RenderGraph,
    project: &Project,
    plan: &FramePlan<'_>,
    frame: i64,
    base_dir: Option<&Path>,
    background: [f32; 4],
    frames_copied_cpu: &mut u64,
) -> Result<VirtualImageId, RenderError> {
    let mut ctx =
        SceneCtx { gpu, shared_hw, pool, graph, project, base_dir, frames_copied_cpu, next: 0 };
    let mut acc = ctx.stack(&plan.stack, frame, (plan.width, plan.height), background)?;
    if let Some(tl_id) = project.active_timeline
        && let Some(tl_grade) = crate::color_graph_gpu::timeline_level_grade(project, tl_id)
    {
        let weights = crate::color_graph_gpu::project_luma_weights(project);
        acc = crate::color_graph_gpu::enqueue_grades_gpu(
            ctx.gpu,
            ctx.graph,
            project,
            &[tl_grade],
            acc,
            (plan.width, plan.height),
            weights,
            "tl_grade",
        )?;
    }
    Ok(acc)
}

/// Shared state while the render graph of one frame is built (M3-07).
struct SceneCtx<'a, 'g> {
    gpu: &'a GpuDevice,
    shared_hw: Option<&'a SharedHwDevice>,
    pool: &'a mut TexturePool,
    graph: &'g mut RenderGraph,
    project: &'a Project,
    base_dir: Option<&'a Path>,
    frames_copied_cpu: &'a mut u64,
    /// Running pass index for unique pass and image names across nested stacks.
    next: usize,
}

impl SceneCtx<'_, '_> {
    fn generator(
        &mut self,
        rgba_from: [f32; 4],
        to: [f32; 4],
        opts: [f32; 4],
        name: &str,
        (w, h): (u32, u32),
    ) -> Result<VirtualImageId, RenderError> {
        let params = GenParams { from_rgba: rgba_from, to_rgba: to, opts };
        let dst = self.graph.create_image(ImageDesc::rgba32f(w, h, name.to_owned()))?;
        self.graph.add_compute_pass(ComputePassDesc {
            name: format!("gen_{name}"),
            shader_path: "compositing/generator.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [w.div_ceil(8), h.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::StorageWriteTexture(dst),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&params).to_vec()),
                },
                PassBindingDesc::tile_info(),
            ],
        })?;
        Ok(dst)
    }

    /// Text clip from its SDF atlas and glyph table (`compositing/text.wgsl`, mirrors
    /// `text::sample`).
    fn text(
        &mut self,
        l: &crate::text::TextLayer,
        idx: usize,
        (w, h): (u32, u32),
    ) -> Result<VirtualImageId, RenderError> {
        let atlas: Vec<[f32; 4]> = l.atlas.iter().map(|d| [*d, 0.0, 0.0, 0.0]).collect();
        let atlas = stage_plane_upload(
            self.gpu,
            self.pool,
            self.graph,
            PlaneUploadSpec {
                width: l.atlas_w,
                height: l.atlas_h,
                format: wgpu::TextureFormat::Rgba32Float,
                packing: PlanePacking::Direct { src_row_bytes: l.atlas_w as usize * 16 },
                src_data: bytemuck::cast_slice(&atlas),
                label: "text-sdf-atlas",
            },
        )?;
        // Two texels per glyph (dst rect, atlas rect); one dummy glyph keeps the texture valid.
        let mut table: Vec<[f32; 4]> = l.glyphs.iter().flat_map(|g| [g.dst, g.src]).collect();
        if table.is_empty() {
            table = vec![[0.0; 4]; 2];
        }
        let glyphs = stage_plane_upload(
            self.gpu,
            self.pool,
            self.graph,
            PlaneUploadSpec {
                width: table.len() as u32,
                height: 1,
                format: wgpu::TextureFormat::Rgba32Float,
                packing: PlanePacking::Direct { src_row_bytes: table.len() * 16 },
                src_data: bytemuck::cast_slice(&table),
                label: "text-glyph-table",
            },
        )?;
        let params = TextParams {
            fill: l.fill,
            stroke: l.stroke,
            shadow: l.shadow,
            background: l.background,
            bg_rect: l.bg_rect,
            a: [l.scale, l.stroke_px, l.shadow_softness, l.glyphs.len() as f32],
            b: [l.shadow_offset[0], l.shadow_offset[1], crate::text::SPREAD, 0.0],
        };
        let dst = self.graph.create_image(ImageDesc::rgba32f(w, h, format!("text_{idx}")))?;
        self.graph.add_compute_pass(ComputePassDesc {
            name: format!("text_{idx}"),
            shader_path: "compositing/text.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [w.div_ceil(8), h.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::PoolSampledTexture(atlas),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::PoolSampledTexture(glyphs),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 2,
                    resource: BindingResourceDesc::StorageWriteTexture(dst),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&params).to_vec()),
                },
                PassBindingDesc::tile_info(),
            ],
        })?;
        Ok(dst)
    }

    /// Frame Blend retime (M3-15): `(1 - w) * a + w * b` at source size.
    fn frame_blend(
        &mut self,
        a: VirtualImageId,
        b: VirtualImageId,
        w: f32,
        (sw, sh): (u32, u32),
        idx: usize,
    ) -> Result<VirtualImageId, RenderError> {
        let dst =
            self.graph.create_image(ImageDesc::rgba32f(sw, sh, format!("frame_blend_{idx}")))?;
        let params: [f32; 4] = [w, 0.0, 0.0, 0.0];
        self.graph.add_compute_pass(ComputePassDesc {
            name: format!("frame_blend_{idx}"),
            shader_path: "compositing/frame_blend.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [sw.div_ceil(8), sh.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(a),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(dst),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&params).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::SampledTexture(b),
                },
            ],
        })?;
        Ok(dst)
    }

    /// Photo page settings of a still (EMAD 3.5, M3-17): `photo_pre`, the two luma blur passes
    /// when Midtone Detail, Shadows or Highlights are set, then `photo_post`. Mirrors
    /// `umbra_color::photo::apply`.
    fn photo(
        &mut self,
        img: VirtualImageId,
        s: &umbra_core::project::PhotoSettings,
        (sw, sh): (u32, u32),
        idx: usize,
    ) -> Result<(VirtualImageId, u32, u32), RenderError> {
        use umbra_color::photo;
        let k = umbra_color::luma::BT709;
        let (w, h) = photo::orient(s, sw, sh).size;
        let dispatch = [w.div_ceil(8), h.div_ceil(8), 1];
        let pass = |name: String,
                    shader: &str,
                    src: VirtualImageId,
                    dst: VirtualImageId,
                    params: Vec<f32>,
                    extra: Option<VirtualImageId>| {
            let mut bindings = vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(dst),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&params).to_vec()),
                },
            ];
            if let Some(e) = extra {
                bindings.push(PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::SampledTexture(e),
                });
            }
            ComputePassDesc {
                name,
                shader_path: shader.to_owned(),
                entry_point: "cs_main".to_owned(),
                dispatch,
                bindings,
            }
        };
        let image = |me: &mut Self, n: &str| {
            me.graph.create_image(ImageDesc::rgba32f(w, h, format!("photo_{n}_{idx}")))
        };
        let working = umbra_color::gamut::UMBRA_WIDE_GAMUT;
        let pre = image(self, "pre")?;
        let u = photo::pre_uniform(s, &working, k, (sw, sh)).to_vec();
        self.graph.add_compute_pass(pass(
            format!("photo_pre_{idx}"),
            "color/photo_pre.wgsl",
            img,
            pre,
            u,
            None,
        ))?;
        let kv = [k.kr, k.kg, k.kb, 0.0];
        let blurred = if photo::needs_blur(&s.grade) {
            let [s0, s1] = photo::sigmas(h);
            let radius = |s: f32| (3.0 * s).ceil().max(0.0);
            let sig = [s0, s1, radius(s0), radius(s1)];
            let hpass = image(self, "blur_h")?;
            let vpass = image(self, "blur_v")?;
            let mut u = vec![1.0, 0.0, 1.0, 0.0];
            u.extend(sig);
            u.extend(kv);
            self.graph.add_compute_pass(pass(
                format!("photo_blur_h_{idx}"),
                "color/photo_blur.wgsl",
                pre,
                hpass,
                u,
                None,
            ))?;
            let mut u = vec![0.0, 1.0, 0.0, 0.0];
            u.extend(sig);
            u.extend(kv);
            self.graph.add_compute_pass(pass(
                format!("photo_blur_v_{idx}"),
                "color/photo_blur.wgsl",
                hpass,
                vpass,
                u,
                None,
            ))?;
            Some(vpass)
        } else {
            None
        };
        let out = image(self, "post")?;
        let g = &s.grade;
        let mut u =
            vec![g.midtone_detail, g.shadows, g.highlights, f32::from(u8::from(blurred.is_some()))];
        u.extend(kv);
        self.graph.add_compute_pass(pass(
            format!("photo_post_{idx}"),
            "color/photo_post.wgsl",
            pre,
            out,
            u,
            Some(blurred.unwrap_or(pre)),
        ))?;
        Ok((out, w, h))
    }

    /// Composite `stack` bottom to top over a solid `background`; mirrors `render_ref::render_stack`.
    fn stack(
        &mut self,
        stack: &[Layer<'_>],
        frame: i64,
        (w, h): (u32, u32),
        background: [f32; 4],
    ) -> Result<VirtualImageId, RenderError> {
        let dispatch = [w.div_ceil(8), h.div_ceil(8), 1];
        let bg_name = format!("bg_{}", self.next);
        self.next += 1;
        let mut acc = self.generator(background, [0.0; 4], [0.0; 4], &bg_name, (w, h))?;
        for layer in stack {
            let (img, opacity, mode) = match *layer {
                Layer::Clip(c) => {
                    let c = &*umbra_core::params::animated(c, frame);
                    (self.clip_layer(c, frame, (w, h), acc)?, c.opacity, c.composite as u32)
                }
                Layer::Transition { from, to, kind, progress } => {
                    let side = |me: &mut Self, c: Option<&Clip>| match c {
                        Some(c) => {
                            let c = &*umbra_core::params::animated(c, frame);
                            Ok((me.clip_layer(c, frame, (w, h), acc)?, c.opacity))
                        }
                        None => {
                            let n = format!("clear_{}", me.next);
                            me.next += 1;
                            Ok::<_, RenderError>((
                                me.generator([0.0; 4], [0.0; 4], [0.0; 4], &n, (w, h))?,
                                0.0,
                            ))
                        }
                    };
                    let (a, op_a) = side(self, from)?;
                    let (b, op_b) = side(self, to)?;
                    let u = crate::transitions::params(kind, progress, (op_a, op_b))?;
                    let idx = self.next;
                    self.next += 1;
                    let dst = self.graph.create_image(ImageDesc::rgba32f(
                        w,
                        h,
                        format!("transition_{idx}"),
                    ))?;
                    self.graph.add_compute_pass(ComputePassDesc {
                        name: format!("transition_{idx}"),
                        shader_path: "compositing/transition.wgsl".to_owned(),
                        entry_point: "cs_main".to_owned(),
                        dispatch,
                        bindings: vec![
                            // Push and Slide read shifted pixels: inputs are bound whole.
                            PassBindingDesc {
                                group: 0,
                                binding: 0,
                                resource: BindingResourceDesc::SampledTextureWhole(a),
                            },
                            PassBindingDesc {
                                group: 0,
                                binding: 1,
                                resource: BindingResourceDesc::StorageWriteTexture(dst),
                            },
                            PassBindingDesc {
                                group: 1,
                                binding: 0,
                                resource: BindingResourceDesc::Uniform(
                                    bytemuck::bytes_of(&u).to_vec(),
                                ),
                            },
                            PassBindingDesc {
                                group: 1,
                                binding: 1,
                                resource: BindingResourceDesc::SampledTextureWhole(b),
                            },
                            PassBindingDesc::tile_info(),
                        ],
                    })?;
                    (dst, 1.0, 0)
                }
            };
            let idx = self.next;
            self.next += 1;
            let next_acc =
                self.graph.create_image(ImageDesc::rgba32f(w, h, format!("acc_{idx}")))?;
            let blend_params = BlendParams {
                a: [mode as f32, opacity, 0.0, 0.0],
                luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
            };
            self.graph.add_compute_pass(ComputePassDesc {
                name: format!("blend_{idx}"),
                shader_path: "compositing/blend_modes.wgsl".to_owned(),
                entry_point: "cs_main".to_owned(),
                dispatch,
                bindings: vec![
                    PassBindingDesc {
                        group: 0,
                        binding: 0,
                        resource: BindingResourceDesc::SampledTexture(acc),
                    },
                    PassBindingDesc {
                        group: 0,
                        binding: 1,
                        resource: BindingResourceDesc::StorageWriteTexture(next_acc),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 0,
                        resource: BindingResourceDesc::Uniform(
                            bytemuck::bytes_of(&blend_params).to_vec(),
                        ),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 1,
                        resource: BindingResourceDesc::SampledTexture(img),
                    },
                ],
            })?;
            acc = next_acc;
        }
        Ok(acc)
    }

    /// One clip as a transformed frame-size layer; mirrors `render_ref::clip_layer`.
    fn clip_layer(
        &mut self,
        clip: &Clip,
        frame: i64,
        (w, h): (u32, u32),
        below: VirtualImageId,
    ) -> Result<VirtualImageId, RenderError> {
        let dispatch = [w.div_ceil(8), h.div_ceil(8), 1];
        let idx = self.next;
        self.next += 1;
        let (mut src, sw, sh) = match &clip.source {
            ClipSource::Generator(Generator::Solid { rgba }) => {
                (self.generator(*rgba, [0.0; 4], [0.0; 4], &format!("clip_{idx}"), (w, h))?, w, h)
            }
            ClipSource::Generator(Generator::Gradient { from, to, angle_deg }) => {
                let (sin_a, cos_a) = angle_deg.to_radians().sin_cos();
                (
                    self.generator(
                        *from,
                        *to,
                        [1.0, cos_a, sin_a, 0.0],
                        &format!("clip_{idx}"),
                        (w, h),
                    )?,
                    w,
                    h,
                )
            }
            ClipSource::Generator(Generator::Text { text, font, size_px, rgba, style }) => {
                let layer = crate::render_ref::text_layer(
                    self.project,
                    text,
                    font,
                    *size_px,
                    *rgba,
                    style,
                    (w, h),
                )?;
                (self.text(&layer, idx, (w, h))?, w, h)
            }
            ClipSource::Media(media_id) => {
                let (a, b, wgt) = umbra_core::retime::blend_frames(clip, frame);
                let blend = clip.retime == RetimeInterpolation::FrameBlend && wgt > 1e-6;
                let load = |me: &mut Self, f: i64| -> Result<_, RenderError> {
                    let loaded = load_media_source_frame(
                        me.project,
                        clip,
                        *media_id,
                        f,
                        me.base_dir,
                        true,
                        me.shared_hw,
                    )?;
                    let ocio_in = ocio_input_color_space(me.project, *media_id);
                    enqueue_media_working(
                        me.gpu,
                        me.pool,
                        me.graph,
                        me.project.settings.color_science,
                        &me.project.settings.ocio_config,
                        ocio_in,
                        &loaded,
                        idx,
                        me.frames_copied_cpu,
                    )
                };
                let (img, sw, sh) = if blend {
                    let (sw, sh, first) = load(self, a)?;
                    let (_, _, second) = load(self, b)?;
                    (self.frame_blend(first, second, wgt, (sw, sh), idx)?, sw, sh)
                } else if clip.retime == RetimeInterpolation::OpticalFlow && wgt > 1e-6 {
                    // Optical Flow (M5-04): shares `umbra_gpu::tracker::GrayPyramid` with CPU oracle.
                    let ocio_in = ocio_input_color_space(self.project, *media_id);
                    let load_cpu = |f: i64| -> Result<(u32, u32, Vec<[f32; 4]>), RenderError> {
                        let loaded = load_media_source_frame(
                            self.project,
                            clip,
                            *media_id,
                            f,
                            self.base_dir,
                            false,
                            None,
                        )?;
                        Ok(umbra_app::media_source::loaded_frame_to_cpu_working_rgba32f_with_ocio(
                            &loaded,
                            self.project.settings.color_science,
                            &self.project.settings.ocio_config,
                            ocio_in,
                        )?)
                    };
                    let (sw, sh, pa) = load_cpu(a)?;
                    let (_, _, pb) = load_cpu(b)?;
                    let mixed = umbra_gpu::tracker::optical_flow_blend_rgba(
                        sw as usize,
                        sh as usize,
                        &pa,
                        &pb,
                        wgt,
                    );
                    *self.frames_copied_cpu += 1;
                    let tex = self.gpu.alloc_texture(
                        MemPool::RenderGraph,
                        &wgpu::TextureDescriptor {
                            label: Some("umbra-optflow-frame"),
                            size: wgpu::Extent3d {
                                width: sw,
                                height: sh,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: wgpu::TextureFormat::Rgba32Float,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING
                                | wgpu::TextureUsages::COPY_DST,
                            view_formats: &[],
                        },
                    );
                    self.gpu.queue().write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &tex,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        bytemuck::cast_slice(&mixed),
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(sw * 16),
                            rows_per_image: Some(sh),
                        },
                        wgpu::Extent3d { width: sw, height: sh, depth_or_array_layers: 1 },
                    );
                    let view = std::sync::Arc::new(
                        tex.create_view(&wgpu::TextureViewDescriptor::default()),
                    );
                    let dst = self.graph.create_image(ImageDesc::rgba32f(
                        sw,
                        sh,
                        format!("optflow_{idx}"),
                    ))?;
                    let csc_uni: [f32; 20] = [
                        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0,
                        100.0, 0.0, 0.0, 0.0, 0.0,
                    ];
                    self.graph.add_compute_pass(ComputePassDesc {
                        name: format!("optflow_copy_{idx}"),
                        shader_path: "color/csc.wgsl".to_owned(),
                        entry_point: "cs_main".to_owned(),
                        dispatch: [sw.div_ceil(8), sh.div_ceil(8), 1],
                        bindings: vec![
                            PassBindingDesc {
                                group: 0,
                                binding: 0,
                                resource: BindingResourceDesc::ExternalSampledView(view),
                            },
                            PassBindingDesc {
                                group: 0,
                                binding: 1,
                                resource: BindingResourceDesc::StorageWriteTexture(dst),
                            },
                            PassBindingDesc {
                                group: 1,
                                binding: 0,
                                resource: BindingResourceDesc::Uniform(
                                    bytemuck::cast_slice(&csc_uni).to_vec(),
                                ),
                            },
                        ],
                    })?;
                    (dst, sw, sh)
                } else {
                    let (sw, sh, img) = load(self, umbra_core::retime::source_frame(clip, frame))?;
                    (img, sw, sh)
                };
                let photo = self.project.media_pool.photo(*media_id);
                if photo.is_identity() {
                    (img, sw, sh)
                } else {
                    self.photo(img, &photo, (sw, sh), idx)?
                }
            }
            ClipSource::Compound(id) => {
                let (nested, f) =
                    crate::render_ref::compound_stack(self.project, clip, *id, frame)?;
                (self.stack(&nested, f, (w, h), [0.0; 4])?, w, h)
            }
            ClipSource::Adjustment => (below, w, h),
            ClipSource::Stage(root) => {
                let scene =
                    self.project.stage_scenes.iter().find(|s| s.root == *root).ok_or_else(
                        || RenderError::Media(format!("Stage scene {root:?} not found")),
                    )?;
                let fps = self.project.settings.frame_rate.as_f64().max(1.0);
                let local_f = (frame - clip.range.start + clip.source_in) as f64;
                let id = umbra_app::stage_gpu::enqueue_stage_scene_gpu(
                    self.gpu,
                    self.graph,
                    scene,
                    &self.project.curves,
                    local_f,
                    fps,
                    [w, h],
                    &format!("stage_{idx}"),
                    &|_| None,
                )
                .map_err(|e| {
                    let msg = e.to_string();
                    if msg.contains("Unsupported:") {
                        RenderError::Unsupported(msg)
                    } else {
                        RenderError::Gpu(e)
                    }
                })?;
                (id, w, h)
            }
        };
        let clip_grades = crate::color_graph_gpu::clip_level_grades(self.project, clip);
        if !clip_grades.is_empty() {
            let weights = crate::color_graph_gpu::project_luma_weights(self.project);
            src = crate::color_graph_gpu::enqueue_grades_gpu(
                self.gpu,
                self.graph,
                self.project,
                &clip_grades,
                src,
                (sw, sh),
                weights,
                &format!("clip_grade_{idx}"),
            )?;
        }
        if crate::layers::is_passthrough(&clip.transform, (sw, sh), (w, h)) {
            return Ok(src);
        }
        let xf = crate::layers::layer_xf(
            &clip.transform,
            (sw, sh),
            (w, h),
            self.project.settings.image_scaling,
        );
        let dst = self.graph.create_image(ImageDesc::rgba32f(w, h, format!("layer_{idx}")))?;
        let params = XfParams { rows: crate::layers::xf_uniform(&xf) };
        self.graph.add_compute_pass(ComputePassDesc {
            name: format!("layer_xf_{idx}"),
            shader_path: "compositing/layer_transform.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch,
            bindings: vec![
                // Resampled at arbitrary positions: computed whole, never per tile.
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTextureWhole(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(dst),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&params).to_vec()),
                },
                PassBindingDesc::tile_info(),
            ],
        })?;
        Ok(dst)
    }
}

#[allow(clippy::too_many_arguments)]
fn enqueue_media_working(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    graph: &mut RenderGraph,
    color_science: ColorScience,
    ocio_config: &str,
    ocio_input_space: Option<&str>,
    loaded: &LoadedMediaFrame,
    clip_idx: usize,
    frames_copied_cpu: &mut u64,
) -> Result<(u32, u32, VirtualImageId), RenderError> {
    let use_ocio = ocio_input_space.is_some() && color_science != ColorScience::Unmanaged;
    let dst_primaries = if use_ocio {
        None
    } else {
        match color_science {
            ColorScience::UmbraManaged => Some(&gamut::UMBRA_WIDE_GAMUT),
            ColorScience::AcesCct => Some(&gamut::ACES_AP1),
            ColorScience::Unmanaged => None,
        }
    };
    let target = WorkingColorTarget {
        dst_primaries,
        out_transfer: InputTransfer::Linear,
        ref_white_nits: 100.0,
    };

    let (w, h, img) = match loaded {
        LoadedMediaFrame::Video { decoded, desc } => {
            let mut eff_desc = *desc;
            if use_ocio {
                eff_desc.in_transfer = InputTransfer::Linear;
            }
            let planes = extract_decoded_planes(decoded).map_err(RenderError::Media)?;
            let img = enqueue_planes_to_working_rgb(
                gpu,
                pool,
                graph,
                &eff_desc,
                &planes,
                &target,
                frames_copied_cpu,
            )?;
            (desc.width, desc.height, img)
        }
        LoadedMediaFrame::VideoGpu { decoded, desc } => {
            let mut eff_desc = *desc;
            if use_ocio {
                eff_desc.in_transfer = InputTransfer::Linear;
            }
            let img = enqueue_gpu_frame_to_working_rgb(
                gpu,
                pool,
                graph,
                &eff_desc,
                decoded,
                &target,
                frames_copied_cpu,
            )?;
            (desc.width, desc.height, img)
        }
        LoadedMediaFrame::PngRgba {
            width,
            height,
            bit_depth,
            bytes,
            src_primaries,
            in_transfer,
        } => {
            let mat =
                dst_primaries.map_or(DMat3::IDENTITY, |dst| gamut::conversion(src_primaries, dst));
            let eff_tf = if use_ocio { InputTransfer::Linear } else { *in_transfer };
            let has_norm16 =
                gpu.enabled_features().contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM);
            let handle = if *bit_depth > 8 && !has_norm16 {
                let mut f32_rgba = Vec::with_capacity((*width as usize) * (*height as usize) * 4);
                for px in bytes.as_chunks::<8>().0 {
                    f32_rgba.push(f32::from(u16::from_le_bytes([px[0], px[1]])) / 65535.0);
                    f32_rgba.push(f32::from(u16::from_le_bytes([px[2], px[3]])) / 65535.0);
                    f32_rgba.push(f32::from(u16::from_le_bytes([px[4], px[5]])) / 65535.0);
                    f32_rgba.push(f32::from(u16::from_le_bytes([px[6], px[7]])) / 65535.0);
                }
                stage_plane_upload(
                    gpu,
                    pool,
                    graph,
                    PlaneUploadSpec {
                        width: *width,
                        height: *height,
                        format: wgpu::TextureFormat::Rgba32Float,
                        packing: PlanePacking::Direct { src_row_bytes: (*width as usize) * 16 },
                        src_data: bytemuck::cast_slice(&f32_rgba),
                        label: "media-png-f32-fallback",
                    },
                )?
            } else {
                let (format, bpp) = if *bit_depth > 8 {
                    (wgpu::TextureFormat::Rgba16Unorm, 8usize)
                } else {
                    (wgpu::TextureFormat::Rgba8Unorm, 4usize)
                };
                stage_plane_upload(
                    gpu,
                    pool,
                    graph,
                    PlaneUploadSpec {
                        width: *width,
                        height: *height,
                        format,
                        packing: PlanePacking::Direct { src_row_bytes: (*width as usize) * bpp },
                        src_data: bytes,
                        label: "media-png-rgba",
                    },
                )?
            };
            *frames_copied_cpu = frames_copied_cpu.saturating_add(1);
            let working_img = graph.create_image(ImageDesc::rgba32f(
                *width,
                *height,
                format!("media_png_work_{clip_idx}"),
            ))?;
            add_csc_pass_from_handle(
                graph,
                handle,
                working_img,
                &format!("media_png_csc_{clip_idx}"),
                mat,
                eff_tf.shader_id() as f32,
                0.0,
            )?;
            (*width, *height, working_img)
        }
        LoadedMediaFrame::ExrLinearRgba { width, height, pixels, src_primaries, in_transfer } => {
            let mat =
                dst_primaries.map_or(DMat3::IDENTITY, |dst| gamut::conversion(src_primaries, dst));
            let eff_tf = if use_ocio { InputTransfer::Linear } else { *in_transfer };
            let handle = stage_plane_upload(
                gpu,
                pool,
                graph,
                PlaneUploadSpec {
                    width: *width,
                    height: *height,
                    format: wgpu::TextureFormat::Rgba32Float,
                    packing: PlanePacking::Direct { src_row_bytes: (*width as usize) * 16 },
                    src_data: bytemuck::cast_slice(pixels),
                    label: "media-exr-rgba32f",
                },
            )?;
            *frames_copied_cpu = frames_copied_cpu.saturating_add(1);
            let working_img = graph.create_image(ImageDesc::rgba32f(
                *width,
                *height,
                format!("media_exr_work_{clip_idx}"),
            ))?;
            add_csc_pass_from_handle(
                graph,
                handle,
                working_img,
                &format!("media_exr_csc_{clip_idx}"),
                mat,
                eff_tf.shader_id() as f32,
                0.0,
            )?;
            (*width, *height, working_img)
        }
    };

    if use_ocio && let Some(src_space) = ocio_input_space {
        let dst_space = ocio_working_linear_space(color_science);
        let out =
            graph.create_image(ImageDesc::rgba32f(w, h, format!("media_ocio_work_{clip_idx}")))?;
        enqueue_ocio_lut_pass(
            gpu,
            graph,
            img,
            out,
            &format!("media_ocio_csc_{clip_idx}"),
            ocio_config,
            src_space,
            dst_space,
            false,
        )?;
        Ok((w, h, out))
    } else {
        Ok((w, h, img))
    }
}

fn pack_lut_rgba32f(rgb: &[f32]) -> Vec<f32> {
    let n = rgb.len() / 3;
    let mut out = Vec::with_capacity(n * 4);
    for i in 0..n {
        out.push(rgb[i * 3]);
        out.push(rgb[i * 3 + 1]);
        out.push(rgb[i * 3 + 2]);
        out.push(1.0);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn enqueue_ocio_lut_pass(
    gpu: &GpuDevice,
    graph: &mut RenderGraph,
    src: VirtualImageId,
    dst: VirtualImageId,
    name: &str,
    ocio_config: &str,
    src_space: &str,
    dst_space: &str,
    input_is_linear: bool,
) -> Result<(), RenderError> {
    let baked =
        umbra_ffi::ocio_bake_transform(ocio_config, src_space, dst_space, 65, input_is_linear)
            .map_err(|e| match e {
                umbra_ffi::FfiError::Native { status: umbra_ffi::Status::Unsupported, message } => {
                    RenderError::Unsupported(message)
                }
                other => RenderError::Media(format!(
                    "OCIO bake failed ({src_space} -> {dst_space}): {other}"
                )),
            })?;
    let desc = graph.image_desc(dst).ok_or(RenderError::InvalidDimensions(0, 0))?;
    let dispatch = [desc.width.div_ceil(8), desc.height.div_ceil(8), 1];

    let s3 = baked.size_3d;
    let lut3_rgba = pack_lut_rgba32f(&baked.table_3d);
    let lut3_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("umbra-ocio-lut3d"),
            size: wgpu::Extent3d { width: s3, height: s3, depth_or_array_layers: s3 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
    );
    gpu.queue().write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &lut3_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&lut3_rgba),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(s3 * 16),
            rows_per_image: Some(s3),
        },
        wgpu::Extent3d { width: s3, height: s3, depth_or_array_layers: s3 },
    );
    let lut3_view = Arc::new(lut3_tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D3),
        ..Default::default()
    }));

    let s1 = baked.size_1d.max(2);
    let h1 = if baked.shaper_mode == 2 { 2 } else { 1 };
    let lut1_rgba = if baked.table_1d.is_empty() {
        vec![0.0_f32, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]
    } else {
        pack_lut_rgba32f(&baked.table_1d)
    };
    let lut1_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("umbra-ocio-shaper1d"),
            size: wgpu::Extent3d { width: s1, height: h1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
    );
    gpu.queue().write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &lut1_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&lut1_rgba),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(s1 * 16),
            rows_per_image: Some(h1),
        },
        wgpu::Extent3d { width: s1, height: h1, depth_or_array_layers: 1 },
    );
    let lut1_view = Arc::new(lut1_tex.create_view(&wgpu::TextureViewDescriptor::default()));

    let params: [f32; 16] = [
        baked.size_3d as f32,
        baked.size_1d as f32,
        0.0,
        0.0,
        baked.shaper_min,
        baked.shaper_max,
        1.0,
        baked.shaper_mode as f32,
        baked.domain_min,
        baked.domain_min,
        baked.domain_min,
        0.0,
        baked.domain_max,
        baked.domain_max,
        baked.domain_max,
        0.0,
    ];
    graph.add_compute_pass(ComputePassDesc {
        name: name.to_owned(),
        shader_path: "color/lut3d.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch,
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::SampledTexture(src),
            },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(dst),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&params).to_vec()),
            },
            PassBindingDesc {
                group: 1,
                binding: 1,
                resource: BindingResourceDesc::ExternalSampledView3d(lut3_view),
            },
            PassBindingDesc {
                group: 1,
                binding: 2,
                resource: BindingResourceDesc::ExternalSampledView(lut1_view),
            },
        ],
    })?;
    Ok(())
}

fn add_csc_pass_from_handle(
    graph: &mut RenderGraph,
    src: TextureHandle,
    dst: VirtualImageId,
    name: &str,
    m: DMat3,
    in_tf: f32,
    out_tf: f32,
) -> Result<(), RenderError> {
    let desc = graph.image_desc(dst).ok_or(RenderError::InvalidDimensions(0, 0))?;
    let dispatch = [desc.width.div_ceil(8), desc.height.div_ceil(8), 1];
    let csc_params = CscParams {
        m0: [m.row(0).x as f32, m.row(0).y as f32, m.row(0).z as f32, 0.0],
        m1: [m.row(1).x as f32, m.row(1).y as f32, m.row(1).z as f32, 0.0],
        m2: [m.row(2).x as f32, m.row(2).y as f32, m.row(2).z as f32, 0.0],
        tf: [in_tf, out_tf, 0.0, 100.0],
        mode: [0.0; 4],
    };
    graph.add_compute_pass(ComputePassDesc {
        name: name.to_owned(),
        shader_path: "color/csc.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch,
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::PoolSampledTexture(src),
            },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(dst),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&csc_params).to_vec()),
            },
        ],
    })?;
    Ok(())
}

fn add_csc_pass(
    graph: &mut RenderGraph,
    src: VirtualImageId,
    dst: VirtualImageId,
    name: &str,
    m: DMat3,
    in_tf: f32,
    out_tf: f32,
) -> Result<(), RenderError> {
    add_csc_pass_with_mode(graph, src, dst, name, m, [in_tf, out_tf, 0.0, 100.0], [0.0; 4])
}

fn add_csc_pass_with_mode(
    graph: &mut RenderGraph,
    src: VirtualImageId,
    dst: VirtualImageId,
    name: &str,
    m: DMat3,
    tf: [f32; 4],
    mode: [f32; 4],
) -> Result<(), RenderError> {
    let desc = graph.image_desc(dst).ok_or(RenderError::InvalidDimensions(0, 0))?;
    let dispatch = [desc.width.div_ceil(8), desc.height.div_ceil(8), 1];
    let csc_params = CscParams {
        m0: [m.row(0).x as f32, m.row(0).y as f32, m.row(0).z as f32, 0.0],
        m1: [m.row(1).x as f32, m.row(1).y as f32, m.row(1).z as f32, 0.0],
        m2: [m.row(2).x as f32, m.row(2).y as f32, m.row(2).z as f32, 0.0],
        tf,
        mode,
    };
    graph.add_compute_pass(ComputePassDesc {
        name: name.to_owned(),
        shader_path: "color/csc.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch,
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::SampledTexture(src),
            },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(dst),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&csc_params).to_vec()),
            },
        ],
    })?;
    Ok(())
}

/// CPU reference display transform (`ARCH 7`): `(scene_linear UWG) -> (working_code, display_f32, display_u8)`.
#[must_use]
pub fn cpu_transform_pixel(
    scene_rgba: [f32; 4],
    working: WorkingSpaceChoice,
    output: OutputDisplayChoice,
) -> ([f32; 4], [f32; 4], [u8; 4]) {
    let a = scene_rgba[3];
    let lin_uwg =
        DVec3::new(f64::from(scene_rgba[0]), f64::from(scene_rgba[1]), f64::from(scene_rgba[2]));
    let working_code = match working {
        WorkingSpaceChoice::UwgLinear => lin_uwg,
        WorkingSpaceChoice::UmbraIntermediate => DVec3::new(
            umbra_intermediate::encode(lin_uwg.x),
            umbra_intermediate::encode(lin_uwg.y),
            umbra_intermediate::encode(lin_uwg.z),
        ),
        WorkingSpaceChoice::AcesCct => {
            let ap1 = gamut::conversion(&gamut::UMBRA_WIDE_GAMUT, &gamut::ACES_AP1) * lin_uwg;
            DVec3::new(acescct::encode(ap1.x), acescct::encode(ap1.y), acescct::encode(ap1.z))
        }
    };
    let lin_work = match working {
        WorkingSpaceChoice::UwgLinear => working_code,
        WorkingSpaceChoice::UmbraIntermediate => DVec3::new(
            umbra_intermediate::decode(working_code.x),
            umbra_intermediate::decode(working_code.y),
            umbra_intermediate::decode(working_code.z),
        ),
        WorkingSpaceChoice::AcesCct => DVec3::new(
            acescct::decode(working_code.x),
            acescct::decode(working_code.y),
            acescct::decode(working_code.z),
        ),
    };
    let to_rec709 = match working {
        WorkingSpaceChoice::UwgLinear | WorkingSpaceChoice::UmbraIntermediate => {
            gamut::conversion(&gamut::UMBRA_WIDE_GAMUT, &gamut::REC709)
        }
        WorkingSpaceChoice::AcesCct => gamut::conversion(&gamut::ACES_AP1, &gamut::REC709),
    };
    let lin_709 = to_rec709 * lin_work;
    let disp_rgb = match output {
        OutputDisplayChoice::Rec709Gamma24 => DVec3::new(
            bt1886::encode(lin_709.x.clamp(0.0, 1.0)),
            bt1886::encode(lin_709.y.clamp(0.0, 1.0)),
            bt1886::encode(lin_709.z.clamp(0.0, 1.0)),
        ),
        OutputDisplayChoice::Srgb => DVec3::new(
            srgb::encode(lin_709.x.clamp(0.0, 1.0)),
            srgb::encode(lin_709.y.clamp(0.0, 1.0)),
            srgb::encode(lin_709.z.clamp(0.0, 1.0)),
        ),
    };
    let work_f32 = [working_code.x as f32, working_code.y as f32, working_code.z as f32, a];
    let disp_f32 = [disp_rgb.x as f32, disp_rgb.y as f32, disp_rgb.z as f32, a];
    let u8_out = [
        (disp_rgb.x.clamp(0.0, 1.0) * 255.0).round() as u8,
        (disp_rgb.y.clamp(0.0, 1.0) * 255.0).round() as u8,
        (disp_rgb.z.clamp(0.0, 1.0) * 255.0).round() as u8,
        (f64::from(a).clamp(0.0, 1.0) * 255.0).round() as u8,
    ];
    (work_f32, disp_f32, u8_out)
}

/// GPU viewer session rendering scene-linear + display transform onto a Dear ImGui-compatible
/// `Rgba8UnormSrgb` GPU texture (`M1-12`, `ARCH 7`).
pub struct ViewerGpuSession {
    shaders_root: PathBuf,
    shared_hw: Option<SharedHwDevice>,
    shared_hw_attempted: bool,
    pool: TexturePool,
    shaders: ShaderCache,
    width: u32,
    height: u32,
    scene_pixels: Vec<[f32; 4]>,
    display_pixels: Vec<[f32; 4]>,
    viewer_tex: Option<GpuTexture>,
    viewer_storage_view: Option<wgpu::TextureView>,
    viewer_srgb_view: Option<wgpu::TextureView>,
}

impl ViewerGpuSession {
    #[must_use]
    pub fn new(gpu: &GpuDevice, shaders_root: PathBuf, budget_bytes: Option<u64>) -> Self {
        let cap = budget_bytes.unwrap_or_else(|| gpu.default_pool_budget());
        let shared_hw = create_shared_hw_device(gpu).ok();
        Self {
            shared_hw,
            shared_hw_attempted: true,
            pool: TexturePool::new(cap),
            shaders: ShaderCache::new(shaders_root.clone()),
            shaders_root,
            width: 0,
            height: 0,
            scene_pixels: Vec::new(),
            display_pixels: Vec::new(),
            viewer_tex: None,
            viewer_storage_view: None,
            viewer_srgb_view: None,
        }
    }

    /// Update the render-graph pool budget dynamically (e.g. on DXGI budget change).
    pub fn set_budget(&mut self, budget_bytes: u64) {
        self.pool.set_budget(budget_bytes);
    }

    #[must_use]
    pub fn budget_bytes(&self) -> u64 {
        self.pool.stats().budget_bytes
    }

    /// Rebuild pools, shader cache, and viewer output texture on a recovered/new GPU device (`GV-9`).
    pub fn rebuild(&mut self, budget_bytes: u64) {
        self.shared_hw = None;
        self.shared_hw_attempted = false;
        self.pool = TexturePool::new(budget_bytes);
        self.shaders = ShaderCache::new(self.shaders_root.clone());
        self.width = 0;
        self.height = 0;
        self.scene_pixels.clear();
        self.display_pixels.clear();
        self.viewer_tex = None;
        self.viewer_storage_view = None;
        self.viewer_srgb_view = None;
    }

    #[must_use]
    pub const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[must_use]
    pub fn srgb_view(&self) -> Option<&wgpu::TextureView> {
        self.viewer_srgb_view.as_ref()
    }

    /// Re-render the scene graph on the GPU and update `viewer_srgb_view` through `color/csc.wgsl`
    /// and `color/viewer_blit.wgsl`. Returns `true` when `viewer_tex` was (re)allocated.
    pub fn render_frame(
        &mut self,
        gpu: &GpuDevice,
        project: &Project,
        frame: i64,
        working: WorkingSpaceChoice,
        output: OutputDisplayChoice,
    ) -> Result<bool, RenderError> {
        let plan = prepare_frame_plan(project, frame)?;
        let (w, h) = (plan.width, plan.height);
        if !self.shared_hw_attempted {
            self.shared_hw = create_shared_hw_device(gpu).ok();
            self.shared_hw_attempted = true;
        }

        let mut recreated = false;
        if self.width != w || self.height != h || self.viewer_tex.is_none() {
            let tex = gpu.alloc_texture(
                MemPool::Viewer,
                &wgpu::TextureDescriptor {
                    label: Some("umbra-viewer-display-tex"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
                },
            );
            let storage_view = tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("umbra-viewer-storage-view"),
                format: Some(wgpu::TextureFormat::Rgba8Unorm),
                usage: Some(wgpu::TextureUsages::STORAGE_BINDING),
                ..Default::default()
            });
            let srgb_view = tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("umbra-viewer-srgb-view"),
                format: Some(wgpu::TextureFormat::Rgba8UnormSrgb),
                usage: Some(wgpu::TextureUsages::TEXTURE_BINDING),
                ..Default::default()
            });
            self.viewer_tex = Some(tex);
            self.viewer_storage_view = Some(storage_view);
            self.viewer_srgb_view = Some(srgb_view);
            self.width = w;
            self.height = h;
            recreated = true;
        }

        // 1. Evaluate scene-linear accumulation (`scene_acc`) for pixel-picker ground truth.
        let mut dummy_copied = 0u64;
        let mut scene_graph = RenderGraph::new();
        self.pool.begin_frame();
        let scene_acc = match add_scene_passes(
            gpu,
            self.shared_hw.as_ref(),
            &mut self.pool,
            &mut scene_graph,
            project,
            &plan,
            frame,
            None,
            [0.0, 0.0, 0.0, 1.0],
            &mut dummy_copied,
        ) {
            Ok(id) => id,
            Err(e) => {
                self.pool.end_frame();
                return Err(e);
            }
        };
        let scene_res = scene_graph.execute_and_readback_rgba32f(
            gpu,
            &mut self.pool,
            &mut self.shaders,
            scene_acc,
        );
        self.pool.end_frame();
        self.scene_pixels = scene_res?;

        // 2. Evaluate working-space + output display transform via `color/csc.wgsl`, then blit
        // directly to the GPU `Rgba8Unorm` / `Rgba8UnormSrgb` viewer texture.
        let mut disp_graph = RenderGraph::new();
        self.pool.begin_frame();
        let disp_src = match add_scene_passes(
            gpu,
            self.shared_hw.as_ref(),
            &mut self.pool,
            &mut disp_graph,
            project,
            &plan,
            frame,
            None,
            [0.0, 0.0, 0.0, 1.0],
            &mut dummy_copied,
        ) {
            Ok(id) => id,
            Err(e) => {
                self.pool.end_frame();
                return Err(e);
            }
        };
        let (work_mat, work_out_tf, work_in_tf, disp_mat) = match working {
            WorkingSpaceChoice::UwgLinear => (
                DMat3::IDENTITY,
                0.0,
                0.0,
                gamut::conversion(&gamut::UMBRA_WIDE_GAMUT, &gamut::REC709),
            ),
            WorkingSpaceChoice::UmbraIntermediate => (
                DMat3::IDENTITY,
                1.0,
                1.0,
                gamut::conversion(&gamut::UMBRA_WIDE_GAMUT, &gamut::REC709),
            ),
            WorkingSpaceChoice::AcesCct => (
                gamut::conversion(&gamut::UMBRA_WIDE_GAMUT, &gamut::ACES_AP1),
                2.0,
                2.0,
                gamut::conversion(&gamut::ACES_AP1, &gamut::REC709),
            ),
        };
        let work_img = match disp_graph.create_image(ImageDesc::rgba32f(w, h, "viewer_work")) {
            Ok(id) => id,
            Err(e) => {
                self.pool.end_frame();
                return Err(e.into());
            }
        };
        if let Err(e) = add_csc_pass(
            &mut disp_graph,
            disp_src,
            work_img,
            "viewer_work_csc",
            work_mat,
            0.0,
            work_out_tf,
        ) {
            self.pool.end_frame();
            return Err(e);
        }

        let out_tf = match output {
            OutputDisplayChoice::Rec709Gamma24 => 4.0,
            OutputDisplayChoice::Srgb => 3.0,
        };
        let disp_img = match disp_graph.create_image(ImageDesc::rgba32f(w, h, "viewer_disp")) {
            Ok(id) => id,
            Err(e) => {
                self.pool.end_frame();
                return Err(e.into());
            }
        };
        if let Err(e) = add_csc_pass(
            &mut disp_graph,
            work_img,
            disp_img,
            "viewer_disp_csc",
            disp_mat,
            work_in_tf,
            out_tf,
        ) {
            self.pool.end_frame();
            return Err(e);
        }

        let (disp_handle, disp_pixels) = match disp_graph.execute_keep_and_readback_rgba32f(
            gpu,
            &mut self.pool,
            &mut self.shaders,
            disp_img,
        ) {
            Ok(res) => res,
            Err(e) => {
                self.pool.end_frame();
                return Err(e.into());
            }
        };
        let storage_view = match self.viewer_storage_view.as_ref() {
            Some(v) => v,
            None => {
                self.pool.release(disp_handle);
                self.pool.end_frame();
                return Err(RenderError::InvalidDimensions(w, h));
            }
        };
        let blit_res = RenderGraph::blit_handle_to_rgba8_storage(
            gpu,
            &self.pool,
            &mut self.shaders,
            disp_handle,
            storage_view,
            w,
            h,
        );
        self.pool.release(disp_handle);
        self.pool.end_frame();
        blit_res?;
        self.display_pixels = disp_pixels;

        Ok(recreated)
    }

    /// Sample GPU-computed scene-linear, working-space code, and display values at `[x, y]`.
    #[must_use]
    pub fn pick_pixel(
        &self,
        x: u32,
        y: u32,
        working: WorkingSpaceChoice,
        output: OutputDisplayChoice,
    ) -> Option<PickedPixel> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let cx = x.min(self.width - 1);
        let cy = y.min(self.height - 1);
        let idx = (cy * self.width + cx) as usize;
        let scene_linear = *self.scene_pixels.get(idx)?;
        let display_f32 = *self.display_pixels.get(idx)?;
        let (working_code, _, _) = cpu_transform_pixel(scene_linear, working, output);
        let display_u8 = [
            (f64::from(display_f32[0]).clamp(0.0, 1.0) * 255.0).round() as u8,
            (f64::from(display_f32[1]).clamp(0.0, 1.0) * 255.0).round() as u8,
            (f64::from(display_f32[2]).clamp(0.0, 1.0) * 255.0).round() as u8,
            (f64::from(display_f32[3]).clamp(0.0, 1.0) * 255.0).round() as u8,
        ];
        Some(PickedPixel { x: cx, y: cy, scene_linear, working_code, display_f32, display_u8 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes;

    #[test]
    fn viewer_display_transforms_match_cpu_and_solid_grey_golden()
    -> Result<(), Box<dyn std::error::Error>> {
        let gpu = GpuDevice::new(&GpuConfig::from_env()?)?;
        let shaders_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let mut session = ViewerGpuSession::new(&gpu, shaders_root, None);

        let project = scenes::build("solid_grey")?;
        let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden/expected/solid_grey_f0.png");
        let golden = image::open(&golden_path)?.to_rgba8();
        let cx = golden.width() / 2;
        let cy = golden.height() / 2;
        let golden_center = golden.get_pixel(cx, cy).0;

        for working in WorkingSpaceChoice::ALL {
            for output in OutputDisplayChoice::ALL {
                session.render_frame(&gpu, &project, 0, working, output)?;
                let picked =
                    session.pick_pixel(cx, cy, working, output).ok_or("missing center pick")?;
                for c in 0..3 {
                    assert!(
                        (picked.scene_linear[c] - 0.18).abs() < 1e-4,
                        "scene_linear mismatch on {working:?}/{output:?}: {:?}",
                        picked.scene_linear
                    );
                }
                assert!((picked.scene_linear[3] - 1.0).abs() < 1e-4);

                let (cpu_work, cpu_disp, cpu_u8) =
                    cpu_transform_pixel(picked.scene_linear, working, output);
                for c in 0..3 {
                    assert!(
                        (picked.working_code[c] - cpu_work[c]).abs() < 1e-4,
                        "working_code mismatch on {working:?}: got {:?}, cpu {:?}",
                        picked.working_code,
                        cpu_work
                    );
                    assert!(
                        (picked.display_f32[c] - cpu_disp[c]).abs() < 1e-3,
                        "display_f32 mismatch on {working:?}/{output:?}: got {:?}, cpu {:?}",
                        picked.display_f32,
                        cpu_disp
                    );
                }
                assert_eq!(picked.display_u8, cpu_u8);
                if matches!(output, OutputDisplayChoice::Rec709Gamma24) {
                    assert_eq!(picked.display_u8, golden_center);
                }
            }
        }

        // Also check non-neutral gradient center pixel in ACEScct (Bradford D65<->D60) and UWG/UI.
        let grad = scenes::build("gradient_over_solid")?;
        for working in WorkingSpaceChoice::ALL {
            for output in OutputDisplayChoice::ALL {
                session.render_frame(&gpu, &grad, 0, working, output)?;
                let picked = session
                    .pick_pixel(cx, cy, working, output)
                    .ok_or("missing gradient center pick")?;
                let (_cpu_w, cpu_disp, cpu_u8) =
                    cpu_transform_pixel(picked.scene_linear, working, output);
                for c in 0..3 {
                    assert!(
                        (picked.display_f32[c] - cpu_disp[c]).abs() < 1e-3,
                        "gradient display_f32 mismatch on {working:?}/{output:?}: gpu={:?}, cpu={:?}",
                        picked.display_f32,
                        cpu_disp
                    );
                    assert!(
                        picked.display_u8[c].abs_diff(cpu_u8[c]) <= 1,
                        "gradient u8 mismatch on {working:?}/{output:?}: gpu={:?}, cpu={:?}",
                        picked.display_u8,
                        cpu_u8
                    );
                }
            }
        }
        Ok(())
    }

    /// VG-EDT-002: every composite mode on 1 000 random premultiplied pixel pairs (values up to
    /// 1.5, so the excess rule is exercised) equals the CPU twin within 1e-5 (relative above 1).
    #[test]
    fn composite_modes_gpu_match_cpu_vg_edt_002() -> Result<(), Box<dyn std::error::Error>> {
        let gpu = GpuDevice::new(&GpuConfig::from_env()?)?;
        let mut pool = TexturePool::new(256 << 20);
        let mut shaders =
            ShaderCache::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders"));
        let (w, h) = (40_u32, 25_u32);
        let mut seed = 0x9e37_79b9_u32;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        let mut px = || {
            let a = 0.05 + 0.95 * rnd();
            [1.5 * rnd() * a, 1.5 * rnd() * a, 1.5 * rnd() * a, a]
        };
        let bg: Vec<[f32; 4]> = (0..w * h).map(|_| px()).collect();
        let fg: Vec<[f32; 4]> = (0..w * h).map(|_| px()).collect();
        let k = [BT709.kr, BT709.kg, BT709.kb];
        for mode in 0..29_u32 {
            let opacity = 0.25 + 0.75 * (mode as f32 / 28.0);
            let mut graph = RenderGraph::new();
            let mut upload = |data: &[[f32; 4]], label: &'static str| {
                stage_plane_upload(
                    &gpu,
                    &mut pool,
                    &mut graph,
                    PlaneUploadSpec {
                        width: w,
                        height: h,
                        format: wgpu::TextureFormat::Rgba32Float,
                        packing: PlanePacking::Direct { src_row_bytes: w as usize * 16 },
                        src_data: bytemuck::cast_slice(data),
                        label,
                    },
                )
            };
            let (b_tex, f_tex) = (upload(&bg, "vg-edt-002-bg")?, upload(&fg, "vg-edt-002-fg")?);
            let out = graph.create_image(ImageDesc::rgba32f(w, h, "vg_edt_002".to_owned()))?;
            let params = BlendParams {
                a: [mode as f32, opacity, 0.0, 0.0],
                luma_k: [k[0], k[1], k[2], 0.0],
            };
            graph.add_compute_pass(ComputePassDesc {
                name: format!("blend_mode_{mode}"),
                shader_path: "compositing/blend_modes.wgsl".to_owned(),
                entry_point: "cs_main".to_owned(),
                dispatch: [w.div_ceil(8), h.div_ceil(8), 1],
                bindings: vec![
                    PassBindingDesc {
                        group: 0,
                        binding: 0,
                        resource: BindingResourceDesc::PoolSampledTexture(b_tex),
                    },
                    PassBindingDesc {
                        group: 0,
                        binding: 1,
                        resource: BindingResourceDesc::StorageWriteTexture(out),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 0,
                        resource: BindingResourceDesc::Uniform(
                            bytemuck::bytes_of(&params).to_vec(),
                        ),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 1,
                        resource: BindingResourceDesc::PoolSampledTexture(f_tex),
                    },
                ],
            })?;
            let got = graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, out)?;
            for (i, g) in got.iter().enumerate() {
                let c = crate::blend::composite(mode, bg[i], fg[i], opacity, k);
                for ch in 0..4 {
                    let tol = 1e-5 * c[ch].abs().max(1.0);
                    assert!(
                        (g[ch] - c[ch]).abs() <= tol,
                        "mode {mode} pixel {i} ch {ch}: gpu {} cpu {} (bg {:?} fg {:?})",
                        g[ch],
                        c[ch],
                        bg[i],
                        fg[i]
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn simulated_device_loss_recovers_and_matches_golden() -> Result<(), Box<dyn std::error::Error>>
    {
        let shaders_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let mut renderer = GpuRenderer::new(&GpuConfig::from_env()?, shaders_root)?;
        assert!(renderer.pool_budget_bytes() > 0);
        let project = scenes::build("solid_grey")?;
        let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden/expected/solid_grey_f0.png");
        let expected = image::open(&golden_path)?.to_rgba8();

        for _ in 0..30 {
            let _ = renderer.render_frame(&project, 0, None)?;
        }
        renderer.simulate_device_loss("simulated device loss after 30 frames");
        assert!(renderer.gpu().is_lost());
        let next = renderer.render_frame(&project, 0, None)?;
        assert_eq!(renderer.recovery_count(), 1);
        assert!(!renderer.gpu().is_lost());
        assert_eq!(next.dimensions(), expected.dimensions());
        let max_diff = next
            .pixels()
            .zip(expected.pixels())
            .flat_map(|(a, b)| a.0.iter().zip(b.0.iter()).map(|(x, y)| x.abs_diff(*y)))
            .max()
            .unwrap_or(0);
        assert_eq!(max_diff, 0, "recovered frame must equal solid_grey golden");
        Ok(())
    }

    /// M3-15: the GPU Frame Blend pass equals the CPU reference (scene-linear).
    #[test]
    fn retime_frame_blend_gpu_matches_cpu() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("umbra_retime_gpu_{}", std::process::id()));
        let project = crate::render_ref::retime_fixture(
            &dir,
            umbra_core::timeline::RetimeInterpolation::FrameBlend,
        )?;
        let shaders_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let mut r = GpuRenderer::new(&GpuConfig::from_env()?, shaders_root)?;
        for t in [0, 1, 3] {
            let (_, _, gpu) = r.render_frame_rgba32f(&project, t, Some(&dir))?;
            // The readback is display-encoded: encode the CPU scene-linear frame the same way.
            let plan = prepare_frame_plan(&project, t)?;
            let ResolvedOutput::Analytic(xf) = plan.output else {
                return Err("expected analytic output".into());
            };
            let cpu = crate::render_ref::render_linear(&project, t, Some(&dir))?;
            for (g, c) in gpu.iter().zip(&cpu) {
                let want = umbra_color::color_mgmt::apply_output_transform(
                    [f64::from(c[0]), f64::from(c[1]), f64::from(c[2])],
                    &xf,
                );
                for (k, v) in want.into_iter().enumerate() {
                    assert!(
                        (f64::from(g[k]) - v.clamp(0.0, 1.0)).abs() < 1e-4,
                        "frame {t}: gpu {g:?} cpu {c:?}"
                    );
                }
            }
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    /// Photo page adjustment cases (M3-17): name, setting and three values.
    type PhotoCase = (&'static str, fn(&mut umbra_core::project::PhotoSettings, f32), [f32; 3]);

    fn photo_cases() -> Vec<PhotoCase> {
        vec![
            ("temp", |s, v| s.grade.temp = v, [-1500.0, 800.0, 2000.0]),
            ("tint", |s, v| s.grade.tint = v, [-50.0, 25.0, 60.0]),
            ("lift", |s, v| s.grade.lift.y = v, [-0.05, 0.03, 0.08]),
            ("gamma", |s, v| s.grade.gamma.y = v, [-0.2, 0.1, 0.25]),
            ("gain", |s, v| s.grade.gain.y = v, [0.7, 1.2, 1.5]),
            ("contrast", |s, v| s.grade.contrast = v, [0.7, 1.3, 1.6]),
            (
                "pivot",
                |s, v| {
                    s.grade.contrast = 1.4;
                    s.grade.pivot = v;
                },
                [0.3, 0.5, 0.6],
            ),
            ("midtone_detail", |s, v| s.grade.midtone_detail = v, [-60.0, 40.0, 100.0]),
            ("shadows", |s, v| s.grade.shadows = v, [-50.0, 50.0, 100.0]),
            ("highlights", |s, v| s.grade.highlights = v, [-50.0, 50.0, 100.0]),
            ("saturation", |s, v| s.grade.saturation = v, [0.0, 30.0, 80.0]),
            ("hue", |s, v| s.grade.hue = v, [20.0, 60.0, 85.0]),
            (
                "transform",
                |s, v| {
                    s.rotate = v as u8;
                    s.flip_h = v > 1.5;
                    s.crop = [0.1, 0.0, 0.0, 0.2];
                },
                [1.0, 2.0, 3.0],
            ),
        ]
    }

    /// M3-17 acceptance: every Photo adjustment at three values; the CPU frame equals its golden
    /// (`tests/golden/expected/photo/`), the GPU frame is within 1 code value of the CPU frame.
    /// `UMBRA_BLESS=1` rewrites the goldens.
    #[test]
    fn photo_adjustments_gpu_match_cpu_goldens() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("umbra_photo_gpu_{}", std::process::id()));
        let mut project = crate::render_ref::photo_fixture(&dir)?;
        let golden =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden/expected/photo");
        let bless = std::env::var_os("UMBRA_BLESS").is_some();
        std::fs::create_dir_all(&golden)?;
        let shaders_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let mut r = GpuRenderer::new(&GpuConfig::from_env()?, shaders_root)?;
        let media = project.media_pool.items[0].id;
        for (name, set, values) in photo_cases() {
            for (i, v) in values.into_iter().enumerate() {
                let mut s = umbra_core::project::PhotoSettings { media, ..Default::default() };
                set(&mut s, v);
                project.media_pool.photos = vec![s];
                let cpu = crate::render_ref::render_frame(&project, 0, Some(&dir))?;
                let gpu = r.render_frame(&project, 0, Some(&dir))?;
                let path = golden.join(format!("{name}_{i}.png"));
                if bless {
                    cpu.save(&path)?;
                }
                let want = image::open(&path)?.to_rgba8();
                assert_eq!(
                    cpu.as_raw(),
                    want.as_raw(),
                    "{name} {v}: CPU differs from {}",
                    path.display()
                );
                let max = cpu
                    .as_raw()
                    .iter()
                    .zip(gpu.as_raw())
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap_or(0);
                assert!(max <= 1, "{name} {v}: GPU differs from CPU by {max}");
                // Each case changes the picture.
                if name != "transform" {
                    let neutral = {
                        let mut p = project.clone();
                        p.media_pool.photos.clear();
                        crate::render_ref::render_frame(&p, 0, Some(&dir))?
                    };
                    assert_ne!(cpu.as_raw(), neutral.as_raw(), "{name} {v} has no effect");
                }
            }
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
