// DSD Umbra — Edit/Stage compositing: 29 composite modes (Resolve "Composite Mode" set).
// Spec: docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md §4.6. Inputs are premultiplied,
// scene-linear RGBA32F. Separable modes act on un-premultiplied colour, then the
// result is re-premultiplied and combined with Porter-Duff "over" using opacity.
// Mode ids match umbra_core::timeline::CompositeMode declaration order.
//!include "common/bindings.wgsl"

struct BlendParams {
    // mode id, opacity, unused, unused
    a: vec4f,
    luma_k: vec4f,
};

@group(1) @binding(0) var<uniform> BM: BlendParams;
@group(1) @binding(1) var fg_img: texture_2d<f32>; // upper layer; src_img = lower layer

fn lum(c: vec3f) -> f32 { return dot(c, BM.luma_k.xyz); }

fn clip_color(c: vec3f) -> vec3f {
    let l = lum(c);
    let n = min(c.r, min(c.g, c.b));
    let x = max(c.r, max(c.g, c.b));
    var o = c;
    if (n < 0.0) { o = vec3f(l) + (o - vec3f(l)) * l / max(l - n, 1e-6); }
    if (x > 1.0 && l <= 1.0) { o = vec3f(l) + (o - vec3f(l)) * (1.0 - l) / max(x - l, 1e-6); }
    return o;
}

fn set_lum(c: vec3f, l: f32) -> vec3f { return clip_color(c + vec3f(l - lum(c))); }

fn sat_of(c: vec3f) -> f32 { return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b)); }

fn set_sat(c: vec3f, s: f32) -> vec3f {
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    if (mx - mn <= 1e-6) { return vec3f(0.0); }
    return (c - vec3f(mn)) * s / (mx - mn);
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

fn dodge(b: f32, s: f32) -> f32 {
    if (b <= 0.0) { return 0.0; }
    if (s >= 1.0) { return 1.0; }
    return min(1.0, b / (1.0 - s));
}

fn burn(b: f32, s: f32) -> f32 {
    if (b >= 1.0) { return 1.0; }
    if (s <= 0.0) { return 0.0; }
    return 1.0 - min(1.0, (1.0 - b) / s);
}

fn vivid_ch(b: f32, s: f32) -> f32 {
    if (s <= 0.5) { return burn(b, 2.0 * s); }
    return dodge(b, 2.0 * s - 1.0);
}

fn pin_ch(b: f32, s: f32) -> f32 {
    if (s <= 0.5) { return min(b, 2.0 * s); }
    return max(b, 2.0 * s - 1.0);
}

fn blend(m: i32, b: vec3f, s: vec3f) -> vec3f {
    switch m {
        case 0: { return s; }                                   // Normal
        case 1: { return b + s; }                               // Add
        case 2: { return b - s; }                               // Subtract
        case 3: { return abs(b - s); }                          // Difference
        case 4: { return b * s; }                               // Multiply
        case 5: { return b + s - b * s; }                       // Screen
        case 6: { return vec3f(hard_light_ch(s.r, b.r), hard_light_ch(s.g, b.g), hard_light_ch(s.b, b.b)); } // Overlay
        case 7: { return vec3f(soft_light_ch(b.r, s.r), soft_light_ch(b.g, s.g), soft_light_ch(b.b, s.b)); } // SoftLight
        case 8: { return vec3f(hard_light_ch(b.r, s.r), hard_light_ch(b.g, s.g), hard_light_ch(b.b, s.b)); } // HardLight
        case 9: { return vec3f(vivid_ch(b.r, s.r), vivid_ch(b.g, s.g), vivid_ch(b.b, s.b)); }  // VividLight
        case 10: { return b + 2.0 * s - vec3f(1.0); }           // LinearLight
        case 11: { return vec3f(pin_ch(b.r, s.r), pin_ch(b.g, s.g), pin_ch(b.b, s.b)); }       // PinLight
        case 12: { return step(vec3f(1.0), b + s); }            // HardMix
        case 13: { return min(b, s); }                          // Darken
        case 14: { return max(b, s); }                          // Lighten
        case 15: { return select(b, s, lum(s) < lum(b)); }      // DarkerColor
        case 16: { return select(b, s, lum(s) > lum(b)); }      // LighterColor
        case 17: { return vec3f(dodge(b.r, s.r), dodge(b.g, s.g), dodge(b.b, s.b)); }          // ColorDodge
        case 18: { return vec3f(burn(b.r, s.r), burn(b.g, s.g), burn(b.b, s.b)); }             // ColorBurn
        case 19: { return b + s; }                              // LinearDodge
        case 20: { return b + s - vec3f(1.0); }                 // LinearBurn
        case 21: { return b + s - 2.0 * b * s; }                // Exclusion
        case 22: { return b / max(s, vec3f(1e-6)); }            // Divide
        case 23: { return set_lum(set_sat(s, sat_of(b)), lum(b)); }  // Hue
        case 24: { return set_lum(set_sat(b, sat_of(s)), lum(b)); }  // Saturation
        case 25: { return set_lum(s, lum(b)); }                 // Color
        case 26: { return set_lum(b, lum(s)); }                 // Luminosity
        default: { return s; }
    }
}

// Modes defined on 0..1 (Screen, Overlay, Soft Light, Vivid, Pin, Hard Mix, Dodge, Burn,
// Exclusion) see clamped inputs and pass the base's excess above 1 through (EMAD 4.6).
fn blend_ex(m: i32, b: vec3f, s: vec3f) -> vec3f {
    let clamped = m == 5 || m == 6 || m == 7 || m == 9 || m == 11 || m == 12 || m == 17 || m == 18 || m == 21;
    if (!clamped) { return blend(m, b, s); }
    return blend(m, clamp(b, vec3f(0.0), vec3f(1.0)), clamp(s, vec3f(0.0), vec3f(1.0)))
        + max(b - vec3f(1.0), vec3f(0.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let p = vec2i(id.xy);
    let bg = load_src(p);
    let fg = textureLoad(fg_img, p, 0);
    let mode = i32(BM.a.x);
    let op = clamp(BM.a.y, 0.0, 1.0);
    if (mode == 27) { // LumaMatte: lower layer alpha *= luminance of upper
        let m = clamp(lum(fg.rgb), 0.0, 1.0);
        textureStore(dst_img, p, bg * mix(1.0, m, op));
        return;
    }
    if (mode == 28) { // AlphaMatte
        textureStore(dst_img, p, bg * mix(1.0, fg.a, op));
        return;
    }
    let fa = fg.a * op;
    if (fa <= 0.0) {
        textureStore(dst_img, p, bg);
        return;
    }
    if (mode == 0 && fg.a > 1e-6) {
        textureStore(
            dst_img,
            p,
            vec4f(fg.rgb * op + (1.0 - fa) * bg.rgb, fa + bg.a * (1.0 - fa)),
        );
        return;
    }
    let b = bg.rgb / max(bg.a, 1e-6);
    let s = fg.rgb / max(fg.a, 1e-6);
    // W3C compositing: mixed = (1 - ab) * s + ab * B(b, s); result = over.
    let mixed = (1.0 - bg.a) * s + bg.a * blend_ex(mode, b, s);
    let rgb = fa * mixed + (1.0 - fa) * bg.rgb;
    let a = fa + bg.a * (1.0 - fa);
    textureStore(dst_img, p, vec4f(rgb, a));
}
