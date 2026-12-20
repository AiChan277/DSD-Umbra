// DSD Umbra — GPU scopes: workgroup-privatized accumulation + clear passes
// (Waveform, Parade, Vectorscope, Histogram, CIE 1931 xy). Spec: docs/SPEC_COLOR_PAGE.md §11.
// Uses a shared 4 KB workgroup cache (`wg_scratch`) to eliminate global atomic contention on
// SMPTE bars and flat regions while falling back safely on collisions to remain 100% bin-exact.

struct ScopeParams {
    // bins_x, bins_y, vectorscope zoom (1 or 2), luma mode (0 = Y, 1 = RGB overlay)
    a: vec4f,
    luma_k: vec4f,
    // Spatial dims: (wave_w, wave_h, parade_w, parade_h)
    dims0: vec4u,
    // Color dims: (vec_w, vec_h, hist_w, cie_w)
    dims1: vec4u,
    // Extra dims: (cie_h, 0, 0, 0)
    dims2: vec4u,
};

@group(0) @binding(0) var view_img: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> bins: array<atomic<u32>>;
@group(0) @binding(2) var<uniform> S: ScopeParams;
@group(1) @binding(0) var<storage, read_write> bins1: array<atomic<u32>>;
@group(1) @binding(1) var<storage, read_write> bins2: array<atomic<u32>>;
@group(1) @binding(2) var<storage, read_write> bins3: array<atomic<u32>>;
@group(1) @binding(3) var<storage, read_write> bins4: array<atomic<u32>>;

// 4 KB direct-mapped open-addressed `(key, count)` cache: keys `0..512`, counts `512..1024`.
const CACHE_SLOTS: u32 = 512u;
var<workgroup> wg_scratch: array<atomic<u32>, 1024>;

fn luma(c: vec3f, k: vec3f) -> f32 {
    return k.x * c.x + k.y * c.y + k.z * c.z;
}

fn to_ycbcr(c: vec3f, k: vec3f) -> vec3f {
    let y = luma(c, k);
    return vec3f(y, (c.b - y) / (2.0 * (1.0 - k.z)), (c.r - y) / (2.0 * (1.0 - k.x)));
}

fn bins_w() -> u32 { return u32(S.a.x); }
fn bins_h() -> u32 { return u32(S.a.y); }

fn init_cache(li: u32) {
    for (var s = li; s < CACHE_SLOTS; s = s + 256u) {
        atomicStore(&wg_scratch[s], 0xFFFFFFFFu);
        atomicStore(&wg_scratch[CACHE_SLOTS + s], 0u);
    }
    workgroupBarrier();
}

fn slm_try_bump(key: u32, count: u32, li: u32) -> bool {
    let stripe = (li & 3u) * 128u;
    let slot = stripe + (((key * 2654435761u) >> 25u) & 127u);
    let cur = atomicLoad(&wg_scratch[slot]);
    if (cur == key) {
        atomicAdd(&wg_scratch[CACHE_SLOTS + slot], count);
        return true;
    }
    let res = atomicCompareExchangeWeak(&wg_scratch[slot], 0xFFFFFFFFu, key);
    if (res.exchanged || res.old_value == key) {
        atomicAdd(&wg_scratch[CACHE_SLOTS + slot], count);
        return true;
    }
    return false;
}

fn cache_bump_2(tag: u32, idx: u32, count: u32, li: u32) {
    if (count == 0u) { return; }
    let key = (tag << 28u) | idx;
    if (!slm_try_bump(key, count, li)) {
        if (tag == 0u) {
            atomicAdd(&bins[idx], count);
        } else {
            atomicAdd(&bins1[idx], count);
        }
    }
}

fn cache_bump_3(tag: u32, idx: u32, count: u32, li: u32) {
    if (count == 0u) { return; }
    let key = (tag << 28u) | idx;
    if (!slm_try_bump(key, count, li)) {
        if (tag == 0u) {
            atomicAdd(&bins[idx], count);
        } else if (tag == 1u) {
            atomicAdd(&bins1[idx], count);
        } else {
            atomicAdd(&bins2[idx], count);
        }
    }
}

fn cache_bump_n(x: u32, y: u32, plane: u32, count: u32, li: u32) {
    let w = bins_w();
    let h = bins_h();
    if (x >= w || y >= h || count == 0u) { return; }
    let idx = plane * w * h + y * w + x;
    if (!slm_try_bump(idx, count, li)) {
        atomicAdd(&bins[idx], count);
    }
}

fn flush_cache(li: u32) {
    workgroupBarrier();
    for (var s = li; s < CACHE_SLOTS; s = s + 256u) {
        let k = atomicLoad(&wg_scratch[s]);
        if (k != 0xFFFFFFFFu) {
            let v = atomicLoad(&wg_scratch[CACHE_SLOTS + s]);
            if (v > 0u) {
                atomicAdd(&bins[k], v);
            }
        }
    }
}

fn flush_cache_2(li: u32) {
    workgroupBarrier();
    for (var s = li; s < CACHE_SLOTS; s = s + 256u) {
        let k = atomicLoad(&wg_scratch[s]);
        if (k != 0xFFFFFFFFu) {
            let v = atomicLoad(&wg_scratch[CACHE_SLOTS + s]);
            if (v > 0u) {
                let tag = k >> 28u;
                let idx = k & 0x0FFFFFFFu;
                if (tag == 0u) {
                    atomicAdd(&bins[idx], v);
                } else {
                    atomicAdd(&bins1[idx], v);
                }
            }
        }
    }
}

fn flush_cache_3(li: u32) {
    workgroupBarrier();
    for (var s = li; s < CACHE_SLOTS; s = s + 256u) {
        let k = atomicLoad(&wg_scratch[s]);
        if (k != 0xFFFFFFFFu) {
            let v = atomicLoad(&wg_scratch[CACHE_SLOTS + s]);
            if (v > 0u) {
                let tag = k >> 28u;
                let idx = k & 0x0FFFFFFFu;
                if (tag == 0u) {
                    atomicAdd(&bins[idx], v);
                } else if (tag == 1u) {
                    atomicAdd(&bins1[idx], v);
                } else {
                    atomicAdd(&bins2[idx], v);
                }
            }
        }
    }
}

fn level_to_row(v: f32) -> u32 {
    let h = f32(bins_h());
    return u32(clamp((1.0 - clamp(v, 0.0, 1.0)) * (h - 1.0), 0.0, h - 1.0));
}

fn cache_bump_5(tag: u32, idx: u32, count: u32, li: u32) {
    if (count == 0u) { return; }
    let key = (tag << 28u) | idx;
    if (!slm_try_bump(key, count, li)) {
        if (tag == 0u) {
            atomicAdd(&bins[idx], count);
        } else if (tag == 1u) {
            atomicAdd(&bins1[idx], count);
        } else if (tag == 2u) {
            atomicAdd(&bins2[idx], count);
        } else if (tag == 3u) {
            atomicAdd(&bins3[idx], count);
        } else {
            atomicAdd(&bins4[idx], count);
        }
    }
}

fn flush_cache_5(li: u32) {
    workgroupBarrier();
    for (var s = li; s < CACHE_SLOTS; s = s + 256u) {
        let k = atomicLoad(&wg_scratch[s]);
        if (k != 0xFFFFFFFFu) {
            let v = atomicLoad(&wg_scratch[CACHE_SLOTS + s]);
            if (v > 0u) {
                let tag = k >> 28u;
                let idx = k & 0x0FFFFFFFu;
                if (tag == 0u) {
                    atomicAdd(&bins[idx], v);
                } else if (tag == 1u) {
                    atomicAdd(&bins1[idx], v);
                } else if (tag == 2u) {
                    atomicAdd(&bins2[idx], v);
                } else if (tag == 3u) {
                    atomicAdd(&bins3[idx], v);
                } else {
                    atomicAdd(&bins4[idx], v);
                }
            }
        }
    }
}

@compute @workgroup_size(256, 1, 1)
fn cs_clear(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(num_workgroups) nwg: vec3u,
) {
    let n = arrayLength(&bins);
    let stride = nwg.x * 256u;
    for (var i = id.x; i < n; i = i + stride) {
        atomicStore(&bins[i], 0u);
    }
}

@compute @workgroup_size(256, 1, 1)
fn cs_clear_5(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(num_workgroups) nwg: vec3u,
) {
    let n0 = arrayLength(&bins);
    let n1 = arrayLength(&bins1);
    let n2 = arrayLength(&bins2);
    let n3 = arrayLength(&bins3);
    let n4 = arrayLength(&bins4);
    let stride = nwg.x * 256u;
    for (var i = id.x; i < n0; i = i + stride) { atomicStore(&bins[i], 0u); }
    for (var i = id.x; i < n1; i = i + stride) { atomicStore(&bins1[i], 0u); }
    for (var i = id.x; i < n2; i = i + stride) { atomicStore(&bins2[i], 0u); }
    for (var i = id.x; i < n3; i = i + stride) { atomicStore(&bins3[i], 0u); }
    for (var i = id.x; i < n4; i = i + stride) { atomicStore(&bins4[i], 0u); }
}

const TILE_W: u32 = 2u;
const TILE_H: u32 = 32u;

fn same_rgb(a: vec3f, b: vec3f) -> bool {
    return all(bitcast<vec3u>(a) == bitcast<vec3u>(b));
}

// Waveform: x = image column (scaled into bins), y = level. Planes 0..2 = R,G,B, 3 = Y.
@compute @workgroup_size(16, 16, 1)
fn cs_waveform(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(local_invocation_index) li: u32,
) {
    init_cache(li);
    let d = textureDimensions(view_img);
    let x0 = id.x * TILE_W;
    let y0 = id.y * TILE_H;
    let bw = bins_w();
    for (var dx = 0u; dx < TILE_W; dx = dx + 1u) {
        let px = x0 + dx;
        if (px >= d.x) { break; }
        let bx = px * bw / d.x;
        var has_run = false;
        var prev_c = vec3f(0.0);
        var run_n = 0u;
        for (var dy = 0u; dy < TILE_H; dy = dy + 1u) {
            let py = y0 + dy;
            if (py >= d.y) { break; }
            let c = textureLoad(view_img, vec2i(i32(px), i32(py)), 0).rgb;
            if (has_run && same_rgb(c, prev_c)) {
                run_n = run_n + 1u;
            } else {
                if (has_run) {
                    cache_bump_n(bx, level_to_row(prev_c.r), 0u, run_n, li);
                    cache_bump_n(bx, level_to_row(prev_c.g), 1u, run_n, li);
                    cache_bump_n(bx, level_to_row(prev_c.b), 2u, run_n, li);
                    cache_bump_n(bx, level_to_row(luma(prev_c, S.luma_k.xyz)), 3u, run_n, li);
                }
                prev_c = c;
                run_n = 1u;
                has_run = true;
            }
        }
        if (has_run) {
            cache_bump_n(bx, level_to_row(prev_c.r), 0u, run_n, li);
            cache_bump_n(bx, level_to_row(prev_c.g), 1u, run_n, li);
            cache_bump_n(bx, level_to_row(prev_c.b), 2u, run_n, li);
            cache_bump_n(bx, level_to_row(luma(prev_c, S.luma_k.xyz)), 3u, run_n, li);
        }
    }
    flush_cache(li);
}

// Parade: same as waveform but each channel occupies one third of the width.
@compute @workgroup_size(16, 16, 1)
fn cs_parade(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(local_invocation_index) li: u32,
) {
    init_cache(li);
    let d = textureDimensions(view_img);
    let x0 = id.x * TILE_W;
    let y0 = id.y * TILE_H;
    let third = bins_w() / 3u;
    for (var dx = 0u; dx < TILE_W; dx = dx + 1u) {
        let px = x0 + dx;
        if (px >= d.x) { break; }
        let bx = px * third / d.x;
        var has_run = false;
        var prev_c = vec3f(0.0);
        var run_n = 0u;
        for (var dy = 0u; dy < TILE_H; dy = dy + 1u) {
            let py = y0 + dy;
            if (py >= d.y) { break; }
            let c = textureLoad(view_img, vec2i(i32(px), i32(py)), 0).rgb;
            if (has_run && same_rgb(c, prev_c)) {
                run_n = run_n + 1u;
            } else {
                if (has_run) {
                    cache_bump_n(bx, level_to_row(prev_c.r), 0u, run_n, li);
                    cache_bump_n(bx + third, level_to_row(prev_c.g), 0u, run_n, li);
                    cache_bump_n(bx + 2u * third, level_to_row(prev_c.b), 0u, run_n, li);
                }
                prev_c = c;
                run_n = 1u;
                has_run = true;
            }
        }
        if (has_run) {
            cache_bump_n(bx, level_to_row(prev_c.r), 0u, run_n, li);
            cache_bump_n(bx + third, level_to_row(prev_c.g), 0u, run_n, li);
            cache_bump_n(bx + 2u * third, level_to_row(prev_c.b), 0u, run_n, li);
        }
    }
    flush_cache(li);
}

// Vectorscope: Cb (x) / Cr (y), 75% graticule targets drawn by the UI.
// zoom 2 doubles the gain (Resolve "2x Zoom").
@compute @workgroup_size(16, 16, 1)
fn cs_vectorscope(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(local_invocation_index) li: u32,
) {
    init_cache(li);
    let d = textureDimensions(view_img);
    let x0 = id.x * TILE_W;
    let y0 = id.y * TILE_H;
    let w = f32(bins_w());
    let h = f32(bins_h());
    var has_run = false;
    var prev_c = vec3f(0.0);
    var run_n = 0u;
    for (var dy = 0u; dy < TILE_H; dy = dy + 1u) {
        let py = y0 + dy;
        if (py >= d.y) { break; }
        for (var dx = 0u; dx < TILE_W; dx = dx + 1u) {
            let px = x0 + dx;
            if (px >= d.x) { break; }
            let c = textureLoad(view_img, vec2i(i32(px), i32(py)), 0).rgb;
            if (has_run && same_rgb(c, prev_c)) {
                run_n = run_n + 1u;
            } else {
                if (has_run) {
                    let ycc = to_ycbcr(prev_c, S.luma_k.xyz) * vec3f(1.0, S.a.z, S.a.z);
                    let x = (ycc.y + 0.5) * (w - 1.0);
                    let y = (0.5 - ycc.z) * (h - 1.0);
                    if (x >= 0.0 && y >= 0.0) {
                        cache_bump_n(u32(x), u32(y), 0u, run_n, li);
                    }
                }
                prev_c = c;
                run_n = 1u;
                has_run = true;
            }
        }
    }
    if (has_run) {
        let ycc = to_ycbcr(prev_c, S.luma_k.xyz) * vec3f(1.0, S.a.z, S.a.z);
        let x = (ycc.y + 0.5) * (w - 1.0);
        let y = (0.5 - ycc.z) * (h - 1.0);
        if (x >= 0.0 && y >= 0.0) {
            cache_bump_n(u32(x), u32(y), 0u, run_n, li);
        }
    }
    flush_cache(li);
}

// Histogram: bins_w buckets, planes R,G,B,Y (bins_h must be 1). Uses the shared 4 KB cache.
@compute @workgroup_size(16, 16, 1)
fn cs_histogram(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(local_invocation_index) li: u32,
) {
    init_cache(li);
    let bw = bins_w();
    let d = textureDimensions(view_img);
    let x0 = id.x * TILE_W;
    let y0 = id.y * TILE_H;
    let n = f32(bw - 1u);
    let k = S.luma_k.xyz;
    var has_run = false;
    var prev_c = vec3f(0.0);
    var run_n = 0u;
    for (var dy = 0u; dy < TILE_H; dy = dy + 1u) {
        let py = y0 + dy;
        if (py >= d.y) { break; }
        for (var dx = 0u; dx < TILE_W; dx = dx + 1u) {
            let px = x0 + dx;
            if (px >= d.x) { break; }
            let c = textureLoad(view_img, vec2i(i32(px), i32(py)), 0).rgb;
            if (has_run && same_rgb(c, prev_c)) {
                run_n = run_n + 1u;
            } else {
                if (has_run) {
                    let v = clamp(vec4f(prev_c, luma(prev_c, k)), vec4f(0.0), vec4f(1.0)) * n;
                    for (var i = 0u; i < 4u; i = i + 1u) {
                        cache_bump_n(u32(v[i]), 0u, i, run_n, li);
                    }
                }
                prev_c = c;
                run_n = 1u;
                has_run = true;
            }
        }
    }
    if (has_run) {
        let v = clamp(vec4f(prev_c, luma(prev_c, k)), vec4f(0.0), vec4f(1.0)) * n;
        for (var i = 0u; i < 4u; i = i + 1u) {
            cache_bump_n(u32(v[i]), 0u, i, run_n, li);
        }
    }
    flush_cache(li);
}

// CIE 1931 xy: input must be linear Rec.709 / sRGB primaries (viewer applies
// inverse display transform first); RGB->XYZ uses the BT.709 matrix.
@compute @workgroup_size(16, 16, 1)
fn cs_cie(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(local_invocation_index) li: u32,
) {
    init_cache(li);
    let d = textureDimensions(view_img);
    let x0 = id.x * TILE_W;
    let y0 = id.y * TILE_H;
    let w = f32(bins_w());
    let h = f32(bins_h());
    var has_run = false;
    var prev_c = vec3f(0.0);
    var run_n = 0u;
    for (var dy = 0u; dy < TILE_H; dy = dy + 1u) {
        let py = y0 + dy;
        if (py >= d.y) { break; }
        for (var dx = 0u; dx < TILE_W; dx = dx + 1u) {
            let px = x0 + dx;
            if (px >= d.x) { break; }
            let c = textureLoad(view_img, vec2i(i32(px), i32(py)), 0).rgb;
            if (has_run && same_rgb(c, prev_c)) {
                run_n = run_n + 1u;
            } else {
                if (has_run) {
                    let cc = max(prev_c, vec3f(0.0));
                    let X = dot(vec3f(0.4123908, 0.3575843, 0.1804808), cc);
                    let Y = dot(vec3f(0.2126390, 0.7151687, 0.0721923), cc);
                    let Z = dot(vec3f(0.0193308, 0.1191948, 0.9505322), cc);
                    let s = X + Y + Z;
                    if (s > 1e-6) {
                        let xy = vec2f(X / s, Y / s);
                        cache_bump_n(u32(xy.x / 0.8 * (w - 1.0)), u32((1.0 - xy.y / 0.9) * (h - 1.0)), 0u, run_n, li);
                    }
                }
                prev_c = c;
                run_n = 1u;
                has_run = true;
            }
        }
    }
    if (has_run) {
        let cc = max(prev_c, vec3f(0.0));
        let X = dot(vec3f(0.4123908, 0.3575843, 0.1804808), cc);
        let Y = dot(vec3f(0.2126390, 0.7151687, 0.0721923), cc);
        let Z = dot(vec3f(0.0193308, 0.1191948, 0.9505322), cc);
        let s = X + Y + Z;
        if (s > 1e-6) {
            let xy = vec2f(X / s, Y / s);
            cache_bump_n(u32(xy.x / 0.8 * (w - 1.0)), u32((1.0 - xy.y / 0.9) * (h - 1.0)), 0u, run_n, li);
        }
    }
    flush_cache(li);
}

fn row_of(v: f32, h: u32) -> u32 {
    let hf = f32(h);
    return u32(clamp((1.0 - clamp(v, 0.0, 1.0)) * (hf - 1.0), 0.0, hf - 1.0));
}

fn bump_spatial_run(c: vec3f, bx_w: u32, bx_p: u32, count: u32, li: u32) {
    let ww = S.dims0.x;
    let wh = S.dims0.y;
    let pw = S.dims0.z;
    let ph = S.dims0.w;
    let wp = ww * wh;
    let rr = row_of(c.r, wh);
    let rg = row_of(c.g, wh);
    let rb = row_of(c.b, wh);
    if (bx_w < ww) {
        let ry = row_of(luma(c, S.luma_k.xyz), wh);
        if (rr < wh) { cache_bump_2(0u, rr * ww + bx_w, count, li); }
        if (rg < wh) { cache_bump_2(0u, wp + rg * ww + bx_w, count, li); }
        if (rb < wh) { cache_bump_2(0u, 2u * wp + rb * ww + bx_w, count, li); }
        if (ry < wh) { cache_bump_2(0u, 3u * wp + ry * ww + bx_w, count, li); }
    }
    let third = pw / 3u;
    if (bx_p < third) {
        let pr = select(row_of(c.r, ph), rr, wh == ph);
        let pg = select(row_of(c.g, ph), rg, wh == ph);
        let pb = select(row_of(c.b, ph), rb, wh == ph);
        if (pr < ph) { cache_bump_2(1u, pr * pw + bx_p, count, li); }
        if (pg < ph) { cache_bump_2(1u, pg * pw + bx_p + third, count, li); }
        if (pb < ph) { cache_bump_2(1u, pb * pw + bx_p + 2u * third, count, li); }
    }
}

fn bump_color_run(c: vec3f, count: u32, li: u32) {
    let k = S.luma_k.xyz;
    let vw = S.dims0.x;
    let vh = S.dims0.y;
    let ycc = to_ycbcr(c, k) * vec3f(1.0, S.a.z, S.a.z);
    let vx = (ycc.y + 0.5) * f32(vw - 1u);
    let vy = (0.5 - ycc.z) * f32(vh - 1u);
    if (vx >= 0.0 && vy >= 0.0) {
        let ux = u32(vx);
        let uy = u32(vy);
        if (ux < vw && uy < vh) {
            cache_bump_3(0u, uy * vw + ux, count, li);
        }
    }
    let hw = S.dims0.z;
    let hv = clamp(vec4f(c, luma(c, k)), vec4f(0.0), vec4f(1.0)) * f32(hw - 1u);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let hb = u32(hv[i]);
        if (hb < hw) {
            cache_bump_3(1u, i * hw + hb, count, li);
        }
    }
    let cw = S.dims0.w;
    let ch = S.dims1.x;
    let cc = max(c, vec3f(0.0));
    let X = dot(vec3f(0.4123908, 0.3575843, 0.1804808), cc);
    let Y = dot(vec3f(0.2126390, 0.7151687, 0.0721923), cc);
    let Z = dot(vec3f(0.0193308, 0.1191948, 0.9505322), cc);
    let s = X + Y + Z;
    if (s > 1e-6) {
        let xy = vec2f(X / s, Y / s);
        let cx = u32(xy.x / 0.8 * f32(cw - 1u));
        let cy = u32((1.0 - xy.y / 0.9) * f32(ch - 1u));
        if (cx < cw && cy < ch) {
            cache_bump_3(2u, cy * cw + cx, count, li);
        }
    }
}

fn bump_wp_5(c: vec3f, bx_w: u32, bx_p: u32, count: u32, li: u32) {
    let k = S.luma_k.xyz;
    let ww = S.dims0.x;
    let wh = S.dims0.y;
    let pw = S.dims0.z;
    let ph = S.dims0.w;
    let wp = ww * wh;
    let rr = row_of(c.r, wh);
    let rg = row_of(c.g, wh);
    let rb = row_of(c.b, wh);
    if (bx_w < ww) {
        let ry = row_of(luma(c, k), wh);
        if (rr < wh) { cache_bump_5(0u, rr * ww + bx_w, count, li); }
        if (rg < wh) { cache_bump_5(0u, wp + rg * ww + bx_w, count, li); }
        if (rb < wh) { cache_bump_5(0u, 2u * wp + rb * ww + bx_w, count, li); }
        if (ry < wh) { cache_bump_5(0u, 3u * wp + ry * ww + bx_w, count, li); }
    }
    let third = pw / 3u;
    if (bx_p < third) {
        let pr = select(row_of(c.r, ph), rr, wh == ph);
        let pg = select(row_of(c.g, ph), rg, wh == ph);
        let pb = select(row_of(c.b, ph), rb, wh == ph);
        if (pr < ph) { cache_bump_5(1u, pr * pw + bx_p, count, li); }
        if (pg < ph) { cache_bump_5(1u, pg * pw + bx_p + third, count, li); }
        if (pb < ph) { cache_bump_5(1u, pb * pw + bx_p + 2u * third, count, li); }
    }
}

fn bump_vhc_5(c: vec3f, count: u32, li: u32) {
    let k = S.luma_k.xyz;
    let luma_v = luma(c, k);
    let vw = S.dims1.x;
    let vh = S.dims1.y;
    let ycc = to_ycbcr(c, k) * vec3f(1.0, S.a.z, S.a.z);
    let vx = (ycc.y + 0.5) * f32(vw - 1u);
    let vy = (0.5 - ycc.z) * f32(vh - 1u);
    if (vx >= 0.0 && vy >= 0.0) {
        let ux = u32(vx);
        let uy = u32(vy);
        if (ux < vw && uy < vh) {
            cache_bump_5(2u, uy * vw + ux, count, li);
        }
    }
    let hw = S.dims1.z;
    let hv = clamp(vec4f(c, luma_v), vec4f(0.0), vec4f(1.0)) * f32(hw - 1u);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let hb = u32(hv[i]);
        if (hb < hw) {
            cache_bump_5(3u, i * hw + hb, count, li);
        }
    }
    let cw = S.dims1.w;
    let ch = S.dims2.x;
    let cc = max(c, vec3f(0.0));
    let X = dot(vec3f(0.4123908, 0.3575843, 0.1804808), cc);
    let Y = dot(vec3f(0.2126390, 0.7151687, 0.0721923), cc);
    let Z = dot(vec3f(0.0193308, 0.1191948, 0.9505322), cc);
    let s = X + Y + Z;
    if (s > 1e-6) {
        let xy = vec2f(X / s, Y / s);
        let cx = u32(xy.x / 0.8 * f32(cw - 1u));
        let cy = u32((1.0 - xy.y / 0.9) * f32(ch - 1u));
        if (cx < cw && cy < ch) {
            cache_bump_5(4u, cy * cw + cx, count, li);
        }
    }
}

// Single-pass 5-scope accumulator with separate spatial/color run compression.
@compute @workgroup_size(16, 16, 1)
fn cs_accumulate_all(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(local_invocation_index) li: u32,
) {
    init_cache(li);
    let d = textureDimensions(view_img);
    let x0 = id.x * TILE_W;
    let y0 = id.y * TILE_H;
    let ww = S.dims0.x;
    let p_third = S.dims0.z / 3u;
    var has_wp = false;
    var wp_c = vec3f(0.0);
    var wp_bxw = 0u;
    var wp_bxp = 0u;
    var wp_n = 0u;
    var has_vhc = false;
    var vhc_c = vec3f(0.0);
    var vhc_n = 0u;
    for (var dx = 0u; dx < TILE_W; dx = dx + 1u) {
        let px = x0 + dx;
        if (px >= d.x) { break; }
        let bxw = px * ww / d.x;
        let bxp = px * p_third / d.x;
        for (var dy = 0u; dy < TILE_H; dy = dy + 1u) {
            let py = y0 + dy;
            if (py >= d.y) { break; }
            let c = textureLoad(view_img, vec2i(i32(px), i32(py)), 0).rgb;
            if (has_wp && bxw == wp_bxw && bxp == wp_bxp && same_rgb(c, wp_c)) {
                wp_n = wp_n + 1u;
            } else {
                if (has_wp) {
                    bump_wp_5(wp_c, wp_bxw, wp_bxp, wp_n, li);
                }
                wp_c = c;
                wp_bxw = bxw;
                wp_bxp = bxp;
                wp_n = 1u;
                has_wp = true;
            }
            if (has_vhc && same_rgb(c, vhc_c)) {
                vhc_n = vhc_n + 1u;
            } else {
                if (has_vhc) {
                    bump_vhc_5(vhc_c, vhc_n, li);
                }
                vhc_c = c;
                vhc_n = 1u;
                has_vhc = true;
            }
        }
    }
    if (has_wp) {
        bump_wp_5(wp_c, wp_bxw, wp_bxp, wp_n, li);
    }
    if (has_vhc) {
        bump_vhc_5(vhc_c, vhc_n, li);
    }
    flush_cache_5(li);
}

// Fused spatial pass: Waveform (`@group(0) bins`) + Parade (`@group(1) bins1`) in one read pass.
@compute @workgroup_size(16, 16, 1)
fn cs_spatial(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(local_invocation_index) li: u32,
) {
    init_cache(li);
    let d = textureDimensions(view_img);
    let x0 = id.x * TILE_W;
    let y0 = id.y * TILE_H;
    let ww = S.dims0.x;
    let p_third = S.dims0.z / 3u;
    var has_run = false;
    var run_c = vec3f(0.0);
    var run_bxw = 0u;
    var run_bxp = 0u;
    var run_n = 0u;
    for (var dx = 0u; dx < TILE_W; dx = dx + 1u) {
        let px = x0 + dx;
        if (px >= d.x) { break; }
        let bxw = px * ww / d.x;
        let bxp = px * p_third / d.x;
        for (var dy = 0u; dy < TILE_H; dy = dy + 1u) {
            let py = y0 + dy;
            if (py >= d.y) { break; }
            let c = textureLoad(view_img, vec2i(i32(px), i32(py)), 0).rgb;
            if (has_run && bxw == run_bxw && bxp == run_bxp && same_rgb(c, run_c)) {
                run_n = run_n + 1u;
            } else {
                if (has_run) {
                    bump_spatial_run(run_c, run_bxw, run_bxp, run_n, li);
                }
                run_c = c;
                run_bxw = bxw;
                run_bxp = bxp;
                run_n = 1u;
                has_run = true;
            }
        }
    }
    if (has_run) {
        bump_spatial_run(run_c, run_bxw, run_bxp, run_n, li);
    }
    flush_cache_2(li);
}

// Fused color-space pass: Vectorscope (`bins`) + Histogram (`bins1`) + CIE 1931 (`bins2`) in one pass.
@compute @workgroup_size(16, 16, 1)
fn cs_color(
    @builtin(global_invocation_id) id: vec3u,
    @builtin(local_invocation_index) li: u32,
) {
    init_cache(li);
    let d = textureDimensions(view_img);
    let x0 = id.x * TILE_W;
    let y0 = id.y * TILE_H;
    var has_run = false;
    var run_c = vec3f(0.0);
    var run_n = 0u;
    for (var dy = 0u; dy < TILE_H; dy = dy + 1u) {
        let py = y0 + dy;
        if (py >= d.y) { break; }
        for (var dx = 0u; dx < TILE_W; dx = dx + 1u) {
            let px = x0 + dx;
            if (px >= d.x) { break; }
            let c = textureLoad(view_img, vec2i(i32(px), i32(py)), 0).rgb;
            if (has_run && same_rgb(c, run_c)) {
                run_n = run_n + 1u;
            } else {
                if (has_run) {
                    bump_color_run(run_c, run_n, li);
                }
                run_c = c;
                run_n = 1u;
                has_run = true;
            }
        }
    }
    if (has_run) {
        bump_color_run(run_c, run_n, li);
    }
    flush_cache_3(li);
}
