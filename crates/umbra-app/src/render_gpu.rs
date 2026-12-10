//! GPU render-graph backend for `--render-test --backend gpu` (TASKS.md M1-07).
//!
//! Translates the active timeline stack at `frame` into an `umbra_gpu::graph::RenderGraph`
//! of `Rgba32Float` compute passes (`generator.wgsl`, `blend_modes.wgsl`, `csc.wgsl`),
//! executes in one submit, and converts the display-referred readback to 8-bit PNG.

use crate::render_ref::{Image, OutputTransfer, RenderError, prepare_frame_plan};
use bytemuck::{Pod, Zeroable};
use image::Rgba;
use std::path::PathBuf;
use umbra_color::gamut::DMat3;
use umbra_color::luma::BT709;
use umbra_core::project::Project;
use umbra_core::timeline::{ClipSource, Generator};
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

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

/// Stateful GPU renderer holding the wgpu device, texture pool, and shader cache.
pub struct GpuRenderer {
    gpu: GpuDevice,
    pool: TexturePool,
    shaders: ShaderCache,
}

impl GpuRenderer {
    pub fn new(config: &GpuConfig, shaders_root: PathBuf) -> Result<Self, RenderError> {
        let gpu = GpuDevice::new(config)?;
        let pool = TexturePool::new(gpu.default_pool_budget());
        let shaders = ShaderCache::new(shaders_root);
        Ok(Self { gpu, pool, shaders })
    }

    pub fn render_frame(&mut self, project: &Project, frame: i64) -> Result<Image, RenderError> {
        let plan = prepare_frame_plan(project, frame)?;
        let (w, h) = (plan.width, plan.height);
        let dispatch = [w.div_ceil(8), h.div_ceil(8), 1];

        let mut graph = RenderGraph::new();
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

        let out_img = graph.create_image(ImageDesc::rgba32f(w, h, "display_out"))?;
        let m = plan.to_display.unwrap_or(DMat3::IDENTITY);
        let out_tf = match plan.output_transfer {
            OutputTransfer::Srgb => 3.0,
            OutputTransfer::Rec709Gamma24 => 4.0,
        };
        let csc_params = CscParams {
            m0: [m.row(0).x as f32, m.row(0).y as f32, m.row(0).z as f32, 0.0],
            m1: [m.row(1).x as f32, m.row(1).y as f32, m.row(1).z as f32, 0.0],
            m2: [m.row(2).x as f32, m.row(2).y as f32, m.row(2).z as f32, 0.0],
            tf: [0.0, out_tf, 0.0, 0.0],
        };
        graph.add_compute_pass(ComputePassDesc {
            name: "output_csc".to_owned(),
            shader_path: "color/csc.wgsl".to_owned(),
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
                    resource: BindingResourceDesc::StorageWriteTexture(out_img),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(
                        bytemuck::bytes_of(&csc_params).to_vec(),
                    ),
                },
            ],
        })?;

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
