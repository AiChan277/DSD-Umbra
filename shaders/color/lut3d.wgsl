// DSD Umbra — 3D LUT apply with tetrahedral interpolation (+ optional 1D shaper).
// Spec: docs/SPEC_COLOR_PAGE.md §9.4. Bit-for-bit algorithm match with
// cpp/color_ocio/src/cube_lut.cpp (tetrahedral, Resolve .cube semantics).
//!include "common/bindings.wgsl"
//!include "common/color.wgsl"

struct LutParams {
    // size_3d, size_1d (0 = none), domain_min (scalar), domain_max (scalar)
    a: vec4f,
    // shaper domain min, max, mix (0..1 node key output gain), shaper_mode (0=table, 1=UI log)
    b: vec4f,
};

@group(1) @binding(0) var<uniform> U: LutParams;
@group(1) @binding(1) var lut3: texture_3d<f32>;
@group(1) @binding(2) var lut1: texture_2d<f32>; // size_1d x 1, rgb

fn shaper(c: vec3f) -> vec3f {
    if (U.b.w > 0.5) {
        return vec3f(
            umbra_intermediate_encode(max(c.r, 0.0)),
            umbra_intermediate_encode(max(c.g, 0.0)),
            umbra_intermediate_encode(max(c.b, 0.0)),
        );
    }
    let n = U.a.y;
    if (n < 2.0) { return c; }
    let t = clamp((c - vec3f(U.b.x)) / (U.b.y - U.b.x), vec3f(0.0), vec3f(1.0)) * (n - 1.0);
    var o: vec3f;
    for (var i = 0; i < 3; i = i + 1) {
        let i0 = i32(floor(t[i]));
        let i1 = min(i0 + 1, i32(n) - 1);
        let f = t[i] - floor(t[i]);
        let a = textureLoad(lut1, vec2i(i0, 0), 0)[i];
        let b = textureLoad(lut1, vec2i(i1, 0), 0)[i];
        o[i] = mix(a, b, f);
    }
    return o;
}

fn at(p: vec3i) -> vec3f {
    return textureLoad(lut3, p, 0).rgb;
}

fn tetra(c: vec3f) -> vec3f {
    let n = U.a.x;
    let x = clamp((c - vec3f(U.a.z)) / (U.a.w - U.a.z), vec3f(0.0), vec3f(1.0)) * (n - 1.0);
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
    let o = tetra(shaper(px.rgb));
    textureStore(dst_img, vec2i(id.xy), vec4f(mix(px.rgb, o, U.b.z), px.a));
}
