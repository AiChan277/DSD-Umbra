// DSD Umbra — shared colour functions (include-only library).
// Must stay numerically identical to crates/umbra-color (CPU reference oracle).
// Spec: docs/SPEC_COLOR_PAGE.md §3.

// Umbra Intermediate (== DaVinci Intermediate constants, ADR-0004)
const UI_A: f32 = 0.0075;
const UI_B: f32 = 7.0;
const UI_C: f32 = 0.07329248;
const UI_M: f32 = 10.44426855;
const UI_LIN_CUT: f32 = 0.00262409;
const UI_LOG_CUT: f32 = 0.02740668;

fn umbra_intermediate_encode(l: f32) -> f32 {
    if (l <= UI_LIN_CUT) { return l * UI_M; }
    return UI_C * (log2(l + UI_A) + UI_B);
}

fn umbra_intermediate_decode(v: f32) -> f32 {
    if (v <= UI_LOG_CUT) { return v / UI_M; }
    return exp2(v / UI_C - UI_B) - UI_A;
}

// ACEScct (S-2016-001)
fn acescct_encode(l: f32) -> f32 {
    if (l <= 0.0078125) { return 10.5402377416545 * l + 0.0729055341958355; }
    return (log2(l) + 9.72) / 17.52;
}

fn acescct_decode(v: f32) -> f32 {
    if (v <= 0.155251141552511) { return (v - 0.0729055341958355) / 10.5402377416545; }
    return exp2(v * 17.52 - 9.72);
}

fn srgb_encode(l: f32) -> f32 {
    if (l <= 0.0031308) { return 12.92 * l; }
    return 1.055 * pow(l, 1.0 / 2.4) - 0.055;
}

fn bt1886_encode(l: f32) -> f32 {
    return pow(max(l, 0.0), 1.0 / 2.4);
}

// SMPTE ST 2084, input = cd/m^2 / 10000
fn pq_encode(y: f32) -> f32 {
    let m1 = 2610.0 / 16384.0;
    let m2 = 2523.0 / 4096.0 * 128.0;
    let c1 = 3424.0 / 4096.0;
    let c2 = 2413.0 / 4096.0 * 32.0;
    let c3 = 2392.0 / 4096.0 * 32.0;
    let yp = pow(max(y, 0.0), m1);
    return pow((c1 + c2 * yp) / (1.0 + c3 * yp), m2);
}

fn sgn_pow(x: f32, p: f32) -> f32 {
    return sign(x) * pow(abs(x), p);
}

// Luma weights k = (Kr, Kg, Kb)
fn luma(c: vec3f, k: vec3f) -> f32 {
    return dot(c, k);
}

fn to_ycbcr(c: vec3f, k: vec3f) -> vec3f {
    let y = dot(c, k);
    return vec3f(y, (c.b - y) / (2.0 * (1.0 - k.z)), (c.r - y) / (2.0 * (1.0 - k.x)));
}

fn from_ycbcr(ycc: vec3f, k: vec3f) -> vec3f {
    let r = ycc.x + 2.0 * (1.0 - k.x) * ycc.z;
    let b = ycc.x + 2.0 * (1.0 - k.z) * ycc.y;
    let g = (ycc.x - k.x * r - k.z * b) / k.y;
    return vec3f(r, g, b);
}
