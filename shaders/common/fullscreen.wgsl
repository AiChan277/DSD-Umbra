// DSD Umbra — fullscreen triangle helpers (include-only).

struct FsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};

fn fullscreen_vertex(vi: u32) -> FsOut {
    let uv = vec2f(f32((vi << 1u) & 2u), f32(vi & 2u));
    var o: FsOut;
    o.pos = vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
    o.uv = uv;
    return o;
}
