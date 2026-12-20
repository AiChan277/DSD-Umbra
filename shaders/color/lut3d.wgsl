// DSD Umbra — 3D LUT apply with tetrahedral interpolation (+ optional 1D shaper).
// Spec: docs/SPEC_COLOR_PAGE.md §9.4. Bit-for-bit algorithm match with
// cpp/color_ocio/src/cube_lut.cpp (tetrahedral, Resolve .cube semantics).
//!include "common/bindings.wgsl"
//!include "common/color.wgsl"

struct LutParams {
    // size_3d, size_1d (0 = none), unused, unused (per-channel bounds live in dom_min/dom_max)
    a: vec4f,
    // shaper domain min, max, mix (0..1 node key output gain), shaper_mode (0=table, 1=UI log, 2=in+out 2-row table)
    b: vec4f,
    // 3D LUT per-channel domain minimum (R, G, B, unused)
    dom_min: vec4f,
    // 3D LUT per-channel domain maximum (R, G, B, unused)
    dom_max: vec4f,
};

const S_UI_MAX: f32 = 1.3925573; // umbra_intermediate_encode(4096.0)

fn s_ui_encode(x: f32) -> f32 {
    return select(-1.0, 1.0, x >= 0.0) * umbra_intermediate_encode(abs(x));
}

fn sample_lut1_row(c: vec3f, lo: f32, hi: f32, row: i32) -> vec3f {
    let n = U.a.y;
    if (n < 2.0) { return c; }
    let t = clamp((c - vec3f(lo)) / max(hi - lo, 1e-6), vec3f(0.0), vec3f(1.0)) * (n - 1.0);
    var o: vec3f;
    for (var i = 0; i < 3; i = i + 1) {
        let i0 = i32(floor(t[i]));
        let i1 = min(i0 + 1, i32(n) - 1);
        let f = t[i] - floor(t[i]);
        let a = textureLoad(lut1, vec2i(i0, row), 0)[i];
        let b = textureLoad(lut1, vec2i(i1, row), 0)[i];
        o[i] = mix(a, b, f);
    }
    return o;
}

@group(1) @binding(0) var<uniform> U: LutParams;
@group(1) @binding(1) var lut3: texture_3d<f32>;
@group(1) @binding(2) var lut1: texture_2d<f32>; // size_1d x 1, rgb

fn shaper(c: vec3f) -> vec3f {
    if (U.b.w > 0.5 && U.b.w < 1.5) {
        return vec3f(
            umbra_intermediate_encode(max(c.r, 0.0)),
            umbra_intermediate_encode(max(c.g, 0.0)),
            umbra_intermediate_encode(max(c.b, 0.0)),
        );
    }
    return sample_lut1_row(c, U.b.x, U.b.y, 0);
}

fn out_shaper(c: vec3f) -> vec3f {
    if (U.b.w > 1.5) {
        let u = vec3f(s_ui_encode(c.r), s_ui_encode(c.g), s_ui_encode(c.b));
        return sample_lut1_row(u, -S_UI_MAX, S_UI_MAX, 1);
    }
    return c;
}

fn at(p: vec3i) -> vec3f {
    return textureLoad(lut3, p, 0).rgb;
}

fn tetra(c: vec3f) -> vec3f {
    let n = U.a.x;
    let span = max(U.dom_max.rgb - U.dom_min.rgb, vec3f(1e-6));
    let x = clamp((c - U.dom_min.rgb) / span, vec3f(0.0), vec3f(1.0)) * (n - 1.0);
    let b = vec3i(min(floor(x), vec3f(n - 2.0)));
    let f = x - vec3f(b);
    let c000 = at(b);
    let c111 = at(b + vec3i(1, 1, 1));
    var o: vec3f;
    if (f.x >= f.y) {
        if (f.y >= f.z) {
            o = (1.0 - f.x) * c000 + (f.x - f.y) * at(b + vec3i(1, 0, 0)) + (f.y - f.z) * at(b + vec3i(1, 1, 0)) + f.z * c111;
        } else if (f.x >= f.z) {
            o = (1.0 - f.x) * c000 + (f.x - f.z) * at(b + vec3i(1, 0, 0)) + (f.z - f.y) * at(b + vec3i(1, 0, 1)) + f.y * c111;
        } else {
            o = (1.0 - f.z) * c000 + (f.z - f.x) * at(b + vec3i(0, 0, 1)) + (f.x - f.y) * at(b + vec3i(1, 0, 1)) + f.y * c111;
        }
    } else {
        if (f.z >= f.y) {
            o = (1.0 - f.z) * c000 + (f.z - f.y) * at(b + vec3i(0, 0, 1)) + (f.y - f.x) * at(b + vec3i(0, 1, 1)) + f.x * c111;
        } else if (f.z >= f.x) {
            o = (1.0 - f.y) * c000 + (f.y - f.z) * at(b + vec3i(0, 1, 0)) + (f.z - f.x) * at(b + vec3i(0, 1, 1)) + f.x * c111;
        } else {
            o = (1.0 - f.y) * c000 + (f.y - f.x) * at(b + vec3i(0, 1, 0)) + (f.x - f.z) * at(b + vec3i(1, 1, 0)) + f.z * c111;
        }
    }
    return o;
}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    if (!in_bounds(id)) { return; }
    let px = load_src(vec2i(id.xy));
    let o = out_shaper(tetra(shaper(px.rgb)));
    textureStore(dst_img, vec2i(id.xy), vec4f(mix(px.rgb, o, U.b.z), px.a));
}
