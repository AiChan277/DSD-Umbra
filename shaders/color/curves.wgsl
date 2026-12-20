// DSD Umbra — Color page: Curves (Custom YRGB + Hue/Lum/Sat curves).
// Spec: docs/SPEC_COLOR_PAGE.md §7.4. Splines are evaluated on the CPU
// (crates/umbra-color) and baked into a 1024 x 9 rgba32float LUT row texture:
//   row 0: custom R,G,B,Y (input code value -> output) packed in r,g,b,a
//   row 1: hue vs hue (degrees offset / 360)  row 2: hue vs sat (gain)
//   row 3: hue vs lum (offset)  row 4: lum vs sat (gain)  row 5: sat vs sat (gain)
//   row 6: sat vs lum (offset)  rows 7-8 reserved
//!include "common/color.wgsl"
//!include "common/bindings.wgsl"

struct CurveParams {
    // intensity r, g, b, y (0..1, "Intensity" sliders)
    intensity: vec4f,
    luma_k: vec4f,
    // soft_clip_low, soft_clip_high, lut_width, enabled_mask (bit flags as float)
    misc: vec4f,
};

@group(1) @binding(0) var<uniform> C: CurveParams;
@group(1) @binding(1) var curve_lut: texture_2d<f32>;

fn lut_row(row: i32, x: f32) -> vec4f {
    let w = i32(C.misc.z);
    let wf = C.misc.z;
    // SPEC_COLOR 7.4.1: Custom YRGB curves (row 0) linearly extrapolate outside [0, 1] without clipping.
    if (row == 0) {
        if (x < 0.0) {
            let a0 = textureLoad(curve_lut, vec2i(0, 0), 0);
            let a1 = textureLoad(curve_lut, vec2i(min(1, w - 1), 0), 0);
            return a0 + (a1 - a0) * (x * (wf - 1.0));
        }
        if (x > 1.0) {
            let b0 = textureLoad(curve_lut, vec2i(max(w - 2, 0), 0), 0);
            let b1 = textureLoad(curve_lut, vec2i(w - 1, 0), 0);
            return b1 + (b1 - b0) * ((x - 1.0) * (wf - 1.0));
        }
    }
    let p = clamp(x, 0.0, 1.0) * (wf - 1.0);
    let i = i32(floor(p));
    let f = p - floor(p);
    let a = textureLoad(curve_lut, vec2i(i, row), 0);
    let b = textureLoad(curve_lut, vec2i(min(i + 1, w - 1), row), 0);
    return mix(a, b, f);
}

fn hue01(c: vec3f) -> f32 {
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    let d = mx - mn;
    if (d <= 1e-6) { return 0.0; }
    var h: f32;
    if (mx == c.r) { h = (c.g - c.b) / d; }
    else if (mx == c.g) { h = 2.0 + (c.b - c.r) / d; }
    else { h = 4.0 + (c.r - c.g) / d; }
    return fract(h / 6.0 + 1.0);
}

fn soft_clip(x: f32) -> f32 {
    let lo = C.misc.x;
    let hi = C.misc.y;
    var v = x;
    if (hi > 0.0 && v > 1.0 - hi) {
        let t = v - (1.0 - hi);
        v = (1.0 - hi) + hi * (1.0 - exp_exact(-t / hi));
    }
    if (lo > 0.0 && v < lo) {
        let t = lo - v;
        v = lo - lo * (1.0 - exp_exact(-t / lo));
    }
    return v;
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    let k = C.luma_k.xyz;
    var c = px.rgb;

    // Custom curves: Y first (applied equally), then per-channel.
    let iy = C.intensity.w;
    let yv = vec3f(lut_row(0, c.r).a, lut_row(0, c.g).a, lut_row(0, c.b).a);
    c = mix(c, yv, iy);
    c = vec3f(mix(c.r, lut_row(0, c.r).r, C.intensity.r),
              mix(c.g, lut_row(0, c.g).g, C.intensity.g),
              mix(c.b, lut_row(0, c.b).b, C.intensity.b));

    // Hue / Lum / Sat curves in Y'CbCr polar form.
    var ycc = to_ycbcr(c, k);
    let h = hue01(c);
    let chroma = length(ycc.yz);
    let sat_n = clamp(chroma * 2.0, 0.0, 1.0);
    let hue_shift = lut_row(1, h).r * 6.28318530718;
    let sat_gain = lut_row(2, h).r * lut_row(4, ycc.x).r * lut_row(5, sat_n).r;
    let lum_off = lut_row(3, h).r + lut_row(6, sat_n).r;
    let sc = sin_cos_exact(hue_shift);
    let s = sc.x;
    let co = sc.y;
    let cb = (ycc.y * co - ycc.z * s) * sat_gain;
    let cr = (ycc.y * s + ycc.z * co) * sat_gain;
    ycc = vec3f(ycc.x + lum_off, cb, cr);
    c = from_ycbcr(ycc, k);
    c = vec3f(soft_clip(c.r), soft_clip(c.g), soft_clip(c.b));
    textureStore(dst_img, vec2i(id.xy), vec4f(c, px.a));
}
