//! CPU reference renderer — the oracle for GPU golden images (ARCHITECTURE §9.2).
//!
//! Scope today: generator, media, compound and adjustment clips with input sizing, the clip
//! transform, crop with softness and opacity (M3-07), the Normal composite mode,
//! scene-linear working space -> Rec.709/BT.1886 or sRGB output.
//! Every other clip source, composite mode or output space returns
//! [`RenderError::Unsupported`] (exit code 3), never a wrong image.
//! Milestones extend it in lock-step with the GPU renderer (TASKS.md).

use std::path::Path;

use image::{ImageBuffer, Rgba};
use umbra_app::media_source::{
    MediaLoadError, loaded_frame_to_cpu_working_rgba32f_with_ocio, ocio_input_color_space,
    ocio_working_linear_space,
};
use umbra_color::color_mgmt::{OutputTransform, TransferKind, apply_output_transform};
use umbra_color::gamut;
use umbra_color::luma::BT709;
use umbra_core::project::{ColorScience, GamutMapping, OutputDrt, OutputSpace, Project};
use umbra_core::timeline::{Clip, ClipSource, Generator, RetimeInterpolation};
use umbra_core::transition::{Layer, video_layers_at};

#[derive(Debug)]
pub enum RenderError {
    Unsupported(String),
    NoTimeline,
    InvalidDimensions(u32, u32),
    Media(String),
    Gpu(umbra_gpu::error::GpuError),
    /// A clip in a camera format that needs a licensed SDK (EMAD 3.6); holds the user message.
    LicenceRequired(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(s) => write!(f, "unsupported: {s}"),
            Self::NoTimeline => write!(f, "project has no active timeline"),
            Self::InvalidDimensions(w, h) => write!(f, "invalid timeline dimensions {w}x{h}"),
            Self::Media(s) => write!(f, "media render error: {s}"),
            Self::Gpu(e) => write!(f, "gpu render error: {e}"),
            Self::LicenceRequired(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for RenderError {}

impl From<umbra_gpu::error::GpuError> for RenderError {
    fn from(value: umbra_gpu::error::GpuError) -> Self {
        Self::Gpu(value)
    }
}

impl From<MediaLoadError> for RenderError {
    fn from(value: MediaLoadError) -> Self {
        match value {
            MediaLoadError::Unsupported(s) => Self::Unsupported(s),
            MediaLoadError::Failed(s) => Self::Media(s),
        }
    }
}

pub type Image = ImageBuffer<Rgba<u8>, Vec<u8>>;

#[derive(Debug, Clone)]
pub(crate) enum ResolvedOutput {
    Analytic(OutputTransform),
    Ocio { view: String },
}

pub(crate) struct FramePlan<'a> {
    pub width: u32,
    pub height: u32,
    pub color_science: ColorScience,
    pub output: ResolvedOutput,
    pub ocio_config: String,
    pub stack: Vec<Layer<'a>>,
}

/// Validate project/frame parity scope shared by CPU reference and GPU backends.
pub(crate) fn prepare_frame_plan(
    project: &Project,
    frame: i64,
) -> Result<FramePlan<'_>, RenderError> {
    let tl_id = project.active_timeline.ok_or(RenderError::NoTimeline)?;
    let tl = project.timeline(tl_id).ok_or(RenderError::NoTimeline)?;
    let (width, height) = (project.settings.timeline_width, project.settings.timeline_height);
    if width == 0 || height == 0 {
        return Err(RenderError::InvalidDimensions(width, height));
    }

    let color_science = project.settings.color_science;
    let working_primaries = match color_science {
        ColorScience::UmbraManaged => Some(gamut::UMBRA_WIDE_GAMUT),
        ColorScience::AcesCct => Some(gamut::ACES_AP1),
        ColorScience::Unmanaged => None,
    };
    let cm = project.settings.color_management;
    let tone_map = cm.output_drt == OutputDrt::UmbraToneMap;
    let gamut_compress = cm.gamut_mapping == GamutMapping::SaturationCompression;
    let lmax_in = (f64::from(cm.working_luminance_nits) / 100.0).max(0.2);

    let output = match &project.settings.output_space {
        OutputSpace::Rec709Gamma24 => ResolvedOutput::Analytic(OutputTransform::new(
            working_primaries.as_ref(),
            &gamut::REC709,
            TransferKind::Rec709Gamma24,
            lmax_in,
            1.0,
            tone_map,
            gamut_compress,
        )),
        OutputSpace::Rec709Gamma22 => ResolvedOutput::Analytic(OutputTransform::new(
            working_primaries.as_ref(),
            &gamut::REC709,
            TransferKind::Rec709Gamma22,
            lmax_in,
            1.0,
            tone_map,
            gamut_compress,
        )),
        OutputSpace::Srgb => ResolvedOutput::Analytic(OutputTransform::new(
            working_primaries.as_ref(),
            &gamut::REC709,
            TransferKind::Srgb,
            lmax_in,
            1.0,
            tone_map,
            gamut_compress,
        )),
        OutputSpace::P3D65Pq1000 => ResolvedOutput::Analytic(OutputTransform::new(
            working_primaries.as_ref(),
            &gamut::P3_D65,
            TransferKind::Pq,
            lmax_in,
            10.0,
            tone_map,
            gamut_compress,
        )),
        OutputSpace::Rec2100Pq1000 => ResolvedOutput::Analytic(OutputTransform::new(
            working_primaries.as_ref(),
            &gamut::REC2020,
            TransferKind::Pq,
            lmax_in,
            10.0,
            tone_map,
            gamut_compress,
        )),
        OutputSpace::Rec2100Hlg => ResolvedOutput::Analytic(OutputTransform::new(
            working_primaries.as_ref(),
            &gamut::REC2020,
            TransferKind::Hlg,
            lmax_in,
            10.0,
            tone_map,
            gamut_compress,
        )),
        OutputSpace::Ocio { view, .. } => {
            if !umbra_ffi::color_backend_info().ocio_enabled {
                return Err(RenderError::Unsupported(
                    "OCIO output space requires UMBRA_WITH_OCIO=ON (M4-01)".into(),
                ));
            }
            ResolvedOutput::Ocio { view: view.clone() }
        }
    };

    let stack = video_layers_at(tl, frame);
    validate_stack(project, &stack, frame, 0)?;
    Ok(FramePlan {
        width,
        height,
        color_science,
        output,
        ocio_config: project.settings.ocio_config.clone(),
        stack,
    })
}

/// Lay out a text clip with its colours in the project's scene-linear space (EMAD 11).
pub(crate) fn text_layer(
    project: &Project,
    text: &str,
    font: &str,
    size_px: f32,
    rgba: [f32; 4],
    style: &umbra_core::timeline::TextStyle,
    frame_size: (u32, u32),
) -> Result<std::sync::Arc<crate::text::TextLayer>, RenderError> {
    let working = match project.settings.color_science {
        ColorScience::UmbraManaged => Some(gamut::UMBRA_WIDE_GAMUT),
        ColorScience::AcesCct => Some(gamut::ACES_AP1),
        ColorScience::Unmanaged => None,
    };
    let (transfer, dst) = match project.settings.output_space {
        OutputSpace::Srgb => (TransferKind::Srgb, gamut::REC709),
        OutputSpace::Rec709Gamma22 => (TransferKind::Rec709Gamma22, gamut::REC709),
        OutputSpace::P3D65Pq1000 => (TransferKind::Pq, gamut::P3_D65),
        OutputSpace::Rec2100Pq1000 => (TransferKind::Pq, gamut::REC2020),
        OutputSpace::Rec2100Hlg => (TransferKind::Hlg, gamut::REC2020),
        OutputSpace::Rec709Gamma24 | OutputSpace::Ocio { .. } => {
            (TransferKind::Rec709Gamma24, gamut::REC709)
        }
    };
    let to_display = working.map(|src| gamut::conversion(&src, &dst));
    let spec = crate::text::TextSpec { text, font, size_px, rgba, style };
    crate::text::layout(&spec, frame_size, &|c| {
        crate::text::to_scene_linear(c, transfer, to_display)
    })
}

/// Deepest compound nesting rendered; deeper (or self-referencing) compounds are rejected.
pub(crate) const MAX_COMPOUND_DEPTH: usize = 8;

/// Clips of the timeline nested in compound clip `c` at timeline frame `frame`, with the nested
/// frame (the retimed source frame, M3-15).
pub(crate) fn compound_stack<'a>(
    project: &'a Project,
    c: &Clip,
    id: umbra_core::ids::TimelineId,
    frame: i64,
) -> Result<(Vec<Layer<'a>>, i64), RenderError> {
    let nested = project.timeline(id).ok_or_else(|| {
        RenderError::Unsupported(format!("compound clip timeline {id:?} is missing"))
    })?;
    let f = umbra_core::retime::source_frame(c, frame);
    Ok((video_layers_at(nested, f), f))
}

/// Clips of a layer with the opacity each contributes (none for an empty transition side).
pub(crate) fn layer_clips<'a>(layer: &Layer<'a>) -> [Option<&'a Clip>; 2] {
    match *layer {
        Layer::Clip(c) => [Some(c), None],
        Layer::Transition { from, to, .. } => [from, to],
    }
}

fn validate_stack(
    project: &Project,
    stack: &[Layer<'_>],
    frame: i64,
    depth: usize,
) -> Result<(), RenderError> {
    if depth > MAX_COMPOUND_DEPTH {
        return Err(RenderError::Unsupported(format!(
            "compound clips nested deeper than {MAX_COMPOUND_DEPTH} (or a compound that contains itself)"
        )));
    }
    for layer in stack {
        if let Layer::Transition { kind, .. } = layer {
            crate::transitions::params(kind, 0.0, (1.0, 1.0))?;
        }
        for c in layer_clips(layer).into_iter().flatten() {
            validate_clip(project, c, frame, depth)?;
        }
    }
    Ok(())
}

fn validate_clip(project: &Project, c: &Clip, frame: i64, depth: usize) -> Result<(), RenderError> {
    {
        match &c.source {
            ClipSource::Generator(Generator::Solid { .. } | Generator::Gradient { .. }) => {}
            ClipSource::Media(id) => {
                if let Some(m) = project.media_pool.item(*id)
                    && let Some(g) = m.metadata.licence_required
                {
                    return Err(RenderError::LicenceRequired(g.message(&m.name)));
                }
                if ocio_input_color_space(project, *id).is_some()
                    && project.settings.color_science != ColorScience::Unmanaged
                    && !umbra_ffi::color_backend_info().ocio_enabled
                {
                    return Err(RenderError::Unsupported(
                        "OCIO input color space requires UMBRA_WITH_OCIO=ON (M4-01)".into(),
                    ));
                }
            }
            ClipSource::Generator(Generator::Text { .. }) => {}
            ClipSource::Compound(id) => {
                let (nested, f) = compound_stack(project, c, *id, frame)?;
                validate_stack(project, &nested, f, depth + 1)?;
            }
            ClipSource::Adjustment if !c.effects.is_empty() || c.has_grade => {
                return Err(RenderError::Unsupported(
                    "effects and grades on adjustment clips (M5-01/M6-09)".into(),
                ));
            }
            ClipSource::Adjustment => {}
            ClipSource::Stage(root) => {
                if !project.stage_scenes.iter().any(|s| s.root == *root) {
                    return Err(RenderError::Media(format!("Stage scene {root:?} not found")));
                }
            }
        }
    }
    Ok(())
}

fn sample_generator(g: &Generator, u: f32, v: f32) -> Result<[f32; 4], RenderError> {
    match g {
        Generator::Solid { rgba } => Ok(*rgba),
        Generator::Gradient { from, to, angle_deg } => {
            let (s, c) = angle_deg.to_radians().sin_cos();
            // Project the pixel centre onto the gradient direction through the frame centre.
            let t = (((u - 0.5) * c + (v - 0.5) * s) + 0.5).clamp(0.0, 1.0);
            Ok([0, 1, 2, 3].map(|i| from[i] + (to[i] - from[i]) * t))
        }
        Generator::Text { .. } => {
            Err(RenderError::Unsupported("text is laid out per frame (text.rs)".into()))
        }
    }
}

pub fn render_frame(
    project: &Project,
    frame: i64,
    base_dir: Option<&Path>,
) -> Result<Image, RenderError> {
    let plan = prepare_frame_plan(project, frame)?;
    let (w, h) = (plan.width, plan.height);
    let black = [0.0_f32, 0.0, 0.0, 1.0];
    let mut acc = render_stack(project, &plan.stack, frame, base_dir, (w, h), black)?;
    if let Some(tl_id) = project.active_timeline
        && let Some(tl_grade) = crate::color_graph_gpu::timeline_level_grade(project, tl_id)
    {
        let weights = crate::color_graph_gpu::project_luma_weights(project);
        acc = crate::color_graph_gpu::eval_grades_cpu(project, &[tl_grade], (w, h), acc, weights)?;
    }
    let mut img = Image::new(w, h);
    match &plan.output {
        ResolvedOutput::Analytic(xf) => {
            for (i, px) in acc.iter().enumerate() {
                let enc = apply_output_transform(
                    [f64::from(px[0]), f64::from(px[1]), f64::from(px[2])],
                    xf,
                );
                let out = enc.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
                img.put_pixel(i as u32 % w, i as u32 / w, Rgba([out[0], out[1], out[2], 255]));
            }
        }
        ResolvedOutput::Ocio { view } => {
            let src_space = ocio_working_linear_space(plan.color_science);
            let mut rgb_in = Vec::with_capacity(acc.len() * 3);
            for px in &acc {
                rgb_in.push(px[0]);
                rgb_in.push(px[1]);
                rgb_in.push(px[2]);
            }
            let rgb_out = umbra_ffi::ocio_eval_cpu(&plan.ocio_config, src_space, view, &rgb_in)
                .map_err(|e| RenderError::Media(format!("OCIO output eval failed: {e}")))?;
            for i in 0..acc.len() {
                let r = (rgb_out[i * 3].clamp(0.0, 1.0) * 255.0).round() as u8;
                let g = (rgb_out[i * 3 + 1].clamp(0.0, 1.0) * 255.0).round() as u8;
                let b = (rgb_out[i * 3 + 2].clamp(0.0, 1.0) * 255.0).round() as u8;
                img.put_pixel(i as u32 % w, i as u32 / w, Rgba([r, g, b, 255]));
            }
        }
    }
    Ok(img)
}

/// Composite `stack` bottom to top over `background` into a scene-linear frame (M3-07):
/// each layer is sized, transformed and cropped by [`crate::layers`] and blended "over";
/// a transition first combines its two clip layers (M3-08).
fn render_stack(
    project: &Project,
    stack: &[Layer<'_>],
    frame: i64,
    base_dir: Option<&Path>,
    (w, h): (u32, u32),
    background: [f32; 4],
) -> Result<Vec<[f32; 4]>, RenderError> {
    let mut acc = vec![background; (w * h) as usize];
    for layer in stack {
        let (pixels, opacity, mode) = match *layer {
            Layer::Clip(c) => {
                // Inspector keyframes evaluated at this frame (M3-13).
                let c = &*umbra_core::params::animated(c, frame);
                (
                    clip_layer(project, c, frame, base_dir, (w, h), &acc)?,
                    c.opacity,
                    c.composite as u32,
                )
            }
            Layer::Transition { from, to, kind, progress } => {
                let side = |c: Option<&Clip>| match c {
                    Some(c) => {
                        let c = &*umbra_core::params::animated(c, frame);
                        Ok((clip_layer(project, c, frame, base_dir, (w, h), &acc)?, c.opacity))
                    }
                    None => Ok::<_, RenderError>((vec![[0.0; 4]; (w * h) as usize], 0.0)),
                };
                let (a, op_a) = side(from)?;
                let (b, op_b) = side(to)?;
                let u = crate::transitions::params(kind, progress, (op_a, op_b))?;
                (crate::transitions::combine(&u, &a, &b, (w, h)), 1.0, 0)
            }
        };
        let k = [BT709.kr, BT709.kg, BT709.kb];
        for (d, s) in acc.iter_mut().zip(&pixels) {
            *d = crate::blend::composite(mode, *d, *s, opacity, k);
        }
    }
    Ok(acc)
}

/// One clip sized, transformed and cropped into a premultiplied frame-size layer (opacity not
/// applied); `below` is the composite under it (the source of an adjustment clip).
fn clip_layer(
    project: &Project,
    c: &Clip,
    frame: i64,
    base_dir: Option<&Path>,
    (w, h): (u32, u32),
    below: &[[f32; 4]],
) -> Result<Vec<[f32; 4]>, RenderError> {
    let (sw, sh, mut pixels) = match &c.source {
        ClipSource::Generator(Generator::Text { text, font, size_px, rgba, style }) => {
            let layer = text_layer(project, text, font, *size_px, *rgba, style, (w, h))?;
            let mut px = Vec::with_capacity((w * h) as usize);
            for y in 0..h {
                for x in 0..w {
                    px.push(crate::text::sample(&layer, [x as f32 + 0.5, y as f32 + 0.5]));
                }
            }
            (w, h, px)
        }
        ClipSource::Generator(g) => {
            let mut px = Vec::with_capacity((w * h) as usize);
            for y in 0..h {
                let v = (y as f32 + 0.5) / h as f32;
                for x in 0..w {
                    px.push(sample_generator(g, (x as f32 + 0.5) / w as f32, v)?);
                }
            }
            (w, h, px)
        }
        ClipSource::Media(media_id) => {
            let ocio_in = ocio_input_color_space(project, *media_id);
            let load = |f: i64| {
                let l = umbra_app::media_source::load_media_source_frame(
                    project, c, *media_id, f, base_dir, false, None,
                )?;
                loaded_frame_to_cpu_working_rgba32f_with_ocio(
                    &l,
                    project.settings.color_science,
                    &project.settings.ocio_config,
                    ocio_in,
                )
            };
            let (a, b, wgt) = umbra_core::retime::blend_frames(c, frame);
            let (sw, sh, px) = if c.retime == RetimeInterpolation::FrameBlend && wgt > 1e-6 {
                // Frame Blend (M3-15): the two source frames around the retimed position.
                let (sw, sh, pa) = load(a)?;
                let (_, _, pb) = load(b)?;
                let mixed = pa
                    .iter()
                    .zip(&pb)
                    .map(|(x, y)| [0, 1, 2, 3].map(|i| x[i] + (y[i] - x[i]) * wgt))
                    .collect();
                (sw, sh, mixed)
            } else if c.retime == RetimeInterpolation::OpticalFlow && wgt > 1e-6 {
                // Optical Flow (M5-04): bidirectional pyramidal LK retime sharing the tracker pyramid.
                let (sw, sh, pa) = load(a)?;
                let (_, _, pb) = load(b)?;
                let mixed = umbra_gpu::tracker::optical_flow_blend_rgba(
                    sw as usize,
                    sh as usize,
                    &pa,
                    &pb,
                    wgt,
                );
                (sw, sh, mixed)
            } else {
                load(umbra_core::retime::source_frame(c, frame))?
            };
            // Photo page settings of the still (EMAD 3.5, M3-17).
            let photo = project.media_pool.photo(*media_id);
            if photo.is_identity() {
                (sw, sh, px)
            } else {
                umbra_color::photo::apply(
                    &photo,
                    &umbra_color::gamut::UMBRA_WIDE_GAMUT,
                    umbra_color::luma::BT709,
                    (sw, sh),
                    &px,
                )
            }
        }
        ClipSource::Compound(id) => {
            let (nested, f) = compound_stack(project, c, *id, frame)?;
            (w, h, render_stack(project, &nested, f, base_dir, (w, h), [0.0; 4])?)
        }
        // Without effects an adjustment clip re-composites what is below it, so its
        // transform and opacity apply to the layers underneath (Resolve behaviour).
        ClipSource::Adjustment => (w, h, below.to_vec()),
        ClipSource::Stage(root) => {
            let scene = project
                .stage_scenes
                .iter()
                .find(|s| s.root == *root)
                .ok_or_else(|| RenderError::Media(format!("Stage scene {root:?} not found")))?;
            let fps = project.settings.frame_rate.as_f64().max(1.0);
            let local_f = (frame - c.range.start + c.source_in) as f64;
            let px = umbra_stage::render_cpu::render_stage_scene_cpu(
                scene,
                &project.curves,
                local_f,
                fps,
                w,
                h,
                &|_| None,
            )
            .map_err(|e| {
                if e.starts_with("Unsupported:") {
                    RenderError::Unsupported(e)
                } else {
                    RenderError::Media(e)
                }
            })?;
            (w, h, px)
        }
    };
    let clip_grades = crate::color_graph_gpu::clip_level_grades(project, c);
    if !clip_grades.is_empty() {
        let weights = crate::color_graph_gpu::project_luma_weights(project);
        pixels = crate::color_graph_gpu::eval_grades_cpu(
            project,
            &clip_grades,
            (sw, sh),
            pixels,
            weights,
        )?;
    }
    if crate::layers::is_passthrough(&c.transform, (sw, sh), (w, h)) {
        return Ok(pixels);
    }
    let xf =
        crate::layers::layer_xf(&c.transform, (sw, sh), (w, h), project.settings.image_scaling);
    let plane = crate::layers::Plane { width: sw, height: sh, pixels: &pixels };
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            out.push(crate::layers::sample_layer(&plane, &xf, x, y));
        }
    }
    Ok(out)
}

/// M3-15 fixture: a 4-frame 16-bit PNG sequence (a different colour per frame) in `dir`, played
/// by one 8-frame clip at 50 % with interpolation `retime`, in a 16x8 timeline.
#[cfg(test)]
pub(crate) fn retime_fixture(
    dir: &Path,
    retime: RetimeInterpolation,
) -> Result<Project, Box<dyn std::error::Error>> {
    use umbra_app::image_seq::{PngImage, PngPixels, write_png};
    use umbra_core::project::{MediaItem, MediaKind, MediaMetadata};
    use umbra_core::time::{FrameRange, Rational};
    let (w, h) = (16u32, 8u32);
    std::fs::create_dir_all(dir.join("seq"))?;
    for (i, rgb) in [
        [60_000u16, 9_000, 3_000],
        [5_000, 50_000, 12_000],
        [20_000, 20_000, 60_000],
        [40_000, 30_000, 1_000],
    ]
    .into_iter()
    .enumerate()
    {
        let px = rgb.repeat((w * h) as usize);
        write_png(
            &dir.join(format!("seq/f_{:04}.png", i + 1)),
            &PngImage { width: w, height: h, pixels: PngPixels::Rgb16(px) },
        )?;
    }
    let mut p = Project::new("retime");
    p.settings.timeline_width = w;
    p.settings.timeline_height = h;
    let id = umbra_core::ids::MediaId::from_u128(7);
    p.media_pool.items.push(MediaItem {
        id,
        kind: MediaKind::ImageSequence,
        path: "seq/f_%04d.png".to_owned(),
        name: "seq".to_owned(),
        metadata: MediaMetadata::default(),
        proxy_path: None,
        waveform_cache: None,
        fingerprint: None,
        bin: umbra_core::media::MASTER_BIN,
        color: None,
    });
    let mut tl = umbra_core::timeline::Timeline::new("Main", Rational::FPS_24);
    let mut c = Clip::new("seq", ClipSource::Media(id), FrameRange::new(0, 8));
    umbra_core::retime::change_speed(&mut c, Rational { num: 1, den: 2 })?;
    c.retime = retime;
    tl.video_tracks[0].insert_clip(c)?;
    p.active_timeline = Some(tl.id);
    p.timelines.push(tl);
    Ok(p)
}

/// One 128x96 PNG16 still (colour ramps) on a 48x32 timeline for the Photo page goldens (M3-17).
#[cfg(test)]
pub(crate) fn photo_fixture(dir: &Path) -> Result<Project, Box<dyn std::error::Error>> {
    use umbra_app::image_seq::{PngImage, PngPixels, write_png};
    use umbra_core::project::{MediaItem, MediaKind, MediaMetadata};
    use umbra_core::time::{FrameRange, Rational};
    let (w, h) = (128u32, 96u32);
    std::fs::create_dir_all(dir)?;
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            // Fine checker on top of the ramps gives Midtone Detail something to act on.
            let checker = if (x / 2 + y / 2) % 2 == 0 { 1_500 } else { 0 };
            px.push((x * 480 + checker) as u16);
            px.push((y * 600 + 2_000) as u16);
            px.push(((x + y) * 280 + 1_000) as u16);
        }
    }
    write_png(
        &dir.join("still.png"),
        &PngImage { width: w, height: h, pixels: PngPixels::Rgb16(px) },
    )?;
    let mut p = Project::new("photo");
    p.settings.timeline_width = w;
    p.settings.timeline_height = h;
    let id = umbra_core::ids::MediaId::from_u128(9);
    p.media_pool.items.push(MediaItem {
        id,
        kind: MediaKind::Image,
        path: "still.png".to_owned(),
        name: "still".to_owned(),
        metadata: MediaMetadata { width: w, height: h, ..MediaMetadata::default() },
        proxy_path: None,
        waveform_cache: None,
        fingerprint: None,
        bin: umbra_core::media::MASTER_BIN,
        color: None,
    });
    let mut tl = umbra_core::timeline::Timeline::new("Main", Rational::FPS_24);
    tl.video_tracks[0].insert_clip(Clip::new(
        "still",
        ClipSource::Media(id),
        FrameRange::new(0, 1),
    ))?;
    p.active_timeline = Some(tl.id);
    p.timelines.push(tl);
    Ok(p)
}

/// Scene-linear frame of `project` on the CPU (tests, Photo page Quick Export).
pub(crate) fn render_linear(
    project: &Project,
    frame: i64,
    base_dir: Option<&Path>,
) -> Result<Vec<[f32; 4]>, RenderError> {
    let plan = prepare_frame_plan(project, frame)?;
    let mut acc = render_stack(
        project,
        &plan.stack,
        frame,
        base_dir,
        (plan.width, plan.height),
        [0.0, 0.0, 0.0, 1.0],
    )?;
    if let Some(tl_id) = project.active_timeline
        && let Some(tl_grade) = crate::color_graph_gpu::timeline_level_grade(project, tl_id)
    {
        let weights = crate::color_graph_gpu::project_luma_weights(project);
        acc = crate::color_graph_gpu::eval_grades_cpu(
            project,
            &[tl_grade],
            (plan.width, plan.height),
            acc,
            weights,
        )?;
    }
    Ok(acc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use umbra_core::time::{FrameRange, Rational};
    use umbra_core::timeline::{CompositeMode, Timeline};

    fn sample_project(source: ClipSource, composite: CompositeMode) -> Project {
        let mut p = Project::new("test");
        let mut tl = Timeline::new("Main", Rational::FPS_24);
        let mut clip = Clip::new("c", source, FrameRange::new(0, 10));
        clip.composite = composite;
        let _ = tl.video_tracks[0].insert_clip(clip);
        p.active_timeline = Some(tl.id);
        p.timelines.push(tl);
        p
    }

    #[test]
    fn prepare_frame_plan_reports_unsupported_variants() {
        let text_proj = sample_project(
            ClipSource::Generator(Generator::Text {
                text: "hi".into(),
                font: "Open Sans".into(),
                size_px: 24.0,
                rgba: [1.0; 4],
                style: umbra_core::timeline::TextStyle::default(),
            }),
            CompositeMode::Normal,
        );
        assert!(prepare_frame_plan(&text_proj, 0).is_ok(), "text renders (M3-12)");

        let add_proj = sample_project(
            ClipSource::Generator(Generator::Solid { rgba: [0.5; 4] }),
            CompositeMode::Add,
        );
        assert!(prepare_frame_plan(&add_proj, 0).is_ok(), "all 29 composite modes render (M3-09)");

        let mut aces_proj = sample_project(
            ClipSource::Generator(Generator::Solid { rgba: [0.5; 4] }),
            CompositeMode::Normal,
        );
        aces_proj.settings.color_science = ColorScience::AcesCct;
        assert!(prepare_frame_plan(&aces_proj, 0).is_ok(), "ACEScct supported (M4-02)");

        let mut pq_proj = sample_project(
            ClipSource::Generator(Generator::Solid { rgba: [0.5; 4] }),
            CompositeMode::Normal,
        );
        pq_proj.settings.output_space = OutputSpace::Rec2100Pq1000;
        assert!(prepare_frame_plan(&pq_proj, 0).is_ok(), "Rec2100 PQ supported (M4-02)");

        let mut hlg_proj = sample_project(
            ClipSource::Generator(Generator::Solid { rgba: [0.5; 4] }),
            CompositeMode::Normal,
        );
        hlg_proj.settings.output_space = OutputSpace::Rec2100Hlg;
        assert!(prepare_frame_plan(&hlg_proj, 0).is_ok(), "Rec2100 HLG supported (M4-02)");

        let compound_proj = sample_project(
            ClipSource::Compound(umbra_core::ids::TimelineId::from_u128(99)),
            CompositeMode::Normal,
        );
        assert!(matches!(prepare_frame_plan(&compound_proj, 0), Err(RenderError::Unsupported(_))));
    }

    #[test]
    fn licence_gated_clip_never_renders() {
        use umbra_core::licence_gate::GatedFormat;
        use umbra_core::project::{MediaItem, MediaKind, MediaMetadata};
        let id = umbra_core::ids::MediaId::from_u128(7);
        let mut p = sample_project(ClipSource::Media(id), CompositeMode::Normal);
        p.media_pool.items.push(MediaItem {
            id,
            kind: MediaKind::Video,
            path: "A001_C003.braw".to_owned(),
            name: "A001_C003.braw".to_owned(),
            metadata: MediaMetadata {
                licence_required: Some(GatedFormat::BlackmagicRaw),
                ..MediaMetadata::default()
            },
            proxy_path: None,
            waveform_cache: None,
            fingerprint: None,
            bin: umbra_core::media::MASTER_BIN,
            color: None,
        });
        let want = GatedFormat::BlackmagicRaw.message("A001_C003.braw");
        let got = prepare_frame_plan(&p, 0).err();
        assert!(matches!(&got, Some(RenderError::LicenceRequired(m)) if *m == want), "{got:?}");
        let err = render_frame(&p, 0, None).err().map(|e| e.to_string());
        assert_eq!(err.as_deref(), Some(want.as_str()), "CPU render stops with the message");
    }

    #[test]
    fn self_referencing_compound_is_rejected_not_recursed() {
        let mut p = Project::new("loop");
        let mut tl = Timeline::new("Main", Rational::FPS_24);
        let me = ClipSource::Compound(tl.id);
        let _ = tl.video_tracks[0].insert_clip(Clip::new("me", me, FrameRange::new(0, 10)));
        p.active_timeline = Some(tl.id);
        p.timelines.push(tl);
        assert!(matches!(prepare_frame_plan(&p, 0), Err(RenderError::Unsupported(_))));
    }

    /// M3-15 acceptance: at 50 % Nearest shows each source frame twice; Frame Blend half way
    /// between two source frames is their average within 1e-6.
    #[test]
    fn retime_nearest_repeats_and_frame_blend_averages() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("umbra_retime_cpu_{}", std::process::id()));
        let nearest = retime_fixture(&dir, RetimeInterpolation::Nearest)?;
        let f: Vec<[f32; 4]> = (0..8)
            .map(|t| render_linear(&nearest, t, Some(&dir)).map(|px| px[0]))
            .collect::<Result<_, _>>()?;
        for pair in f.chunks(2) {
            assert_eq!(pair[0], pair[1], "each source frame is shown twice: {f:?}");
        }
        let differ = |a: [f32; 4], b: [f32; 4]| (0..3).any(|c| (a[c] - b[c]).abs() > 1e-3);
        assert!(differ(f[0], f[2]) && differ(f[2], f[4]) && differ(f[4], f[6]), "{f:?}");
        let blend = retime_fixture(&dir, RetimeInterpolation::FrameBlend)?;
        for t in [1, 3, 5] {
            let mid = render_linear(&blend, t, Some(&dir))?;
            let (a, b) = (f[(t - 1) as usize], f[(t + 1) as usize]);
            for px in &mid {
                for c in 0..4 {
                    assert!(
                        (px[c] - (a[c] + b[c]) / 2.0).abs() < 1e-6,
                        "t {t}: {px:?} vs {a:?} {b:?}"
                    );
                }
            }
            // Whole positions are the source frame itself.
            assert_eq!(render_linear(&blend, t - 1, Some(&dir))?[0], a);
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
