// DSD Umbra — Color node graph mixers, splitter/combiner and key operations.
// Spec: docs/SPEC_COLOR_PAGE.md §5.2, §6.3-6.7.
// Ops (MX.a.x):
//   0: key-mix        mix(base.rgb, top.rgb, clamp(top.a * key_gain, 0, 1)), alpha = base.a
//   1: parallel-acc   acc.rgb + weight * (top.rgb - base.rgb), alpha = acc.a
//   2: layer-over     mix(acc.rgb, blend_ex(mode, acc.rgb, top.rgb), clamp(top.a * key_gain, 0, 1))
//   3: key-mixer      mode 0=Add, 1=Subtract, 2=Multiply on .a (acc.rgb preserved)
//   4: splitter       replicate channel int(mode) of src to rgb, alpha preserved
//   5: combiner       vec4f(acc.r, top.g, base.b, acc.a)
//   6: key-op         alpha = clamp(key_gain * (invert ? 1 - src.a : src.a) + weight, 0, 1)
//   7: key-combine    mode 0=Mask(union), 1=Matte(intersection), 2=Max(a, b) of acc.a and top.a
//!include "common/bindings.wgsl"

struct MixParams {
    // op, mode, weight (or offset), key_gain
    a: vec4f,
};

@group(1) @binding(0) var<uniform> MX: MixParams;
@group(1) @binding(1) var top_img: texture_2d<f32>;   // node output / upper layer / channel G
@group(1) @binding(2) var base_img: texture_2d<f32>;  // node input / shared input / channel B

const K709: vec3f = vec3f(0.2126, 0.7152, 0.0722);

fn lum(c: vec3f) -> f32 {
    return dot(c, K709);
}

fn clip_color(c: vec3f) -> vec3f {
    let l = lum(c);
    let n = min(c.r, min(c.g, c.b));
    let x = max(c.r, max(c.g, c.b));
    var o = c;
    if (n < 0.0) { o = l + (o - l) * l / max(l - n, 1e-6); }
    if (x > 1.0 && l <= 1.0) { o = l + (o - l) * (1.0 - l) / max(x - l, 1e-6); }
    return o;
}

fn set_lum(c: vec3f, l: f32) -> vec3f {
    return clip_color(c + (l - lum(c)));
}

fn sat_of(c: vec3f) -> f32 {
    return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
}

fn set_sat(c: vec3f, s: f32) -> vec3f {
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    if (mx - mn <= 1e-6) { return vec3f(0.0); }
    return (c - mn) * s / (mx - mn);
}

fn soft_light_ch(b: f32, s: f32) -> f32 {
    if (s <= 0.5) { return b - (1.0 - 2.0 * s) * b * (1.0 - b); }
    var d: f32;
    if (b <= 0.25) { d = ((16.0 * b - 12.0) * b + 4.0) * b; } else { d = sqrt(max(b, 0.0)); }
    return b + (2.0 * s - 1.0) * (d - b);
}

fn hard_light_ch(b: f32, s: f32) -> f32 {
    if (s <= 0.5) { return b * 2.0 * s; }
    let t = 2.0 * s - 1.0;
    return b + t - b * t;
}

fn dodge_ch(b: f32, s: f32) -> f32 {
    if (b <= 0.0) { return 0.0; }
    if (s >= 1.0) { return 1.0; }
    return min(b / (1.0 - s), 1.0);
}

fn burn_ch(b: f32, s: f32) -> f32 {
    if (b >= 1.0) { return 1.0; }
    if (s <= 0.0) { return 0.0; }
    return 1.0 - min((1.0 - b) / s, 1.0);
}

fn vivid_ch(b: f32, s: f32) -> f32 {
    if (s <= 0.5) { return burn_ch(b, 2.0 * s); }
    return dodge_ch(b, 2.0 * s - 1.0);
}

fn pin_ch(b: f32, s: f32) -> f32 {
    if (s <= 0.5) { return min(b, 2.0 * s); }
    return max(b, 2.0 * s - 1.0);
}

fn blend_clamps(m: i32) -> bool {
    return m == 5 || m == 6 || m == 7 || m == 9 || m == 11 || m == 12 || m == 17 || m == 18 || m == 21;
}

fn blend_raw(m: i32, b: vec3f, s: vec3f) -> vec3f {
    switch m {
        case 1, 19: { return b + s; }
        case 2: { return b - s; }
        case 3: { return abs(b - s); }
        case 4: { return b * s; }
        case 5: { return b + s - b * s; }
        case 6: { return vec3f(hard_light_ch(s.r, b.r), hard_light_ch(s.g, b.g), hard_light_ch(s.b, b.b)); }
        case 7: { return vec3f(soft_light_ch(b.r, s.r), soft_light_ch(b.g, s.g), soft_light_ch(b.b, s.b)); }
        case 8: { return vec3f(hard_light_ch(b.r, s.r), hard_light_ch(b.g, s.g), hard_light_ch(b.b, s.b)); }
        case 9: { return vec3f(vivid_ch(b.r, s.r), vivid_ch(b.g, s.g), vivid_ch(b.b, s.b)); }
        case 10: { return b + 2.0 * s - vec3f(1.0); }
        case 11: { return vec3f(pin_ch(b.r, s.r), pin_ch(b.g, s.g), pin_ch(b.b, s.b)); }
        case 12: { return vec3f(select(1.0, 0.0, b.r + s.r < 1.0), select(1.0, 0.0, b.g + s.g < 1.0), select(1.0, 0.0, b.b + s.b < 1.0)); }
        case 13: { return min(b, s); }
        case 14: { return max(b, s); }
        case 15: { if (lum(s) < lum(b)) { return s; } return b; }
        case 16: { if (lum(s) > lum(b)) { return s; } return b; }
        case 17: { return vec3f(dodge_ch(b.r, s.r), dodge_ch(b.g, s.g), dodge_ch(b.b, s.b)); }
        case 18: { return vec3f(burn_ch(b.r, s.r), burn_ch(b.g, s.g), burn_ch(b.b, s.b)); }
        case 20: { return b + s - vec3f(1.0); }
        case 21: { return b + s - 2.0 * b * s; }
        case 22: { return b / max(s, vec3f(1e-6)); }
        case 23: { return set_lum(set_sat(s, sat_of(b)), lum(b)); }
        case 24: { return set_lum(set_sat(b, sat_of(s)), lum(b)); }
        case 25: { return set_lum(s, lum(b)); }
        case 26: { return set_lum(b, lum(s)); }
        default: { return s; }
    }
}

fn blend_ex(m: i32, b: vec3f, s: vec3f) -> vec3f {
    if (!blend_clamps(m)) { return blend_raw(m, b, s); }
    let r = blend_raw(m, clamp(b, vec3f(0.0), vec3f(1.0)), clamp(s, vec3f(0.0), vec3f(1.0)));
    return r + max(b - vec3f(1.0), vec3f(0.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let p = vec2i(id.xy);
    let acc = load_src(p);
    let top = textureLoad(top_img, p, 0);
    let base = textureLoad(base_img, p, 0);
    let op = i32(MX.a.x);
    let mode = i32(MX.a.y);
    var o: vec4f;
    if (op == 0) {
        let k = clamp(top.a * MX.a.w, 0.0, 1.0);
        o = vec4f(mix(base.rgb, top.rgb, k), base.a);
    } else if (op == 1) {
        o = vec4f(acc.rgb + MX.a.z * (top.rgb - base.rgb), acc.a);
    } else if (op == 2) {
        let k = clamp(top.a * MX.a.w, 0.0, 1.0);
        o = vec4f(mix(acc.rgb, blend_ex(mode, acc.rgb, top.rgb), k), acc.a);
    } else if (op == 3) {
        let a = clamp(acc.a, 0.0, 1.0);
        let b = clamp(top.a, 0.0, 1.0);
        var k: f32;
        if (mode == 1) { k = clamp(a - b, 0.0, 1.0); }
        else if (mode == 2) { k = clamp(a * b, 0.0, 1.0); }
        else { k = clamp(a + b, 0.0, 1.0); }
        o = vec4f(acc.rgb, k);
    } else if (op == 4) {
        var ch = acc.r;
        if (mode == 1) { ch = acc.g; } else if (mode == 2) { ch = acc.b; }
        o = vec4f(ch, ch, ch, acc.a);
    } else if (op == 5) {
        o = vec4f(acc.r, top.g, base.b, acc.a);
    } else if (op == 6) {
        var k = acc.a;
        if (mode != 0) { k = 1.0 - k; }
        o = vec4f(acc.rgb, clamp(MX.a.w * k + MX.a.z, 0.0, 1.0));
    } else {
        let a = clamp(acc.a, 0.0, 1.0);
        let b = clamp(top.a, 0.0, 1.0);
        var k: f32;
        if (mode == 1) { k = a * b; } else if (mode == 2) { k = max(a, b); } else { k = clamp(a + b - a * b, 0.0, 1.0); }
        o = vec4f(acc.rgb, k);
    }
    textureStore(dst_img, p, o);
}
