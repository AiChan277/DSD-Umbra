//! Layer geometry shared by the CPU reference and the GPU renderer (EMAD 4.5, task M3-07): input
//! sizing, the clip transform as an inverse homography (frame pixel -> source pixel), crop with
//! softness, and the CPU mirror of `shaders/compositing/layer_transform.wgsl`.

use umbra_core::project::{ImageScaling, MismatchedResolution, ResizeFilter};
use umbra_core::timeline::ClipTransform;

/// Uniform data of one `layer_transform.wgsl` pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerXf {
    /// Rows of the inverse 3x3 homography (frame px -> source px).
    pub inv: [[f32; 3]; 3],
    /// 0 nearest, 1 bilinear, 2 bicubic Catmull-Rom.
    pub filter: u32,
    /// Crop left, right, top, bottom in source pixels.
    pub crop: [f32; 4],
    /// Crop softness in source pixels.
    pub softness: f32,
}

/// True when a layer pass would copy the source unchanged (same size, default transform), so
/// the renderers skip it.
#[must_use]
pub fn is_passthrough(t: &ClipTransform, src: (u32, u32), frame: (u32, u32)) -> bool {
    src == frame && *t == ClipTransform::default()
}

fn mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut o = [[0.0; 3]; 3];
    for (r, row) in o.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    o
}

const fn translate(x: f64, y: f64) -> [[f64; 3]; 3] {
    [[1.0, 0.0, x], [0.0, 1.0, y], [0.0, 0.0, 1.0]]
}

const fn scale(x: f64, y: f64) -> [[f64; 3]; 3] {
    [[x, 0.0, 0.0], [0.0, y, 0.0], [0.0, 0.0, 1.0]]
}

/// Input sizing scale of a `src` image in a `frame` (Project Settings > Image Scaling).
#[must_use]
pub fn input_scale(src: (u32, u32), frame: (u32, u32), mode: MismatchedResolution) -> (f64, f64) {
    let sx = f64::from(frame.0) / f64::from(src.0.max(1));
    let sy = f64::from(frame.1) / f64::from(src.1.max(1));
    match mode {
        MismatchedResolution::ScaleEntireImageToFit => (sx.min(sy), sx.min(sy)),
        MismatchedResolution::ScaleFullFrameWithCrop => (sx.max(sy), sx.max(sy)),
        MismatchedResolution::CenterCropNoResize => (1.0, 1.0),
        MismatchedResolution::StretchToCorners => (sx, sy),
    }
}

/// Inverse mapping of a clip with transform `t` (Resolve units: position and anchor in timeline
/// pixels with +Y up, rotation in degrees counter-clockwise, zoom about the anchor).
#[must_use]
pub fn layer_xf(
    t: &ClipTransform,
    src: (u32, u32),
    frame: (u32, u32),
    scaling: ImageScaling,
) -> LayerXf {
    let (fx, fy) = input_scale(src, frame, scaling.mismatched_resolution);
    let (cw, ch) = (f64::from(frame.0) / 2.0, f64::from(frame.1) / 2.0);
    let (sw, sh) = (f64::from(src.0) / 2.0, f64::from(src.1) / 2.0);
    let (ax, ay) = (f64::from(t.anchor[0]), -f64::from(t.anchor[1]));
    let (px, py) = (f64::from(t.position[0]), -f64::from(t.position[1]));
    let zx = f64::from(t.scale[0]).abs().max(1e-6).copysign(f64::from(t.scale[0]));
    let zy = f64::from(t.scale[1]).abs().max(1e-6).copysign(f64::from(t.scale[1]));
    let (sin, cos) = f64::from(t.rotation_deg).to_radians().sin_cos();
    // Inverse of the y-down counter-clockwise rotation [[c, s], [-s, c]].
    let rot_inv = [[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]];
    let flip = scale(if t.flip_h { -1.0 } else { 1.0 }, if t.flip_v { -1.0 } else { 1.0 });
    let steps = [
        translate(sw, sh),
        scale(1.0 / fx, 1.0 / fy),
        flip,
        translate(ax, ay),
        scale(1.0 / zx, 1.0 / zy),
        rot_inv,
        translate(-(ax + px) - cw, -(ay + py) - ch),
    ];
    let m = steps.into_iter().reduce(mul).unwrap_or([[0.0; 3]; 3]);
    let filter = match scaling.resize_filter {
        ResizeFilter::Sharper | ResizeFilter::Bicubic => 2,
        ResizeFilter::Smoother | ResizeFilter::Bilinear => 1,
    };
    LayerXf {
        inv: m.map(|r| r.map(|v| v as f32)),
        filter,
        crop: t.crop_ltrb,
        softness: t.crop_softness.max(0.0),
    }
}

/// Uniform layout of `layer_transform.wgsl::XfParams`.
#[must_use]
pub fn xf_uniform(x: &LayerXf) -> [[f32; 4]; 5] {
    let row = |r: [f32; 3]| [r[0], r[1], r[2], 0.0];
    [
        row(x.inv[0]),
        row(x.inv[1]),
        row(x.inv[2]),
        [x.filter as f32, x.crop[0], x.crop[1], 0.0],
        [x.crop[2], x.crop[3], x.softness, 0.0],
    ]
}

fn cubic_w(x: f32) -> [f32; 4] {
    let x2 = x * x;
    let x3 = x2 * x;
    [
        -0.5 * x3 + x2 - 0.5 * x,
        1.5 * x3 - 2.5 * x2 + 1.0,
        -1.5 * x3 + 2.0 * x2 + 0.5 * x,
        0.5 * x3 - 0.5 * x2,
    ]
}

/// A premultiplied RGBA32F image in row-major order (ARCHITECTURE 7, HR-05).
pub struct Plane<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [[f32; 4]],
}

impl Plane<'_> {
    fn load(&self, x: i32, y: i32) -> [f32; 4] {
        let cx = x.clamp(0, self.width as i32 - 1) as usize;
        let cy = y.clamp(0, self.height as i32 - 1) as usize;
        self.pixels[cy * self.width as usize + cx]
    }

    fn bilinear(&self, u: f32, v: f32) -> [f32; 4] {
        let (px, py) = (u - 0.5, v - 0.5);
        let (ix, iy) = (px.floor() as i32, py.floor() as i32);
        let (fx, fy) = (px - px.floor(), py - py.floor());
        let (a, b) = (self.load(ix, iy), self.load(ix + 1, iy));
        let (c, d) = (self.load(ix, iy + 1), self.load(ix + 1, iy + 1));
        [0, 1, 2, 3].map(|k| {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bot = c[k] + (d[k] - c[k]) * fx;
            top + (bot - top) * fy
        })
    }

    fn bicubic(&self, u: f32, v: f32) -> [f32; 4] {
        let (px, py) = (u - 0.5, v - 0.5);
        let (ix, iy) = (px.floor() as i32, py.floor() as i32);
        let (wx, wy) = (cubic_w(px - px.floor()), cubic_w(py - py.floor()));
        let mut acc = [0.0_f32; 4];
        for (y, wyv) in wy.iter().enumerate() {
            let mut row = [0.0_f32; 4];
            for (x, wxv) in wx.iter().enumerate() {
                let s = self.load(ix + x as i32 - 1, iy + y as i32 - 1);
                for k in 0..4 {
                    row[k] += wxv * s[k];
                }
            }
            for k in 0..4 {
                acc[k] += wyv * row[k];
            }
        }
        acc
    }
}

/// CPU mirror of `layer_transform.wgsl::cs_main` for frame pixel `(x, y)`.
#[must_use]
pub fn sample_layer(src: &Plane<'_>, xf: &LayerXf, x: u32, y: u32) -> [f32; 4] {
    let d = [x as f32 + 0.5, y as f32 + 0.5, 1.0];
    let dot = |r: [f32; 3]| r[0] * d[0] + r[1] * d[1] + r[2] * d[2];
    let (sx, sy, sz) = (dot(xf.inv[0]), dot(xf.inv[1]), dot(xf.inv[2]));
    let (u, v) = (sx / sz, sy / sz);
    let (w, h) = (src.width as f32, src.height as f32);
    let dl = u - xf.crop[0];
    let dr = w - xf.crop[1] - u;
    let dt = v - xf.crop[2];
    let db = h - xf.crop[3] - v;
    if !(sz > 0.0 && dl >= 0.0 && dr > 0.0 && dt >= 0.0 && db > 0.0) {
        return [0.0; 4];
    }
    let mut o = match xf.filter {
        0 => src.load(u.floor() as i32, v.floor() as i32),
        1 => src.bilinear(u, v),
        _ => {
            let b = src.bicubic(u, v);
            [b[0].max(0.0), b[1].max(0.0), b[2].max(0.0), b[3].clamp(0.0, 1.0)]
        }
    };
    if xf.softness > 0.0 {
        let k = (dl.min(dr).min(dt.min(db)) / xf.softness).clamp(0.0, 1.0);
        o = o.map(|c| c * k);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(xf: &LayerXf, x: f32, y: f32) -> (f32, f32) {
        let d = [x, y, 1.0];
        let dot = |r: [f32; 3]| r[0] * d[0] + r[1] * d[1] + r[2] * d[2];
        (dot(xf.inv[0]) / dot(xf.inv[2]), dot(xf.inv[1]) / dot(xf.inv[2]))
    }

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn identity_and_input_sizing() {
        let s = ImageScaling::default();
        assert!(is_passthrough(&ClipTransform::default(), (64, 36), (64, 36)));
        assert!(!is_passthrough(&ClipTransform::default(), (32, 36), (64, 36)));
        // 1920x1080 into 640x360 at fit: frame px 0.5 -> source px 1.5.
        let xf = layer_xf(&ClipTransform::default(), (1920, 1080), (640, 360), s);
        assert!(near(map(&xf, 0.5, 0.5), (1.5, 1.5)));
        // 4:3 source pillarboxed into 16:9: frame centre maps to source centre.
        let xf = layer_xf(&ClipTransform::default(), (40, 30), (64, 36), s);
        assert!(near(map(&xf, 32.0, 18.0), (20.0, 15.0)));
        assert_eq!(
            input_scale((40, 30), (64, 36), MismatchedResolution::StretchToCorners),
            (1.6, 1.2)
        );
    }

    #[test]
    fn position_zoom_rotation_follow_resolve_axes() {
        let s = ImageScaling::default();
        let mut t = ClipTransform { position: [10.0, 5.0], ..ClipTransform::default() };
        // +Y up: the source centre lands 10 px right and 5 px up of the frame centre.
        let xf = layer_xf(&t, (64, 36), (64, 36), s);
        assert!(near(map(&xf, 42.0, 13.0), (32.0, 18.0)));
        t = ClipTransform { scale: [2.0, 2.0], ..ClipTransform::default() };
        let xf = layer_xf(&t, (64, 36), (64, 36), s);
        assert!(near(map(&xf, 42.0, 18.0), (37.0, 18.0)));
        // 90 degrees counter-clockwise: a source point right of centre appears above it.
        t = ClipTransform { rotation_deg: 90.0, ..ClipTransform::default() };
        let xf = layer_xf(&t, (64, 36), (64, 36), s);
        assert!(near(map(&xf, 32.0, 8.0), (42.0, 18.0)));
        t = ClipTransform { flip_h: true, ..ClipTransform::default() };
        let xf = layer_xf(&t, (64, 36), (64, 36), s);
        assert!(near(map(&xf, 2.0, 18.0), (62.0, 18.0)));
    }

    #[test]
    fn crop_and_softness_cut_alpha() {
        let px = vec![[1.0_f32; 4]; 64 * 36];
        let plane = Plane { width: 64, height: 36, pixels: &px };
        let t = ClipTransform {
            crop_ltrb: [10.0, 0.0, 0.0, 0.0],
            crop_softness: 4.0,
            ..ClipTransform::default()
        };
        let xf = layer_xf(&t, (64, 36), (64, 36), ImageScaling::default());
        assert_eq!(sample_layer(&plane, &xf, 5, 10)[3], 0.0);
        assert!((sample_layer(&plane, &xf, 11, 10)[3] - 0.375).abs() < 1e-6);
        assert_eq!(sample_layer(&plane, &xf, 30, 10)[3], 1.0);
    }
}
