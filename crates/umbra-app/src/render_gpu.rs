//! GPU render-graph backend for `--render-test --backend gpu` (TASKS.md M1-07).
//!
//! Translates the active timeline stack at `frame` into an `umbra_gpu::graph::RenderGraph`
//! of `Rgba32Float` compute passes (`generator.wgsl`, `blend_modes.wgsl`, `csc.wgsl`),
//! executes in one submit, and converts the display-referred readback to 8-bit PNG.

use crate::hardware;
use crate::render_ref::{FramePlan, Image, OutputTransfer, RenderError, prepare_frame_plan};
use bytemuck::{Pod, Zeroable};
use image::Rgba;
use std::path::PathBuf;
use umbra_color::gamut::{self, DMat3, DVec3};
use umbra_color::luma::BT709;
use umbra_color::transfer::{acescct, bt1886, srgb, umbra_intermediate};
use umbra_core::project::Project;
use umbra_core::timeline::{ClipSource, Generator};
use umbra_ffi::{DxgiAdapterMemoryInfo, DxgiBudgetWatcher};
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph, VirtualImageId,
};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;
use umbra_gpu::wgpu;
use umbra_ui::viewer::{OutputDisplayChoice, PickedPixel, WorkingSpaceChoice};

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
}

/// Stateful GPU renderer holding the wgpu device, texture pool, shader cache, and DXGI budget watcher.
pub struct GpuRenderer {
    config: GpuConfig,
    shaders_root: PathBuf,
    gpu: GpuDevice,
    pool: TexturePool,
    shaders: ShaderCache,
    budget_watcher: DxgiBudgetWatcher,
    dxgi_info: DxgiAdapterMemoryInfo,
    recovery_count: u64,
}

impl GpuRenderer {
    pub fn new(config: &GpuConfig, shaders_root: PathBuf) -> Result<Self, RenderError> {
        let gpu = GpuDevice::new(config)?;
        let (dxgi_info, _, budgets) = hardware::query_adapter_memory(gpu.info());
        let budget_watcher =
            DxgiBudgetWatcher::open(gpu.info().vendor, gpu.info().device, &gpu.info().name);
        let pool = TexturePool::new(budgets.render_graph_bytes);
        let shaders = ShaderCache::new(shaders_root.clone());
        Ok(Self {
            config: config.clone(),
            shaders_root,
            gpu,
            pool,
            shaders,
            budget_watcher,
            dxgi_info,
            recovery_count: 0,
        })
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
        let (dxgi_info, _, budgets) = hardware::query_adapter_memory(new_gpu.info());
        let watcher = DxgiBudgetWatcher::open(
            new_gpu.info().vendor,
            new_gpu.info().device,
            &new_gpu.info().name,
        );
        self.gpu = new_gpu;
        self.dxgi_info = dxgi_info;
        self.budget_watcher = watcher;
        self.pool = TexturePool::new(budgets.render_graph_bytes);
        self.shaders = ShaderCache::new(self.shaders_root.clone());
        self.recovery_count += 1;
        Ok(())
    }

    /// Check OS DXGI budget changes and recover automatically if the GPU device was lost.
    pub fn poll_budget_and_recover(&mut self) -> Result<bool, RenderError> {
        if let Some(updated) = self.budget_watcher.poll_changed() {
            let os = hardware::dxgi_to_os_snapshot(&updated);
            let budgets = self.gpu.budgets_with_os(os);
            self.pool.set_budget(budgets.render_graph_bytes);
            self.dxgi_info = updated;
        }
        if self.gpu.is_lost() {
            self.recover()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn render_frame(&mut self, project: &Project, frame: i64) -> Result<Image, RenderError> {
        let _ = self.poll_budget_and_recover()?;
        let plan = prepare_frame_plan(project, frame)?;
        let (w, h) = (plan.width, plan.height);

        let mut graph = RenderGraph::new();
        let acc = add_scene_passes(&mut graph, &plan)?;

        let out_img = graph.create_image(ImageDesc::rgba32f(w, h, "display_out"))?;
        let m = plan.to_display.unwrap_or(DMat3::IDENTITY);
        let out_tf = match plan.output_transfer {
            OutputTransfer::Srgb => 3.0,
            OutputTransfer::Rec709Gamma24 => 4.0,
        };
        add_csc_pass(&mut graph, acc, out_img, "output_csc", m, 0.0, out_tf)?;

        self.pool.begin_frame();
        let res = graph.execute_and_readback_rgba32f(
            &self.gpu,
            &mut self.pool,
            &mut self.shaders,
            out_img,
        );
        self.pool.end_frame();
        let pixels = res?;

        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let px = pixels[(y * w + x) as usize];
                let r = (f64::from(px[0]).clamp(0.0, 1.0) * 255.0).round() as u8;
                let g = (f64::from(px[1]).clamp(0.0, 1.0) * 255.0).round() as u8;
                let b = (f64::from(px[2]).clamp(0.0, 1.0) * 255.0).round() as u8;
                img.put_pixel(x, y, Rgba([r, g, b, 255]));
            }
        }
        Ok(img)
    }
}

fn add_scene_passes(
    graph: &mut RenderGraph,
    plan: &FramePlan<'_>,
) -> Result<VirtualImageId, RenderError> {
    let (w, h) = (plan.width, plan.height);
    let dispatch = [w.div_ceil(8), h.div_ceil(8), 1];
    let mut acc = graph.create_image(ImageDesc::rgba32f(w, h, "bg_black"))?;
    let bg_params =
        GenParams { from_rgba: [0.0, 0.0, 0.0, 1.0], to_rgba: [0.0; 4], opts: [0.0; 4] };
    graph.add_compute_pass(ComputePassDesc {
        name: "bg_solid".to_owned(),
        shader_path: "compositing/generator.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch,
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::StorageWriteTexture(acc),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&bg_params).to_vec()),
            },
        ],
    })?;

    for (idx, clip) in plan.stack.iter().enumerate() {
        let ClipSource::Generator(gen_kind) = &clip.source else {
            return Err(RenderError::Unsupported("non-generator clip source (M2/M3)".into()));
        };
        let gen_params = match gen_kind {
            Generator::Solid { rgba } => {
                GenParams { from_rgba: *rgba, to_rgba: [0.0; 4], opts: [0.0; 4] }
            }
            Generator::Gradient { from, to, angle_deg } => {
                let (sin_a, cos_a) = angle_deg.to_radians().sin_cos();
                GenParams { from_rgba: *from, to_rgba: *to, opts: [1.0, cos_a, sin_a, 0.0] }
            }
            Generator::Text { .. } => {
                return Err(RenderError::Unsupported("text generator (M3-12)".into()));
            }
        };

        let clip_img = graph.create_image(ImageDesc::rgba32f(w, h, format!("clip_{idx}")))?;
        graph.add_compute_pass(ComputePassDesc {
            name: format!("gen_{idx}"),
            shader_path: "compositing/generator.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch,
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::StorageWriteTexture(clip_img),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(
                        bytemuck::bytes_of(&gen_params).to_vec(),
                    ),
                },
            ],
        })?;

        let next_acc = graph.create_image(ImageDesc::rgba32f(w, h, format!("acc_{idx}")))?;
        let blend_params = BlendParams {
            a: [0.0 /* CompositeMode::Normal */, clip.opacity, 0.0, 0.0],
            luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
        };
        graph.add_compute_pass(ComputePassDesc {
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
                    resource: BindingResourceDesc::SampledTexture(clip_img),
                },
            ],
        })?;
        acc = next_acc;
    }

    Ok(acc)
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
    let desc = graph.image_desc(dst).ok_or(RenderError::InvalidDimensions(0, 0))?;
    let dispatch = [desc.width.div_ceil(8), desc.height.div_ceil(8), 1];
    let csc_params = CscParams {
        m0: [m.row(0).x as f32, m.row(0).y as f32, m.row(0).z as f32, 0.0],
        m1: [m.row(1).x as f32, m.row(1).y as f32, m.row(1).z as f32, 0.0],
        m2: [m.row(2).x as f32, m.row(2).y as f32, m.row(2).z as f32, 0.0],
        tf: [in_tf, out_tf, 0.0, 0.0],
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
    pool: TexturePool,
    shaders: ShaderCache,
    width: u32,
    height: u32,
    scene_pixels: Vec<[f32; 4]>,
    display_pixels: Vec<[f32; 4]>,
    viewer_tex: Option<wgpu::Texture>,
    viewer_storage_view: Option<wgpu::TextureView>,
    viewer_srgb_view: Option<wgpu::TextureView>,
}

impl ViewerGpuSession {
    #[must_use]
    pub fn new(gpu: &GpuDevice, shaders_root: PathBuf, budget_bytes: Option<u64>) -> Self {
        let cap = budget_bytes.unwrap_or_else(|| gpu.default_pool_budget());
        Self {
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

        let mut recreated = false;
        if self.width != w || self.height != h || self.viewer_tex.is_none() {
            let tex = gpu.device().create_texture(&wgpu::TextureDescriptor {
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
            });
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
        let mut scene_graph = RenderGraph::new();
        let scene_acc = add_scene_passes(&mut scene_graph, &plan)?;
        self.pool.begin_frame();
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
        let disp_src = add_scene_passes(&mut disp_graph, &plan)?;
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
        let work_img = disp_graph.create_image(ImageDesc::rgba32f(w, h, "viewer_work"))?;
        add_csc_pass(
            &mut disp_graph,
            disp_src,
            work_img,
            "viewer_work_csc",
            work_mat,
            0.0,
            work_out_tf,
        )?;

        let out_tf = match output {
            OutputDisplayChoice::Rec709Gamma24 => 4.0,
            OutputDisplayChoice::Srgb => 3.0,
        };
        let disp_img = disp_graph.create_image(ImageDesc::rgba32f(w, h, "viewer_disp"))?;
        add_csc_pass(
            &mut disp_graph,
            work_img,
            disp_img,
            "viewer_disp_csc",
            disp_mat,
            work_in_tf,
            out_tf,
        )?;

        self.pool.begin_frame();
        let (disp_handle, disp_pixels) = disp_graph.execute_keep_and_readback_rgba32f(
            gpu,
            &mut self.pool,
            &mut self.shaders,
            disp_img,
        )?;
        let storage_view =
            self.viewer_storage_view.as_ref().ok_or(RenderError::InvalidDimensions(w, h))?;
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
        let gpu = GpuDevice::new(&GpuConfig::default())?;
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

    #[test]
    fn simulated_device_loss_recovers_and_matches_golden() -> Result<(), Box<dyn std::error::Error>>
    {
        let shaders_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let mut renderer = GpuRenderer::new(&GpuConfig::default(), shaders_root)?;
        assert!(renderer.pool_budget_bytes() > 0);
        let project = scenes::build("solid_grey")?;
        let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden/expected/solid_grey_f0.png");
        let expected = image::open(&golden_path)?.to_rgba8();

        for _ in 0..30 {
            let _ = renderer.render_frame(&project, 0)?;
        }
        renderer.simulate_device_loss("simulated device loss after 30 frames");
        assert!(renderer.gpu().is_lost());
        let next = renderer.render_frame(&project, 0)?;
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
}
