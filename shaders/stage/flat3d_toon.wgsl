// DSD Umbra — Stage page: Flattened 3D layer (glTF/FBX/VRM via cpp/model_3d).
// Spec: docs/SPEC_STAGE_PAGE.md §9. Skinned mesh rendered into the layer's own
// RGBA32F target, then composited as a planar layer. Styles:
//   0 Toon   : quantized N.L ramp (band count, band softness), rim light
//   1 Flat   : unlit base colour (cel flat fill)
//   2 Silhouette : solid colour, alpha only (shadow-puppet use)
// Outlines are a separate pass (outline.wgsl) on the depth/normal G-buffer.
// Skinning: linear blend skinning, up to 4 joints per vertex, joint palette
// from ozz-animation pose (model-space matrices) uploaded as a storage buffer.

struct Camera {
    view_proj: mat4x4f,
    view: mat4x4f,
};

struct Material {
    base: vec4f,          // base colour (linear) + alpha
    // style, bands, band softness, rim strength
    style: vec4f,
    // light direction (view space), ambient
    light: vec4f,
    shadow_tint: vec4f,
};

@group(0) @binding(0) var<uniform> cam: Camera;
@group(0) @binding(1) var<storage, read> joints: array<mat4x4f>;
@group(1) @binding(0) var<uniform> mat: Material;
@group(1) @binding(1) var<uniform> model: mat4x4f;

struct VsIn {
    @location(0) pos: vec3f,
    @location(1) nrm: vec3f,
    @location(2) uv: vec2f,
    @location(3) j: vec4u,
    @location(4) w: vec4f,
};

struct VsOut {
    @builtin(position) clip: vec4f,
    @location(0) n_view: vec3f,
    @location(1) uv: vec2f,
    @location(2) depth: f32,
};

struct FsOut {
    @location(0) color: vec4f,
    @location(1) gbuf: vec4f, // view normal xyz, linear depth
};

@vertex
fn vs_main(v: VsIn) -> VsOut {
    var skin = mat4x4f(vec4f(0.0), vec4f(0.0), vec4f(0.0), vec4f(0.0));
    let wsum = v.w.x + v.w.y + v.w.z + v.w.w;
    if (wsum > 0.0) {
        skin = joints[v.j.x] * v.w.x + joints[v.j.y] * v.w.y + joints[v.j.z] * v.w.z + joints[v.j.w] * v.w.w;
    } else {
        skin = mat4x4f(vec4f(1.0, 0.0, 0.0, 0.0), vec4f(0.0, 1.0, 0.0, 0.0), vec4f(0.0, 0.0, 1.0, 0.0), vec4f(0.0, 0.0, 0.0, 1.0));
    }
    let world = model * skin * vec4f(v.pos, 1.0);
    let n = (cam.view * model * skin * vec4f(v.nrm, 0.0)).xyz;
    var o: VsOut;
    o.clip = cam.view_proj * world;
    o.n_view = n;
    o.uv = v.uv;
    o.depth = -(cam.view * world).z;
    return o;
}

@fragment
fn fs_main(i: VsOut) -> FsOut {
    let n = normalize(i.n_view);
    let style = i32(mat.style.x);
    var c: vec3f;
    if (style == 2) {
        c = mat.base.rgb;
    } else if (style == 1) {
        c = mat.base.rgb;
    } else {
        let ndl = dot(n, normalize(mat.light.xyz)) * 0.5 + 0.5;
        let bands = max(mat.style.y, 1.0);
        let soft = max(mat.style.z, 1e-3);
        let q = floor(ndl * bands) / bands;
        let fr = fract(ndl * bands);
        let ramp = q + smoothstep(1.0 - soft, 1.0, fr) / bands;
        let lit = mix(mat.shadow_tint.rgb, vec3f(1.0), ramp);
        let rim = pow(1.0 - max(n.z, 0.0), 4.0) * mat.style.w;
        c = mat.base.rgb * (lit + vec3f(mat.light.w)) + vec3f(rim);
    }
    var o: FsOut;
    o.color = vec4f(c * mat.base.a, mat.base.a);
    o.gbuf = vec4f(n, i.depth);
    return o;
}
