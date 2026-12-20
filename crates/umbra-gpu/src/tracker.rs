//! Point (KLT + Shi-Tomasi), planar (ECC) tracker, image pyramid, stabiliser,
//! and pyramidal optical-flow retiming (`SPEC_COLOR_PAGE.md` §8.4, `EMAD §4.4`, M5-04).
//!
//! Lives in `umbra-gpu` so both the Color page tracker and the Edit page optical-flow
//! retime path share the exact same `GrayPyramid` without violating HR-03 layering.

/// BT.709 luma conversion for grayscale pyramid construction.
#[inline]
#[must_use]
pub fn rgba_to_luma(px: [f32; 4]) -> f32 {
    0.212_6 * px[0] + 0.715_2 * px[1] + 0.072_2 * px[2]
}

/// One level of a Burt-Adelson grayscale Gaussian pyramid.
#[derive(Debug, Clone)]
pub struct GrayImage {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

impl GrayImage {
    /// Allocate a zeroed grayscale image.
    #[must_use]
    pub fn zeros(width: usize, height: usize) -> Self {
        Self { width, height, data: vec![0.0; width * height] }
    }

    /// Build from RGBA32F pixels using BT.709 luma.
    #[must_use]
    pub fn from_rgba(width: usize, height: usize, rgba: &[[f32; 4]]) -> Self {
        debug_assert_eq!(rgba.len(), width * height);
        Self { width, height, data: rgba.iter().copied().map(rgba_to_luma).collect() }
    }

    /// Clamped pixel lookup.
    #[inline]
    #[must_use]
    pub fn get_clamped(&self, x: isize, y: isize) -> f32 {
        let cx = x.clamp(0, self.width.saturating_sub(1) as isize) as usize;
        let cy = y.clamp(0, self.height.saturating_sub(1) as isize) as usize;
        self.data[cy * self.width + cx]
    }

    /// Bilinear interpolation at continuous pixel coordinates `(x, y)`.
    #[inline]
    #[must_use]
    pub fn sample_bilinear(&self, x: f32, y: f32) -> f32 {
        let max_x = self.width.saturating_sub(1) as f32;
        let max_y = self.height.saturating_sub(1) as f32;
        let cx = x.clamp(0.0, max_x);
        let cy = y.clamp(0.0, max_y);
        let x0 = cx.floor() as isize;
        let y0 = cy.floor() as isize;
        let fx = cx - x0 as f32;
        let fy = cy - y0 as f32;
        let v00 = self.get_clamped(x0, y0);
        let v10 = self.get_clamped(x0 + 1, y0);
        let v01 = self.get_clamped(x0, y0 + 1);
        let v11 = self.get_clamped(x0 + 1, y0 + 1);
        let top = v00 + (v10 - v00) * fx;
        let bot = v01 + (v11 - v01) * fx;
        top + (bot - top) * fy
    }

    /// Central-difference gradient `(gx, gy)` with bilinear sampling.
    #[inline]
    #[must_use]
    pub fn sample_grad(&self, x: f32, y: f32) -> [f32; 2] {
        let gx = 0.5 * (self.sample_bilinear(x + 1.0, y) - self.sample_bilinear(x - 1.0, y));
        let gy = 0.5 * (self.sample_bilinear(x, y + 1.0) - self.sample_bilinear(x, y - 1.0));
        [gx, gy]
    }

    /// Burt-Adelson 5-tap separable Gaussian downsample by 2.
    #[must_use]
    pub fn downsample(&self) -> Self {
        const K: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];
        let mut tmp = vec![0.0_f32; self.width * self.height];
        for y in 0..self.height {
            for x in 0..self.width {
                let mut s = 0.0_f32;
                for (i, &w) in K.iter().enumerate() {
                    s += w * self.get_clamped(x as isize + i as isize - 2, y as isize);
                }
                tmp[y * self.width + x] = s;
            }
        }
        let nw = (self.width / 2).max(1);
        let nh = (self.height / 2).max(1);
        let mut out = vec![0.0_f32; nw * nh];
        for y in 0..nh {
            let sy = (y * 2) as isize;
            for x in 0..nw {
                let sx = (x * 2).min(self.width - 1);
                let mut s = 0.0_f32;
                for (i, &w) in K.iter().enumerate() {
                    let cy = (sy + i as isize - 2).clamp(0, self.height as isize - 1) as usize;
                    s += w * tmp[cy * self.width + sx];
                }
                out[y * nw + x] = s;
            }
        }
        Self { width: nw, height: nh, data: out }
    }
}

/// Multi-scale grayscale image pyramid shared by KLT, ECC, and optical-flow retime.
#[derive(Debug, Clone)]
pub struct GrayPyramid {
    pub levels: Vec<GrayImage>,
}

impl GrayPyramid {
    /// Build a pyramid with up to `num_levels` scales (stopping when a dimension hits `< 8`).
    #[must_use]
    pub fn build(base: GrayImage, num_levels: usize) -> Self {
        let max_l = num_levels.max(1);
        let mut levels = Vec::with_capacity(max_l);
        levels.push(base);
        for _ in 1..max_l {
            let prev = &levels[levels.len() - 1];
            if prev.width < 16 || prev.height < 16 {
                break;
            }
            levels.push(prev.downsample());
        }
        Self { levels }
    }

    /// Convenience constructor directly from an RGBA32F buffer.
    #[must_use]
    pub fn from_rgba(width: usize, height: usize, rgba: &[[f32; 4]], num_levels: usize) -> Self {
        Self::build(GrayImage::from_rgba(width, height, rgba), num_levels)
    }

    /// Number of levels actually built.
    #[must_use]
    pub fn len(&self) -> usize {
        self.levels.len()
    }

    /// Whether the pyramid is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.levels.is_empty()
    }
}

/// Detected corner feature point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FeaturePoint {
    pub x: f32,
    pub y: f32,
    pub response: f32,
}

/// Detect up to `max_features` Shi-Tomasi corners (`min eigenvalue` of the structure tensor).
///
/// If `roi` is supplied, only pixels `(x, y)` where `roi(x, y)` returns `true` are considered.
#[must_use]
pub fn detect_shi_tomasi(
    img: &GrayImage,
    max_features: usize,
    quality_level: f32,
    min_distance: f32,
    roi: Option<&dyn Fn(f32, f32) -> bool>,
) -> Vec<FeaturePoint> {
    if img.width < 5 || img.height < 5 || max_features == 0 {
        return Vec::new();
    }
    let w = img.width;
    let h = img.height;
    let mut gx = vec![0.0_f32; w * h];
    let mut gy = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let g = img.sample_grad(x as f32, y as f32);
            gx[y * w + x] = g[0];
            gy[y * w + x] = g[1];
        }
    }
    let r: isize = 2;
    let mut resp = vec![0.0_f32; w * h];
    let mut max_r = 0.0_f32;
    for y in 2..(h - 2) {
        for x in 2..(w - 2) {
            if let Some(pred) = roi
                && !pred(x as f32, y as f32)
            {
                continue;
            }
            let (mut sxx, mut sxy, mut syy) = (0.0_f32, 0.0_f32, 0.0_f32);
            for dy in -r..=r {
                for dx in -r..=r {
                    let idx = (y as isize + dy) as usize * w + (x as isize + dx) as usize;
                    let ix = gx[idx];
                    let iy = gy[idx];
                    sxx += ix * ix;
                    sxy += ix * iy;
                    syy += iy * iy;
                }
            }
            let tr = sxx + syy;
            let diff = sxx - syy;
            let lam_min = 0.5 * (tr - (diff * diff + 4.0 * sxy * sxy).sqrt());
            if lam_min > 0.0 {
                resp[y * w + x] = lam_min;
                max_r = max_r.max(lam_min);
            }
        }
    }
    let thresh = max_r * quality_level.clamp(0.0, 1.0);
    let mut candidates = Vec::new();
    for y in 2..(h - 2) {
        for x in 2..(w - 2) {
            let v = resp[y * w + x];
            if v <= thresh {
                continue;
            }
            let mut is_max = true;
            'nms: for dy in -1..=1_isize {
                for dx in -1..=1_isize {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let n = resp[(y as isize + dy) as usize * w + (x as isize + dx) as usize];
                    if n > v {
                        is_max = false;
                        break 'nms;
                    }
                }
            }
            if is_max {
                candidates.push(FeaturePoint { x: x as f32, y: y as f32, response: v });
            }
        }
    }
    candidates.sort_by(|a, b| b.response.total_cmp(&a.response));
    let min_d2 = min_distance * min_distance;
    let mut kept: Vec<FeaturePoint> = Vec::with_capacity(max_features.min(candidates.len()));
    for c in candidates {
        if kept.iter().all(|k| {
            let dx = k.x - c.x;
            let dy = k.y - c.y;
            dx * dx + dy * dy >= min_d2
        }) {
            kept.push(c);
            if kept.len() >= max_features {
                break;
            }
        }
    }
    kept
}

/// Parameters controlling pyramidal KLT tracking.
#[derive(Debug, Clone, Copy)]
pub struct KltParams {
    pub win_radius: isize,
    pub max_iters: usize,
    pub epsilon: f32,
    pub min_eigenvalue: f32,
    pub max_fb_error: f32,
}

impl Default for KltParams {
    fn default() -> Self {
        Self {
            win_radius: 7,
            max_iters: 30,
            epsilon: 1e-4,
            min_eigenvalue: 1e-4,
            max_fb_error: 0.5,
        }
    }
}

fn klt_level(
    prev: &GrayImage,
    next: &GrayImage,
    pt: [f32; 2],
    init_guess: [f32; 2],
    params: KltParams,
) -> Option<[f32; 2]> {
    let r = params.win_radius;
    let side = (2 * r + 1) as usize;
    let mut template = Vec::with_capacity(side * side);
    let mut grads = Vec::with_capacity(side * side);
    let (mut gxx, mut gxy, mut gyy) = (0.0_f64, 0.0_f64, 0.0_f64);
    for dy in -r..=r {
        for dx in -r..=r {
            let px = pt[0] + dx as f32;
            let py = pt[1] + dy as f32;
            template.push(prev.sample_bilinear(px, py));
            let [gx, gy] = prev.sample_grad(px, py);
            grads.push([gx, gy]);
            gxx += f64::from(gx) * f64::from(gx);
            gxy += f64::from(gx) * f64::from(gy);
            gyy += f64::from(gy) * f64::from(gy);
        }
    }
    let det = gxx * gyy - gxy * gxy;
    let tr = gxx + gyy;
    let diff = gxx - gyy;
    let lam_min = 0.5 * (tr - (diff * diff + 4.0 * gxy * gxy).sqrt());
    let area = (side * side) as f64;
    if det.abs() < 1e-12 || lam_min / area < f64::from(params.min_eigenvalue) {
        return None;
    }

    let mut cur = init_guess;
    for _ in 0..params.max_iters {
        let (mut bx, mut by) = (0.0_f64, 0.0_f64);
        let mut idx = 0usize;
        for dy in -r..=r {
            for dx in -r..=r {
                let nx = cur[0] + dx as f32;
                let ny = cur[1] + dy as f32;
                let it = f64::from(template[idx] - next.sample_bilinear(nx, ny));
                bx += it * f64::from(grads[idx][0]);
                by += it * f64::from(grads[idx][1]);
                idx += 1;
            }
        }
        let step_x = (gyy * bx - gxy * by) / det;
        let step_y = (-gxy * bx + gxx * by) / det;
        cur[0] += step_x as f32;
        cur[1] += step_y as f32;
        if cur[0] < -4.0
            || cur[1] < -4.0
            || cur[0] > next.width as f32 + 4.0
            || cur[1] > next.height as f32 + 4.0
        {
            return None;
        }
        if step_x * step_x + step_y * step_y < f64::from(params.epsilon * params.epsilon) {
            break;
        }
    }
    Some(cur)
}

/// Track one point from `prev` to `next` using coarse-to-fine pyramidal KLT.
#[must_use]
pub fn track_klt_point(
    prev: &GrayPyramid,
    next: &GrayPyramid,
    pt: [f32; 2],
    params: KltParams,
) -> Option<[f32; 2]> {
    let levels = prev.levels.len().min(next.levels.len());
    if levels == 0 {
        return None;
    }
    let scale_top = 0.5_f32.powi((levels - 1) as i32);
    let mut guess = [pt[0] * scale_top, pt[1] * scale_top];
    for l in (0..levels).rev() {
        let s = 0.5_f32.powi(l as i32);
        let p_l = [pt[0] * s, pt[1] * s];
        guess = match klt_level(&prev.levels[l], &next.levels[l], p_l, guess, params) {
            Some(g) => g,
            None if l == levels - 1 => p_l,
            None => return None,
        };
        if l > 0 {
            guess[0] *= 2.0;
            guess[1] *= 2.0;
        }
    }
    if params.max_fb_error.is_finite() {
        // Forward-backward consistency check at full precision.
        let mut back = guess;
        for l in (0..levels).rev() {
            let s = 0.5_f32.powi(l as i32);
            let q_l = [guess[0] * s, guess[1] * s];
            if l == levels - 1 {
                back = q_l;
            }
            back = klt_level(&next.levels[l], &prev.levels[l], q_l, back, params)?;
            if l > 0 {
                back[0] *= 2.0;
                back[1] *= 2.0;
            }
        }
        let fb = ((back[0] - pt[0]).powi(2) + (back[1] - pt[1]).powi(2)).sqrt();
        if fb > params.max_fb_error {
            return None;
        }
    }
    Some(guess)
}

/// Track a batch of points, returning `(src, dst)` pairs that passed forward-backward checks.
#[must_use]
pub fn track_klt_points(
    prev: &GrayPyramid,
    next: &GrayPyramid,
    pts: &[[f32; 2]],
    params: KltParams,
) -> Vec<([f32; 2], [f32; 2])> {
    pts.iter().filter_map(|&p| track_klt_point(prev, next, p, params).map(|q| (p, q))).collect()
}

/// Supported 2D motion models for point/cloud tracking (`SPEC_COLOR_PAGE.md` §8.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackModel {
    PanTilt,
    Similarity,
    Perspective,
}

/// Tracker mode matching `SPEC_COLOR_PAGE.md` §8.4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackMode {
    Cloud,
    Point,
    Planar,
}

/// Multiply two row-major 3x3 homographies `a * b`.
#[must_use]
pub fn mul_h(a: [f64; 9], b: [f64; 9]) -> [f64; 9] {
    let mut o = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            o[r * 3 + c] = a[r * 3] * b[c] + a[r * 3 + 1] * b[3 + c] + a[r * 3 + 2] * b[6 + c];
        }
    }
    let s = o[8];
    if s.abs() > 1e-12 {
        for v in &mut o {
            *v /= s;
        }
    }
    o
}

/// Apply a row-major 3x3 homography to `(x, y)`.
#[inline]
#[must_use]
pub fn apply_h(h: &[f64; 9], p: [f64; 2]) -> [f64; 2] {
    let w = (h[6] * p[0] + h[7] * p[1] + h[8]).max(1e-12);
    [(h[0] * p[0] + h[1] * p[1] + h[2]) / w, (h[3] * p[0] + h[4] * p[1] + h[5]) / w]
}

/// Invert a row-major 3x3 matrix.
#[must_use]
pub fn invert_h(m: [f64; 9]) -> Option<[f64; 9]> {
    let a = m[0];
    let b = m[1];
    let c = m[2];
    let d = m[3];
    let e = m[4];
    let f = m[5];
    let g = m[6];
    let h = m[7];
    let i = m[8];
    let c00 = e * i - f * h;
    let c01 = -(d * i - f * g);
    let c02 = d * h - e * g;
    let det = a * c00 + b * c01 + c * c02;
    if det.abs() < 1e-15 {
        return None;
    }
    let inv = 1.0 / det;
    Some([
        c00 * inv,
        -(b * i - c * h) * inv,
        (b * f - c * e) * inv,
        c01 * inv,
        (a * i - c * g) * inv,
        -(a * f - c * d) * inv,
        c02 * inv,
        -(a * h - b * g) * inv,
        (a * e - b * d) * inv,
    ])
}

/// Identity row-major 3x3 homography.
pub const IDENTITY_H: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// Decompose a similarity/affine-like 3x3 matrix into `(tx, ty, scale, angle_rad)`.
#[must_use]
pub fn decompose_similarity(h: [f64; 9]) -> (f64, f64, f64, f64) {
    let scale = (h[0] * h[0] + h[3] * h[3]).sqrt();
    let angle = h[3].atan2(h[0]);
    (h[2], h[5], scale, angle)
}

/// Construct a row-major 3x3 similarity homography from `(tx, ty, scale, angle_rad)`.
#[must_use]
pub fn compose_similarity(tx: f64, ty: f64, scale: f64, angle_rad: f64) -> [f64; 9] {
    let (s, c) = angle_rad.sin_cos();
    let a = scale * c;
    let b = scale * s;
    [a, -b, tx, b, a, ty, 0.0, 0.0, 1.0]
}

fn solve_linear<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for col in 0..N {
        let mut pivot = col;
        let mut best = a[col][col].abs();
        for (row, rdata) in a.iter().enumerate().skip(col + 1) {
            let v = rdata[col].abs();
            if v > best {
                best = v;
                pivot = row;
            }
        }
        if best < 1e-14 {
            return None;
        }
        if pivot != col {
            a.swap(col, pivot);
            b.swap(col, pivot);
        }
        let diag = a[col][col];
        for row in (col + 1)..N {
            let f = a[row][col] / diag;
            for k in col..N {
                a[row][k] -= f * a[col][k];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = [0.0; N];
    for i in (0..N).rev() {
        let mut s = b[i];
        for k in (i + 1)..N {
            s -= a[i][k] * x[k];
        }
        x[i] = s / a[i][i];
    }
    Some(x)
}

/// Least-squares similarity fit (`z' = (a + i b) z + (tx + i ty)`).
#[must_use]
pub fn fit_similarity(pairs: &[([f32; 2], [f32; 2])]) -> Option<[f64; 9]> {
    let n = pairs.len() as f64;
    if pairs.len() < 2 {
        return None;
    }
    let (mut mx, mut my, mut ux, mut uy) = (0.0, 0.0, 0.0, 0.0);
    for &(p, q) in pairs {
        mx += f64::from(p[0]);
        my += f64::from(p[1]);
        ux += f64::from(q[0]);
        uy += f64::from(q[1]);
    }
    mx /= n;
    my /= n;
    ux /= n;
    uy /= n;
    let (mut num_r, mut num_i, mut den) = (0.0, 0.0, 0.0);
    for &(p, q) in pairs {
        let dx = f64::from(p[0]) - mx;
        let dy = f64::from(p[1]) - my;
        let ex = f64::from(q[0]) - ux;
        let ey = f64::from(q[1]) - uy;
        num_r += dx * ex + dy * ey;
        num_i += dx * ey - dy * ex;
        den += dx * dx + dy * dy;
    }
    if den < 1e-12 {
        return None;
    }
    let a = num_r / den;
    let b = num_i / den;
    let tx = ux - (a * mx - b * my);
    let ty = uy - (b * mx + a * my);
    Some([a, -b, tx, b, a, ty, 0.0, 0.0, 1.0])
}

fn normalize_points(pts: &[[f64; 2]]) -> ([f64; 9], Vec<[f64; 2]>) {
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p[0]).sum::<f64>() / n;
    let my = pts.iter().map(|p| p[1]).sum::<f64>() / n;
    let mean_d =
        pts.iter().map(|p| ((p[0] - mx).powi(2) + (p[1] - my).powi(2)).sqrt()).sum::<f64>() / n;
    let s = if mean_d > 1e-12 { std::f64::consts::SQRT_2 / mean_d } else { 1.0 };
    let t = [s, 0.0, -s * mx, 0.0, s, -s * my, 0.0, 0.0, 1.0];
    let norm = pts.iter().map(|p| [s * (p[0] - mx), s * (p[1] - my)]).collect();
    (t, norm)
}

/// Normalized DLT homography fit with `h[8] = 1` (normal equations, `>= 4` correspondences).
#[must_use]
pub fn fit_homography(pairs: &[([f32; 2], [f32; 2])]) -> Option<[f64; 9]> {
    if pairs.len() < 4 {
        return None;
    }
    let ps: Vec<[f64; 2]> =
        pairs.iter().map(|&(p, _)| [f64::from(p[0]), f64::from(p[1])]).collect();
    let qs: Vec<[f64; 2]> =
        pairs.iter().map(|&(_, q)| [f64::from(q[0]), f64::from(q[1])]).collect();
    let (tp, np) = normalize_points(&ps);
    let (tq, nq) = normalize_points(&qs);
    let mut ata = [[0.0_f64; 8]; 8];
    let mut atb = [0.0_f64; 8];
    for (p, q) in np.iter().zip(&nq) {
        let r1 = [p[0], p[1], 1.0, 0.0, 0.0, 0.0, -q[0] * p[0], -q[0] * p[1]];
        let r2 = [0.0, 0.0, 0.0, p[0], p[1], 1.0, -q[1] * p[0], -q[1] * p[1]];
        for i in 0..8 {
            atb[i] += r1[i] * q[0] + r2[i] * q[1];
            for j in 0..8 {
                ata[i][j] += r1[i] * r1[j] + r2[i] * r2[j];
            }
        }
    }
    let x = solve_linear(ata, atb)?;
    let h_norm = [x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], 1.0];
    let tq_inv = invert_h(tq)?;
    Some(mul_h(tq_inv, mul_h(h_norm, tp)))
}

struct XorShift64(u64);
impl XorShift64 {
    fn next_usize(&mut self, upper: usize) -> usize {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x as usize) % upper
    }
}

/// Deterministic RANSAC motion fit returning `(homography, inlier_indices)`.
#[must_use]
pub fn estimate_motion_ransac(
    pairs: &[([f32; 2], [f32; 2])],
    model: TrackModel,
    inlier_thresh_px: f64,
    iterations: usize,
) -> Option<([f64; 9], Vec<usize>)> {
    if pairs.is_empty() {
        return None;
    }
    let thresh2 = inlier_thresh_px * inlier_thresh_px;
    let mut rng = XorShift64(0x9E37_79B9_7F4A_7C15);
    match model {
        TrackModel::PanTilt => {
            let mut dxs: Vec<f64> = pairs.iter().map(|&(p, q)| f64::from(q[0] - p[0])).collect();
            let mut dys: Vec<f64> = pairs.iter().map(|&(p, q)| f64::from(q[1] - p[1])).collect();
            dxs.sort_by(f64::total_cmp);
            dys.sort_by(f64::total_cmp);
            let tx = dxs[dxs.len() / 2];
            let ty = dys[dys.len() / 2];
            let h = [1.0, 0.0, tx, 0.0, 1.0, ty, 0.0, 0.0, 1.0];
            let inliers: Vec<usize> = pairs
                .iter()
                .enumerate()
                .filter_map(|(i, &(p, q))| {
                    let e2 = (f64::from(p[0]) + tx - f64::from(q[0])).powi(2)
                        + (f64::from(p[1]) + ty - f64::from(q[1])).powi(2);
                    (e2 <= thresh2).then_some(i)
                })
                .collect();
            if inliers.is_empty() {
                return Some((h, (0..pairs.len()).collect()));
            }
            let mtx =
                inliers.iter().map(|&i| f64::from(pairs[i].1[0] - pairs[i].0[0])).sum::<f64>()
                    / inliers.len() as f64;
            let mty =
                inliers.iter().map(|&i| f64::from(pairs[i].1[1] - pairs[i].0[1])).sum::<f64>()
                    / inliers.len() as f64;
            Some(([1.0, 0.0, mtx, 0.0, 1.0, mty, 0.0, 0.0, 1.0], inliers))
        }
        TrackModel::Similarity => {
            if pairs.len() < 2 {
                return estimate_motion_ransac(pairs, TrackModel::PanTilt, inlier_thresh_px, 1);
            }
            let mut best_inliers = Vec::new();
            let mut best_err = f64::INFINITY;
            for _ in 0..iterations.max(1) {
                let i0 = rng.next_usize(pairs.len());
                let i1 = rng.next_usize(pairs.len());
                if i0 == i1 {
                    continue;
                }
                let Some(h) = fit_similarity(&[pairs[i0], pairs[i1]]) else { continue };
                let mut cur = Vec::new();
                let mut err_sum = 0.0;
                for (i, &(p, q)) in pairs.iter().enumerate() {
                    let proj = apply_h(&h, [f64::from(p[0]), f64::from(p[1])]);
                    let e2 =
                        (proj[0] - f64::from(q[0])).powi(2) + (proj[1] - f64::from(q[1])).powi(2);
                    if e2 <= thresh2 {
                        cur.push(i);
                        err_sum += e2;
                    }
                }
                if cur.len() > best_inliers.len()
                    || (cur.len() == best_inliers.len() && err_sum < best_err)
                {
                    best_inliers = cur;
                    best_err = err_sum;
                }
            }
            if best_inliers.len() < 2 {
                return fit_similarity(pairs).map(|h| (h, (0..pairs.len()).collect()));
            }
            let subset: Vec<_> = best_inliers.iter().map(|&i| pairs[i]).collect();
            Some((fit_similarity(&subset)?, best_inliers))
        }
        TrackModel::Perspective => {
            if pairs.len() < 4 {
                return estimate_motion_ransac(
                    pairs,
                    TrackModel::Similarity,
                    inlier_thresh_px,
                    iterations,
                );
            }
            let mut best_inliers = Vec::new();
            let mut best_err = f64::INFINITY;
            for _ in 0..iterations.max(1) {
                let mut idxs = [0usize; 4];
                for s in &mut idxs {
                    *s = rng.next_usize(pairs.len());
                }
                if (0..4).any(|a| ((a + 1)..4).any(|b| idxs[a] == idxs[b])) {
                    continue;
                }
                let sample = [pairs[idxs[0]], pairs[idxs[1]], pairs[idxs[2]], pairs[idxs[3]]];
                let Some(h) = fit_homography(&sample) else { continue };
                let mut cur = Vec::new();
                let mut err_sum = 0.0;
                for (i, &(p, q)) in pairs.iter().enumerate() {
                    let proj = apply_h(&h, [f64::from(p[0]), f64::from(p[1])]);
                    let e2 =
                        (proj[0] - f64::from(q[0])).powi(2) + (proj[1] - f64::from(q[1])).powi(2);
                    if e2 <= thresh2 {
                        cur.push(i);
                        err_sum += e2;
                    }
                }
                if cur.len() > best_inliers.len()
                    || (cur.len() == best_inliers.len() && err_sum < best_err)
                {
                    best_inliers = cur;
                    best_err = err_sum;
                }
            }
            if best_inliers.len() < 4 {
                return fit_homography(pairs).map(|h| (h, (0..pairs.len()).collect()));
            }
            let subset: Vec<_> = best_inliers.iter().map(|&i| pairs[i]).collect();
            Some((fit_homography(&subset)?, best_inliers))
        }
    }
}

/// Planar ECC (Enhanced Correlation Coefficient, Evangelidis & Psarakis 2008) refinement
/// of a 3x3 homography mapping template coordinates `prev` into target coordinates `next`.
#[must_use]
pub fn refine_planar_ecc(
    prev: &GrayPyramid,
    next: &GrayPyramid,
    init_h: [f64; 9],
    roi_rect: [f32; 4],
    max_iters_per_level: usize,
) -> [f64; 9] {
    let levels = prev.levels.len().min(next.levels.len());
    if levels == 0 {
        return init_h;
    }
    let mut h = init_h;
    for l in (0..levels).rev() {
        let s = 0.5_f64.powi(l as i32);
        let scale_m = [s, 0.0, 0.0, 0.0, s, 0.0, 0.0, 0.0, 1.0];
        let scale_inv = [1.0 / s, 0.0, 0.0, 0.0, 1.0 / s, 0.0, 0.0, 0.0, 1.0];
        let mut hl = mul_h(scale_m, mul_h(h, scale_inv));
        let pimg = &prev.levels[l];
        let nimg = &next.levels[l];
        let x0 =
            ((f64::from(roi_rect[0]) * s).floor() as usize).clamp(1, pimg.width.saturating_sub(2));
        let y0 =
            ((f64::from(roi_rect[1]) * s).floor() as usize).clamp(1, pimg.height.saturating_sub(2));
        let x1 = ((f64::from(roi_rect[2]) * s).ceil() as usize)
            .clamp(x0 + 1, pimg.width.saturating_sub(1));
        let y1 = ((f64::from(roi_rect[3]) * s).ceil() as usize)
            .clamp(y0 + 1, pimg.height.saturating_sub(1));
        let step = ((x1 - x0).max(y1 - y0) / 48).max(1);

        let mut samples = Vec::new();
        let mut t_mean = 0.0_f64;
        for y in (y0..y1).step_by(step) {
            for x in (x0..x1).step_by(step) {
                let tv = f64::from(pimg.data[y * pimg.width + x]);
                samples.push((x as f64, y as f64, tv));
                t_mean += tv;
            }
        }
        if samples.len() < 8 {
            continue;
        }
        t_mean /= samples.len() as f64;
        let t_zm: Vec<f64> = samples.iter().map(|s| s.2 - t_mean).collect();
        let t_norm = t_zm.iter().map(|v| v * v).sum::<f64>().sqrt();
        if t_norm < 1e-8 {
            continue;
        }

        for _ in 0..max_iters_per_level.max(1) {
            let mut w_vals = Vec::with_capacity(samples.len());
            let mut w_mean = 0.0_f64;
            let mut jac = Vec::with_capacity(samples.len());
            for &(x, y, _) in &samples {
                let q = apply_h(&hl, [x, y]);
                let wv = f64::from(nimg.sample_bilinear(q[0] as f32, q[1] as f32));
                let [gx, gy] = nimg.sample_grad(q[0] as f32, q[1] as f32);
                let den = (hl[6] * x + hl[7] * y + hl[8]).max(1e-12);
                let inv_d = 1.0 / den;
                let gxf = f64::from(gx);
                let gyf = f64::from(gy);
                // Jacobian wrt `[h0, h1, h2, h3, h4, h5, h6, h7]`.
                jac.push([
                    gxf * x * inv_d,
                    gxf * y * inv_d,
                    gxf * inv_d,
                    gyf * x * inv_d,
                    gyf * y * inv_d,
                    gyf * inv_d,
                    -(gxf * q[0] + gyf * q[1]) * x * inv_d,
                    -(gxf * q[0] + gyf * q[1]) * y * inv_d,
                ]);
                w_vals.push(wv);
                w_mean += wv;
            }
            w_mean /= samples.len() as f64;
            let mut w_zm = vec![0.0_f64; samples.len()];
            let mut w_norm2 = 0.0_f64;
            let mut tw = 0.0_f64;
            for i in 0..samples.len() {
                w_zm[i] = w_vals[i] - w_mean;
                w_norm2 += w_zm[i] * w_zm[i];
                tw += t_zm[i] * w_zm[i];
            }
            if w_norm2 < 1e-10 || tw.abs() < 1e-10 {
                break;
            }
            let mut hess = [[0.0_f64; 8]; 8];
            let mut rhs = [0.0_f64; 8];
            let mut jt_w = [0.0_f64; 8];
            let mut jt_t = [0.0_f64; 8];
            let mut jt_mean = [0.0_f64; 8];
            for ji in &jac {
                for a in 0..8 {
                    jt_mean[a] += ji[a];
                }
            }
            for v in &mut jt_mean {
                *v /= samples.len() as f64;
            }
            for i in 0..samples.len() {
                let ji = &jac[i];
                for a in 0..8 {
                    let ja = ji[a] - jt_mean[a];
                    jt_w[a] += ja * w_zm[i];
                    jt_t[a] += ja * t_zm[i];
                    for b in 0..8 {
                        hess[a][b] += ja * (jac[i][b] - jt_mean[b]);
                    }
                }
            }
            // Small Levenberg-Marquardt damping for stability on flat patches.
            for (d, row) in hess.iter_mut().enumerate() {
                row[d] += 1e-6 * row[d].max(1.0);
            }
            // ECC closed-form lambda step (Eq. 21-22, Evangelidis & Psarakis 2008).
            let mut hinv_jw = [0.0_f64; 8];
            let mut hinv_jt = [0.0_f64; 8];
            let Some(jw_s) = solve_linear(hess, jt_w) else { break };
            let Some(jt_s) = solve_linear(hess, jt_t) else { break };
            hinv_jw.copy_from_slice(&jw_s);
            hinv_jt.copy_from_slice(&jt_s);
            let num: f64 = (0..8).map(|k| jt_w[k] * hinv_jw[k]).sum();
            let den_l: f64 = (0..8).map(|k| jt_t[k] * hinv_jw[k]).sum();
            let rho_num = w_norm2 - num;
            let rho_den = tw - den_l;
            if rho_den.abs() < 1e-12 {
                break;
            }
            let lam = rho_num / rho_den;
            for k in 0..8 {
                rhs[k] = lam * jt_t[k] - jt_w[k];
            }
            let Some(dp) = solve_linear(hess, rhs) else { break };
            let step2: f64 = dp.iter().map(|v| v * v).sum();
            for k in 0..8 {
                hl[k] += dp[k];
            }
            let _ = hinv_jt;
            if step2 < 1e-10 {
                break;
            }
        }
        h = mul_h(scale_inv, mul_h(hl, scale_m));
    }
    h
}

/// Keyframed per-frame tracking result stored alongside a window or stabilizer.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackFrame {
    pub frame: i64,
    pub homography: [f64; 9],
    pub pan_x: f64,
    pub pan_y: f64,
    pub zoom: f64,
    pub rotate_deg: f64,
}

impl TrackFrame {
    #[must_use]
    pub fn from_homography(frame: i64, h: [f64; 9]) -> Self {
        let (tx, ty, s, rad) = decompose_similarity(h);
        Self { frame, homography: h, pan_x: tx, pan_y: ty, zoom: s, rotate_deg: rad.to_degrees() }
    }
}

/// Editable tracker curve data with Clear / Reverse / Smooth / Stabilize helpers.
#[derive(Debug, Clone, Default)]
pub struct TrackCurve {
    pub frames: Vec<TrackFrame>,
}

impl TrackCurve {
    pub fn clear(&mut self) {
        self.frames.clear();
    }

    pub fn reverse(&mut self) {
        self.frames.reverse();
    }

    /// Smooth decomposed motion curves with a symmetric box/triangle kernel of `radius`.
    pub fn smooth(&mut self, radius: usize) {
        if radius == 0 || self.frames.len() < 3 {
            return;
        }
        let orig = self.frames.clone();
        let n = orig.len();
        for i in 0..n {
            let (mut px, mut py, mut z, mut r, mut wsum) = (0.0, 0.0, 0.0, 0.0, 0.0);
            let lo = i.saturating_sub(radius);
            let hi = (i + radius).min(n - 1);
            for (j, f) in orig.iter().enumerate().take(hi + 1).skip(lo) {
                let w = (radius + 1 - i.abs_diff(j)) as f64;
                px += w * f.pan_x;
                py += w * f.pan_y;
                z += w * f.zoom;
                r += w * f.rotate_deg;
                wsum += w;
            }
            let (sp, sy, sz, sr) = (px / wsum, py / wsum, z / wsum, r / wsum);
            self.frames[i] = TrackFrame {
                frame: orig[i].frame,
                homography: compose_similarity(sp, sy, sz, sr.to_radians()),
                pan_x: sp,
                pan_y: sy,
                zoom: sz,
                rotate_deg: sr,
            };
        }
    }

    /// Compute stabilizing inverse homographies moving each frame toward the smoothed trajectory.
    #[must_use]
    pub fn stabilize_transforms(
        &self,
        smooth_radius: usize,
        strength: f64,
    ) -> Vec<(i64, [f64; 9])> {
        let mut smoothed = self.clone();
        smoothed.smooth(smooth_radius.max(1));
        let st = strength.clamp(0.0, 1.0);
        self.frames
            .iter()
            .zip(&smoothed.frames)
            .map(|(raw, sm)| {
                let dx = (sm.pan_x - raw.pan_x) * st;
                let dy = (sm.pan_y - raw.pan_y) * st;
                let dz = 1.0 + (sm.zoom / raw.zoom.max(1e-6) - 1.0) * st;
                let dr = (sm.rotate_deg - raw.rotate_deg) * st;
                (raw.frame, compose_similarity(dx, dy, dz, dr.to_radians()))
            })
            .collect()
    }

    /// Convert to `PowerWindow::track` format `(frame, [f32; 9])`.
    #[must_use]
    pub fn to_window_track(&self) -> Vec<(i64, [f32; 9])> {
        self.frames.iter().map(|f| (f.frame, f.homography.map(|v| v as f32))).collect()
    }
}

/// Track a synthetic or real sequence frame-by-frame using Cloud (KLT+RANSAC) or Planar (ECC).
#[must_use]
pub fn track_sequence(
    frames: &[GrayImage],
    mode: TrackMode,
    model: TrackModel,
    roi_rect: [f32; 4],
    num_levels: usize,
) -> TrackCurve {
    let mut curve = TrackCurve::default();
    if frames.is_empty() {
        return curve;
    }
    let mut cum_h = IDENTITY_H;
    curve.frames.push(TrackFrame::from_homography(0, cum_h));
    let mut prev_pyr = GrayPyramid::build(frames[0].clone(), num_levels);
    let roi_fn = |x: f32, y: f32| {
        x >= roi_rect[0] && x <= roi_rect[2] && y >= roi_rect[1] && y <= roi_rect[3]
    };
    let klt = KltParams::default();
    for (idx, frame) in frames.iter().enumerate().skip(1) {
        let next_pyr = GrayPyramid::build(frame.clone(), num_levels);
        let step_h = match mode {
            TrackMode::Cloud | TrackMode::Point => {
                let feats = detect_shi_tomasi(&prev_pyr.levels[0], 500, 0.01, 6.0, Some(&roi_fn));
                let pts: Vec<[f32; 2]> = feats.iter().map(|f| [f.x, f.y]).collect();
                let pairs = track_klt_points(&prev_pyr, &next_pyr, &pts, klt);
                estimate_motion_ransac(&pairs, model, 1.0, 200)
                    .map(|(h, _)| h)
                    .unwrap_or(IDENTITY_H)
            }
            TrackMode::Planar => {
                let feats = detect_shi_tomasi(&prev_pyr.levels[0], 200, 0.01, 6.0, Some(&roi_fn));
                let pts: Vec<[f32; 2]> = feats.iter().map(|f| [f.x, f.y]).collect();
                let pairs = track_klt_points(&prev_pyr, &next_pyr, &pts, klt);
                let init = estimate_motion_ransac(&pairs, model, 1.0, 200)
                    .map(|(h, _)| h)
                    .unwrap_or(IDENTITY_H);
                refine_planar_ecc(&prev_pyr, &next_pyr, init, roi_rect, 20)
            }
        };
        cum_h = mul_h(step_h, cum_h);
        curve.frames.push(TrackFrame::from_homography(idx as i64, cum_h));
        prev_pyr = next_pyr;
    }
    curve
}

/// Coarse-to-fine dense pyramidal Lucas-Kanade optical flow `(u, v)` per pixel from `prev` to `next`.
///
/// Reuses [`GrayPyramid`] per `EMAD §4.4` so Optical Flow retiming shares the tracker's pyramid.
#[must_use]
pub fn estimate_dense_flow(
    prev: &GrayPyramid,
    next: &GrayPyramid,
    win_radius: isize,
) -> Vec<[f32; 2]> {
    let levels = prev.levels.len().min(next.levels.len());
    if levels == 0 {
        return Vec::new();
    }
    let mut flow: Vec<[f32; 2]> = Vec::new();
    let mut prev_dims = (0usize, 0usize);
    for l in (0..levels).rev() {
        let p = &prev.levels[l];
        let n = &next.levels[l];
        let mut cur = vec![[0.0_f32; 2]; p.width * p.height];
        if !flow.is_empty() {
            let sx = prev_dims.0 as f32 / p.width as f32;
            let sy = prev_dims.1 as f32 / p.height as f32;
            for y in 0..p.height {
                for x in 0..p.width {
                    let ox = ((x as f32 * sx) as usize).min(prev_dims.0 - 1);
                    let oy = ((y as f32 * sy) as usize).min(prev_dims.1 - 1);
                    let f = flow[oy * prev_dims.0 + ox];
                    cur[y * p.width + x] = [f[0] / sx, f[1] / sy];
                }
            }
        }
        let r = win_radius.max(1);
        for y in 0..p.height {
            for x in 0..p.width {
                let mut u = cur[y * p.width + x];
                for _ in 0..5 {
                    let (mut gxx, mut gxy, mut gyy, mut bx, mut by) =
                        (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
                    for dy in -r..=r {
                        for dx in -r..=r {
                            let px = x as f32 + dx as f32;
                            let py = y as f32 + dy as f32;
                            let [gx, gy] = p.sample_grad(px, py);
                            let it =
                                p.sample_bilinear(px, py) - n.sample_bilinear(px + u[0], py + u[1]);
                            gxx += f64::from(gx) * f64::from(gx);
                            gxy += f64::from(gx) * f64::from(gy);
                            gyy += f64::from(gy) * f64::from(gy);
                            bx += f64::from(it) * f64::from(gx);
                            by += f64::from(it) * f64::from(gy);
                        }
                    }
                    let reg = 1e-3;
                    gxx += reg;
                    gyy += reg;
                    let det = gxx * gyy - gxy * gxy;
                    if det.abs() < 1e-10 {
                        break;
                    }
                    let du = (gyy * bx - gxy * by) / det;
                    let dv = (-gxy * bx + gxx * by) / det;
                    u[0] = (u[0] + du as f32).clamp(-64.0, 64.0);
                    u[1] = (u[1] + dv as f32).clamp(-64.0, 64.0);
                    if du * du + dv * dv < 1e-5 {
                        break;
                    }
                }
                cur[y * p.width + x] = u;
            }
        }
        flow = cur;
        prev_dims = (p.width, p.height);
    }
    flow
}

fn sample_rgba_bilinear(img: &[[f32; 4]], w: usize, h: usize, x: f32, y: f32) -> [f32; 4] {
    let cx = x.clamp(0.0, (w.saturating_sub(1)) as f32);
    let cy = y.clamp(0.0, (h.saturating_sub(1)) as f32);
    let x0 = cx.floor() as usize;
    let y0 = cy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = cx - x0 as f32;
    let fy = cy - y0 as f32;
    let mut out = [0.0_f32; 4];
    for ch in 0..4 {
        let v00 = img[y0 * w + x0][ch];
        let v10 = img[y0 * w + x1][ch];
        let v01 = img[y1 * w + x0][ch];
        let v11 = img[y1 * w + x1][ch];
        let t = v00 + (v10 - v00) * fx;
        let b = v01 + (v11 - v01) * fx;
        out[ch] = t + (b - t) * fy;
    }
    out
}

/// Flow-compensated bidirectional frame interpolation (`t` in `0..1`, `EMAD §4.4`).
#[must_use]
pub fn optical_flow_blend_rgba(
    w: usize,
    h: usize,
    frame_a: &[[f32; 4]],
    frame_b: &[[f32; 4]],
    t: f32,
) -> Vec<[f32; 4]> {
    let t = t.clamp(0.0, 1.0);
    if t <= 1e-6 {
        return frame_a.to_vec();
    }
    if t >= 1.0 - 1e-6 {
        return frame_b.to_vec();
    }
    let pa = GrayPyramid::from_rgba(w, h, frame_a, 4);
    let pb = GrayPyramid::from_rgba(w, h, frame_b, 4);
    let f_ab = estimate_dense_flow(&pa, &pb, 3);
    let f_ba = estimate_dense_flow(&pb, &pa, 3);
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let fa = f_ab[idx];
            let fb = f_ba[idx];
            let sa =
                sample_rgba_bilinear(frame_a, w, h, x as f32 - t * fa[0], y as f32 - t * fa[1]);
            let sb = sample_rgba_bilinear(
                frame_b,
                w,
                h,
                x as f32 - (1.0 - t) * fb[0],
                y as f32 - (1.0 - t) * fb[1],
            );
            out.push([
                sa[0] * (1.0 - t) + sb[0] * t,
                sa[1] * (1.0 - t) + sb[1] * t,
                sa[2] * (1.0 - t) + sb[2] * t,
                sa[3] * (1.0 - t) + sb[3] * t,
            ]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn textured_frame(w: usize, h: usize, inv_h: [f64; 9]) -> GrayImage {
        let mut data = vec![0.0_f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let [u, v] = apply_h(&inv_h, [x as f64, y as f64]);
                // Multi-frequency isotropic texture with strong Shi-Tomasi corners.
                let val = 0.5
                    + 0.22 * (u * 0.21).sin() * (v * 0.19).cos()
                    + 0.18 * ((u * 0.43 + v * 0.13).sin())
                    + 0.15 * ((u * 0.11 - v * 0.37).cos())
                    + 0.10 * ((u * 0.67).sin() * (v * 0.53).sin());
                data[y * w + x] = val as f32;
            }
        }
        GrayImage { width: w, height: h, data }
    }

    #[test]
    fn tracker_klt_similarity_and_pan_below_0_1_px_rms() {
        let (w, h) = (160, 120);
        let roi = [20.0, 20.0, 140.0, 100.0];
        let mut frames = Vec::new();
        let mut truth = Vec::new();
        for f in 0..6 {
            let tx = f as f64 * 2.25;
            let ty = f as f64 * -1.4;
            let scale = 1.0 + f as f64 * 0.015;
            let ang = (f as f64 * 1.5).to_radians();
            // Rotate/scale around center (80, 60) then translate.
            let c1 = [1.0, 0.0, -80.0, 0.0, 1.0, -60.0, 0.0, 0.0, 1.0];
            let c2 = [1.0, 0.0, 80.0 + tx, 0.0, 1.0, 60.0 + ty, 0.0, 0.0, 1.0];
            let mat = mul_h(c2, mul_h(compose_similarity(0.0, 0.0, scale, ang), c1));
            let inv = invert_h(mat).unwrap_or(IDENTITY_H);
            frames.push(textured_frame(w, h, inv));
            truth.push(mat);
        }

        let curve = track_sequence(&frames, TrackMode::Cloud, TrackModel::Similarity, roi, 4);
        assert_eq!(curve.frames.len(), frames.len());
        let test_pts = [[50.0, 40.0], [110.0, 40.0], [50.0, 80.0], [110.0, 80.0]];
        let mut sq_sum = 0.0_f64;
        let mut count = 0usize;
        for (tf, gt) in curve.frames.iter().zip(&truth).skip(1) {
            for p in test_pts {
                let a = apply_h(&tf.homography, p);
                let b = apply_h(gt, p);
                sq_sum += (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
                count += 1;
            }
        }
        let rms = (sq_sum / count as f64).sqrt();
        assert!(rms <= 0.1, "tracker KLT similarity RMS {rms:.4} px > 0.1 px");
    }

    #[test]
    fn tracker_planar_ecc_perspective_below_0_1_px_rms() {
        let (w, h) = (160, 120);
        let roi = [24.0, 20.0, 136.0, 100.0];
        let gt = [1.02, -0.03, 2.5, 0.025, 0.99, -1.75, 0.000_25, -0.000_15, 1.0];
        let f0 = textured_frame(w, h, IDENTITY_H);
        let f1 = textured_frame(w, h, invert_h(gt).unwrap_or(IDENTITY_H));
        let curve = track_sequence(&[f0, f1], TrackMode::Planar, TrackModel::Perspective, roi, 4);
        let est = curve.frames[1].homography;
        let test_pts = [[40.0, 35.0], [120.0, 35.0], [40.0, 85.0], [120.0, 85.0], [80.0, 60.0]];
        let mut sq_sum = 0.0_f64;
        for p in test_pts {
            let a = apply_h(&est, p);
            let b = apply_h(&gt, p);
            sq_sum += (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
        }
        let rms = (sq_sum / test_pts.len() as f64).sqrt();
        assert!(rms <= 0.1, "tracker planar ECC perspective RMS {rms:.4} px > 0.1 px");
    }

    #[test]
    fn tracker_stabilize_and_flow_blend_work() {
        let mut c = TrackCurve {
            frames: (0..5)
                .map(|i| {
                    let jitter = if i % 2 == 0 { 4.0 } else { -4.0 };
                    TrackFrame::from_homography(i, compose_similarity(jitter, 0.0, 1.0, 0.0))
                })
                .collect(),
        };
        let stab = c.stabilize_transforms(1, 1.0);
        assert_eq!(stab.len(), 5);
        c.smooth(1);
        assert!(c.frames[2].pan_x.abs() < 4.0);
        c.reverse();
        assert_eq!(c.frames[0].frame, 4);
        c.clear();
        assert!(c.frames.is_empty());

        let (w, h) = (32, 24);
        let mk = |tx: f64| -> Vec<[f32; 4]> {
            let g = textured_frame(w, h, [1.0, 0.0, -tx, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
            g.data.iter().map(|&v| [v, v, v, 1.0]).collect()
        };
        let fa = mk(0.0);
        let fb = mk(2.0);
        let mid = optical_flow_blend_rgba(w, h, &fa, &fb, 0.5);
        let gt = mk(1.0);
        let interior_err = (6..18)
            .flat_map(|y| (6..26).map(move |x| y * w + x))
            .map(|i| (mid[i][0] - gt[i][0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(interior_err < 0.05, "optical flow mid-frame max err {interior_err}");
    }
}
