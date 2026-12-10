//! CPU reference renderer — the oracle for GPU golden images (ARCHITECTURE §9.2).
//!
//! Scope today: generator clips (Solid, Gradient) with opacity and the Normal
//! composite mode, scene-linear working space -> Rec.709/BT.1886 or sRGB output.
//! Every other clip source, composite mode or output space returns
//! [`RenderError::Unsupported`] (exit code 3), never a wrong image.
//! Milestones extend it in lock-step with the GPU renderer (TASKS.md).

use image::{ImageBuffer, Rgba};
use umbra_color::gamut::{self, DMat3, DVec3};
use umbra_color::transfer::{bt1886, srgb};
use umbra_core::project::{ColorScience, OutputSpace, Project};
use umbra_core::timeline::{Clip, ClipSource, CompositeMode, Generator};

#[derive(Debug)]
pub enum RenderError {
    Unsupported(String),
    NoTimeline,
    InvalidDimensions(u32, u32),
    Gpu(umbra_gpu::error::GpuError),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(s) => write!(f, "unsupported: {s}"),
            Self::NoTimeline => write!(f, "project has no active timeline"),
            Self::InvalidDimensions(w, h) => write!(f, "invalid timeline dimensions {w}x{h}"),
            Self::Gpu(e) => write!(f, "gpu render error: {e}"),
        }
    }
}

impl std::error::Error for RenderError {}

impl From<umbra_gpu::error::GpuError> for RenderError {
    fn from(value: umbra_gpu::error::GpuError) -> Self {
        Self::Gpu(value)
    }
}

pub type Image = ImageBuffer<Rgba<u8>, Vec<u8>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputTransfer {
    Rec709Gamma24,
    Srgb,
}

pub(crate) struct FramePlan<'a> {
    pub width: u32,
    pub height: u32,
    pub output_transfer: OutputTransfer,
    pub to_display: Option<DMat3>,
    pub stack: Vec<&'a Clip>,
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

    let output_transfer = match project.settings.output_space {
        OutputSpace::Rec709Gamma24 => OutputTransfer::Rec709Gamma24,
        OutputSpace::Srgb => OutputTransfer::Srgb,
        ref other => {
            return Err(RenderError::Unsupported(format!("output space {other:?} (M4-02)")));
        }
    };
    let to_display = match project.settings.color_science {
        ColorScience::UmbraManaged => {
            Some(gamut::conversion(&gamut::UMBRA_WIDE_GAMUT, &gamut::REC709))
        }
        ColorScience::Unmanaged => None,
        ColorScience::AcesCct => {
            return Err(RenderError::Unsupported("ACEScct project (M4-02)".into()));
        }
    };

    let stack = tl.video_stack_at(frame);
    for c in &stack {
        if c.composite != CompositeMode::Normal {
            return Err(RenderError::Unsupported(format!(
                "composite mode {:?} (M3-09)",
                c.composite
            )));
        }
        match &c.source {
            ClipSource::Generator(Generator::Solid { .. } | Generator::Gradient { .. }) => {}
            ClipSource::Generator(Generator::Text { .. }) => {
                return Err(RenderError::Unsupported("text generator (M3-12)".into()));
            }
            _ => {
                return Err(RenderError::Unsupported("non-generator clip source (M2/M3)".into()));
            }
        }
    }

    Ok(FramePlan { width, height, output_transfer, to_display, stack })
}

/// Straight-alpha "over": `out = src·a + dst·(1 - a)`.
fn over(dst: [f32; 4], src: [f32; 4], opacity: f32) -> [f32; 4] {
    let a = (src[3] * opacity).clamp(0.0, 1.0);
    [
        src[0] * a + dst[0] * (1.0 - a),
        src[1] * a + dst[1] * (1.0 - a),
        src[2] * a + dst[2] * (1.0 - a),
        a + dst[3] * (1.0 - a),
    ]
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
        Generator::Text { .. } => Err(RenderError::Unsupported("text generator (M3-12)".into())),
    }
}

pub fn render_frame(project: &Project, frame: i64) -> Result<Image, RenderError> {
    let plan = prepare_frame_plan(project, frame)?;
    let (w, h) = (plan.width, plan.height);
    let encode: fn(f64) -> f64 = match plan.output_transfer {
        OutputTransfer::Rec709Gamma24 => bt1886::encode,
        OutputTransfer::Srgb => srgb::encode,
    };

    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let v = (y as f32 + 0.5) / h as f32;
            let mut acc = [0.0_f32, 0.0, 0.0, 1.0]; // black, opaque background
            for c in &plan.stack {
                if let ClipSource::Generator(g) = &c.source {
                    acc = over(acc, sample_generator(g, u, v)?, c.opacity);
                }
            }
            let mut rgb = [f64::from(acc[0]), f64::from(acc[1]), f64::from(acc[2])];
            if let Some(m) = plan.to_display {
                let o = m * DVec3::from_array(rgb);
                rgb = [o.x, o.y, o.z];
            }
            let px = rgb.map(|c| (encode(c.clamp(0.0, 1.0)) * 255.0).round() as u8);
            img.put_pixel(x, y, Rgba([px[0], px[1], px[2], 255]));
        }
    }
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;
    use umbra_core::time::{FrameRange, Rational};
    use umbra_core::timeline::Timeline;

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
            }),
            CompositeMode::Normal,
        );
        assert!(matches!(prepare_frame_plan(&text_proj, 0), Err(RenderError::Unsupported(_))));

        let add_proj = sample_project(
            ClipSource::Generator(Generator::Solid { rgba: [0.5; 4] }),
            CompositeMode::Add,
        );
        assert!(matches!(prepare_frame_plan(&add_proj, 0), Err(RenderError::Unsupported(_))));

        let mut aces_proj = sample_project(
            ClipSource::Generator(Generator::Solid { rgba: [0.5; 4] }),
            CompositeMode::Normal,
        );
        aces_proj.settings.color_science = ColorScience::AcesCct;
        assert!(matches!(prepare_frame_plan(&aces_proj, 0), Err(RenderError::Unsupported(_))));

        let mut pq_proj = sample_project(
            ClipSource::Generator(Generator::Solid { rgba: [0.5; 4] }),
            CompositeMode::Normal,
        );
        pq_proj.settings.output_space = OutputSpace::Rec2100Pq1000;
        assert!(matches!(prepare_frame_plan(&pq_proj, 0), Err(RenderError::Unsupported(_))));
    }
}
