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

fn srgb_decode(v: f32) -> f32 {
    if (v <= 0.04045) { return v / 12.92; }
    return pow((v + 0.055) / 1.055, 2.4);
}

fn bt1886_encode(l: f32) -> f32 {
    return pow(max(l, 0.0), 1.0 / 2.4);
}

fn bt1886_decode(v: f32) -> f32 {
    return pow(max(v, 0.0), 2.4);
}

fn gamma22_encode(l: f32) -> f32 {
    return pow(max(l, 0.0), 1.0 / 2.2);
}

fn gamma22_decode(v: f32) -> f32 {
    return pow(max(v, 0.0), 2.2);
}

// SMPTE ST 2084, input/output normalized 1.0 = 10000 cd/m^2
fn pq_encode(y: f32) -> f32 {
    let m1 = 2610.0 / 16384.0;
    let m2 = 2523.0 / 4096.0 * 128.0;
    let c1 = 3424.0 / 4096.0;
    let c2 = 2413.0 / 4096.0 * 32.0;
    let c3 = 2392.0 / 4096.0 * 32.0;
    let yp = pow(max(y, 0.0), m1);
    return pow((c1 + c2 * yp) / (1.0 + c3 * yp), m2);
}

fn pq_decode(e: f32) -> f32 {
    let m1 = 2610.0 / 16384.0;
    let m2 = 2523.0 / 4096.0 * 128.0;
    let c1 = 3424.0 / 4096.0;
    let c2 = 2413.0 / 4096.0 * 32.0;
    let c3 = 2392.0 / 4096.0 * 32.0;
    let ep = pow(clamp(e, 0.0, 1.0), 1.0 / m2);
    return pow(max(ep - c1, 0.0) / max(c2 - c3 * ep, 1e-7), 1.0 / m1);
}

// ITU-R BT.2100 HLG OETF/inverse OETF
const HLG_A: f32 = 0.17883277;
const HLG_B: f32 = 0.28466892;
const HLG_C: f32 = 0.55991073;

fn hlg_encode(e: f32) -> f32 {
    let x = max(e, 0.0);
    if (x <= 1.0 / 12.0) { return sqrt(3.0 * x); }
    return HLG_A * log(12.0 * x - HLG_B) + HLG_C;
}

fn hlg_decode(v: f32) -> f32 {
    if (v <= 0.5) {
        let c = max(v, 0.0);
        return c * c / 3.0;
    }
    return (exp((v - HLG_C) / HLG_A) + HLG_B) / 12.0;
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

// Vendor-neutral atan2 (degree-11 minimax, max err ~1.4e-8 rad; avoids driver fast-math drift).
fn atan2_exact(y: f32, x: f32) -> f32 {
    let ax = abs(x);
    let ay = abs(y);
    let mx = max(ax, ay);
    if (mx == 0.0) { return 0.0; }
    let t = min(ax, ay) / mx;
    let s = t * t;
    var p = (((((0.0028662257 * s - 0.0161657367) * s + 0.0429096138) * s - 0.0752896400) * s + 0.1065626393) * s - 0.1420889944) * s + 0.1999355085;
    p = (p * s - 0.3333314528) * s + 1.0;
    var r = t * p;
    if (ay > ax) { r = 1.57079632679 - r; }
    if (x < 0.0) { r = 3.14159265359 - r; }
    if (y < 0.0) { r = -r; }
    return r;
}
