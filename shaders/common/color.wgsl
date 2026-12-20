// DSD Umbra — shared colour functions (include-only library).
// Must stay numerically identical to crates/umbra-color (CPU reference oracle).
// Spec: docs/SPEC_COLOR_PAGE.md §3.

// Vendor-neutral IEEE f32 math (~<= 1e-7 relative / ULP error; avoids Intel/WARP fast-math drift).
fn log2_exact(x_in: f32) -> f32 {
    if (x_in <= 0.0) { return -128.0; }
    var v = x_in;
    var adj = 0;
    if (v < 1.175494e-38) {
        v = v * 8388608.0;
        adj = -23;
    }
    let bx = bitcast<u32>(v);
    var e = i32((bx >> 23u) & 0xffu) - 127 + adj;
    var m = bitcast<f32>((bx & 0x007fffffu) | 0x3f800000u);
    if (m > 1.41421356) {
        m = m * 0.5;
        e = e + 1;
    }
    let z = (m - 1.0) / (m + 1.0);
    let z2 = z * z;
    let poly = ((((1.0 / 9.0) * z2 + 1.0 / 7.0) * z2 + 0.2) * z2 + 1.0 / 3.0) * z2 + 1.0;
    return f32(e) + (2.0 * z * poly) * 1.4426950408889634;
}

fn exp2_exact(x_in: f32) -> f32 {
    if (x_in <= -126.0) { return 0.0; }
    if (x_in >= 128.0) { return bitcast<f32>(0x7f7fffffu); }
    let k = i32(round(x_in));
    let f = (x_in - f32(k)) * 0.6931471805599453;
    let ef = 1.0 + f * (1.0 + f * (0.5 + f * (1.0 / 6.0 + f * (1.0 / 24.0 + f * (1.0 / 120.0 + f * (1.0 / 720.0 + f * (1.0 / 5040.0)))))));
    let scale = bitcast<f32>(u32(k + 127) << 23u);
    return ef * scale;
}

fn ln_exact(x: f32) -> f32 {
    return log2_exact(x) * 0.6931471805599453;
}

fn exp_exact(x: f32) -> f32 {
    if (x <= -87.33654475) { return 0.0; }
    if (x >= 88.72283905) { return bitcast<f32>(0x7f7fffffu); }
    let kf = round(x * 1.4426950408889634);
    let k = i32(kf);
    // Cody-Waite 2-part ln(2) reduction: 5678/8192 has 13 bits so kf*ln2_hi is exact for |k| <= 128.
    let f = (x - kf * 0.693115234375) - kf * 3.19461849453e-5;
    let ef = 1.0 + f * (1.0 + f * (0.5 + f * (1.0 / 6.0 + f * (1.0 / 24.0 + f * (1.0 / 120.0 + f * (1.0 / 720.0 + f * (1.0 / 5040.0)))))));
    let scale = bitcast<f32>(u32(k + 127) << 23u);
    return ef * scale;
}

fn pow_exact(x: f32, y: f32) -> f32 {
    if (y == 0.0) { return 1.0; }
    if (x <= 0.0) { return 0.0; }
    return exp2_exact(y * log2_exact(x));
}

fn sin_cos_exact(x: f32) -> vec2f {
    let k = i32(floor(x * 0.6366197723675814 + 0.5));
    let kf = f32(k);
    // Cody-Waite 3-part pi/2 reduction (exact in f32 mantissa bits for P1, P2).
    let r = ((x - kf * 1.5703125) - kf * 0.0004837512969970703) - kf * 7.5497899549e-8;
    let r2 = r * r;
    let sr = r * (1.0 + r2 * (-1.0 / 6.0 + r2 * (1.0 / 120.0 + r2 * (-1.0 / 5040.0 + r2 * (1.0 / 362880.0)))));
    let cr = 1.0 + r2 * (-0.5 + r2 * (1.0 / 24.0 + r2 * (-1.0 / 720.0 + r2 * (1.0 / 40320.0))));
    let q = u32(k) & 3u;
    if (q == 0u) { return vec2f(sr, cr); }
    if (q == 1u) { return vec2f(cr, -sr); }
    if (q == 2u) { return vec2f(-sr, -cr); }
    return vec2f(-cr, sr);
}

fn sin_exact(x: f32) -> f32 { return sin_cos_exact(x).x; }
fn cos_exact(x: f32) -> f32 { return sin_cos_exact(x).y; }

// Umbra Intermediate (== DaVinci Intermediate constants, ADR-0004)
const UI_A: f32 = 0.0075;
const UI_B: f32 = 7.0;
const UI_C: f32 = 0.07329248;
const UI_M: f32 = 10.44426855;
const UI_LIN_CUT: f32 = 0.00262409;
const UI_LOG_CUT: f32 = 0.02740668;

fn umbra_intermediate_encode(l: f32) -> f32 {
    if (l <= UI_LIN_CUT) { return l * UI_M; }
    return UI_C * (log2_exact(l + UI_A) + UI_B);
}

fn umbra_intermediate_decode(v: f32) -> f32 {
    if (v <= UI_LOG_CUT) { return v / UI_M; }
    return exp2_exact(v / UI_C - UI_B) - UI_A;
}

// ACEScct (S-2016-001)
fn acescct_encode(l: f32) -> f32 {
    if (l <= 0.0078125) { return 10.5402377416545 * l + 0.0729055341958355; }
    return (log2_exact(l) + 9.72) / 17.52;
}

fn acescct_decode(v: f32) -> f32 {
    if (v <= 0.155251141552511) { return (v - 0.0729055341958355) / 10.5402377416545; }
    return exp2_exact(v * 17.52 - 9.72);
}

fn srgb_encode(l: f32) -> f32 {
    if (l <= 0.0031308) { return 12.92 * l; }
    return 1.055 * pow_exact(l, 1.0 / 2.4) - 0.055;
}

fn srgb_decode(v: f32) -> f32 {
    if (v <= 0.04045) { return v / 12.92; }
    return pow_exact((v + 0.055) / 1.055, 2.4);
}

fn bt1886_encode(l: f32) -> f32 {
    return pow_exact(max(l, 0.0), 1.0 / 2.4);
}

fn bt1886_decode(v: f32) -> f32 {
    return pow_exact(max(v, 0.0), 2.4);
}

fn gamma22_encode(l: f32) -> f32 {
    return pow_exact(max(l, 0.0), 1.0 / 2.2);
}

fn gamma22_decode(v: f32) -> f32 {
    return pow_exact(max(v, 0.0), 2.2);
}

// SMPTE ST 2084, input/output normalized 1.0 = 10000 cd/m^2
fn pq_encode(y: f32) -> f32 {
    let m1 = 2610.0 / 16384.0;
    let m2 = 2523.0 / 4096.0 * 128.0;
    let c1 = 3424.0 / 4096.0;
    let c2 = 2413.0 / 4096.0 * 32.0;
    let c3 = 2392.0 / 4096.0 * 32.0;
    let yp = pow_exact(max(y, 0.0), m1);
    return pow_exact((c1 + c2 * yp) / (1.0 + c3 * yp), m2);
}

fn pq_decode(e: f32) -> f32 {
    let m1 = 2610.0 / 16384.0;
    let m2 = 2523.0 / 4096.0 * 128.0;
    let c1 = 3424.0 / 4096.0;
    let c2 = 2413.0 / 4096.0 * 32.0;
    let c3 = 2392.0 / 4096.0 * 32.0;
    let ep = pow_exact(clamp(e, 0.0, 1.0), 1.0 / m2);
    return pow_exact(max(ep - c1, 0.0) / max(c2 - c3 * ep, 1e-7), 1.0 / m1);
}

// ITU-R BT.2100 HLG OETF/inverse OETF
const HLG_A: f32 = 0.17883277;
const HLG_B: f32 = 0.28466892;
const HLG_C: f32 = 0.55991073;

fn hlg_encode(e: f32) -> f32 {
    let x = max(e, 0.0);
    if (x <= 1.0 / 12.0) { return sqrt(3.0 * x); }
    return HLG_A * ln_exact(12.0 * x - HLG_B) + HLG_C;
}

fn hlg_decode(v: f32) -> f32 {
    if (v <= 0.5) {
        let c = max(v, 0.0);
        return c * c / 3.0;
    }
    return (exp_exact((v - HLG_C) / HLG_A) + HLG_B) / 12.0;
}

fn sgn_pow(x: f32, p: f32) -> f32 {
    return sign(x) * pow_exact(abs(x), p);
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
