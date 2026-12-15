//! CPU twin of `shaders/compositing/blend_modes.wgsl`: the 29 composite modes of EMAD 4.6 in the
//! same f32 operation order (VG-EDT-002 compares the two).

type V3 = [f32; 3];

fn map3(f: impl Fn(usize) -> f32) -> V3 {
    [f(0), f(1), f(2)]
}

fn lum(c: V3, k: V3) -> f32 {
    c[0] * k[0] + c[1] * k[1] + c[2] * k[2]
}

fn clip_color(c: V3, k: V3) -> V3 {
    let l = lum(c, k);
    let n = c[0].min(c[1].min(c[2]));
    let x = c[0].max(c[1].max(c[2]));
    let mut o = c;
    if n < 0.0 {
        o = map3(|i| l + (o[i] - l) * l / (l - n).max(1e-6));
    }
    if x > 1.0 && l <= 1.0 {
        o = map3(|i| l + (o[i] - l) * (1.0 - l) / (x - l).max(1e-6));
    }
    o
}

fn set_lum(c: V3, l: f32, k: V3) -> V3 {
    let d = l - lum(c, k);
    clip_color(map3(|i| c[i] + d), k)
}

fn sat_of(c: V3) -> f32 {
    c[0].max(c[1].max(c[2])) - c[0].min(c[1].min(c[2]))
}

fn set_sat(c: V3, s: f32) -> V3 {
    let mx = c[0].max(c[1].max(c[2]));
    let mn = c[0].min(c[1].min(c[2]));
    if mx - mn <= 1e-6 {
        return [0.0; 3];
    }
    map3(|i| (c[i] - mn) * s / (mx - mn))
}

fn soft_light_ch(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        return b - (1.0 - 2.0 * s) * b * (1.0 - b);
    }
    let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.max(0.0).sqrt() };
    b + (2.0 * s - 1.0) * (d - b)
}

fn hard_light_ch(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        return b * 2.0 * s;
    }
    let t = 2.0 * s - 1.0;
    b + t - b * t
}

fn dodge(b: f32, s: f32) -> f32 {
    if b <= 0.0 {
        return 0.0;
    }
    if s >= 1.0 {
        return 1.0;
    }
    (b / (1.0 - s)).min(1.0)
}

fn burn(b: f32, s: f32) -> f32 {
    if b >= 1.0 {
        return 1.0;
    }
    if s <= 0.0 {
        return 0.0;
    }
    1.0 - ((1.0 - b) / s).min(1.0)
}

fn vivid_ch(b: f32, s: f32) -> f32 {
    if s <= 0.5 { burn(b, 2.0 * s) } else { dodge(b, 2.0 * s - 1.0) }
}

fn pin_ch(b: f32, s: f32) -> f32 {
    if s <= 0.5 { b.min(2.0 * s) } else { b.max(2.0 * s - 1.0) }
}

/// Modes defined on 0..1: evaluated on clamped inputs with the base's excess added back.
#[must_use]
pub const fn clamps(m: u32) -> bool {
    matches!(m, 5 | 6 | 7 | 9 | 11 | 12 | 17 | 18 | 21)
}

fn blend(m: u32, b: V3, s: V3, k: V3) -> V3 {
    let ch = |f: fn(f32, f32) -> f32| map3(|i| f(b[i], s[i]));
    match m {
        1 | 19 => map3(|i| b[i] + s[i]),
        2 => map3(|i| b[i] - s[i]),
        3 => map3(|i| (b[i] - s[i]).abs()),
        4 => map3(|i| b[i] * s[i]),
        5 => map3(|i| b[i] + s[i] - b[i] * s[i]),
        6 => map3(|i| hard_light_ch(s[i], b[i])),
        7 => ch(soft_light_ch),
        8 => ch(hard_light_ch),
        9 => ch(vivid_ch),
        10 => map3(|i| b[i] + 2.0 * s[i] - 1.0),
        11 => ch(pin_ch),
        12 => map3(|i| if b[i] + s[i] < 1.0 { 0.0 } else { 1.0 }),
        13 => map3(|i| b[i].min(s[i])),
        14 => map3(|i| b[i].max(s[i])),
        15 => {
            if lum(s, k) < lum(b, k) {
                s
            } else {
                b
            }
        }
        16 => {
            if lum(s, k) > lum(b, k) {
                s
            } else {
                b
            }
        }
        17 => ch(dodge),
        18 => ch(burn),
        20 => map3(|i| b[i] + s[i] - 1.0),
        21 => map3(|i| b[i] + s[i] - 2.0 * b[i] * s[i]),
        22 => map3(|i| b[i] / s[i].max(1e-6)),
        23 => set_lum(set_sat(s, sat_of(b)), lum(b, k), k),
        24 => set_lum(set_sat(b, sat_of(s)), lum(b, k), k),
        25 => set_lum(s, lum(b, k), k),
        26 => set_lum(b, lum(s, k), k),
        _ => s,
    }
}

fn blend_ex(m: u32, b: V3, s: V3, k: V3) -> V3 {
    if !clamps(m) {
        return blend(m, b, s, k);
    }
    let r = blend(m, b.map(|v| v.clamp(0.0, 1.0)), s.map(|v| v.clamp(0.0, 1.0)), k);
    map3(|i| r[i] + (b[i] - 1.0).max(0.0))
}

/// Composite premultiplied `fg` over premultiplied `bg` with mode id `m` (the declaration order
/// of `CompositeMode`) at `opacity`, luma weights `k`.
#[must_use]
pub fn composite(m: u32, bg: [f32; 4], fg: [f32; 4], opacity: f32, k: V3) -> [f32; 4] {
    let op = opacity.clamp(0.0, 1.0);
    if m == 27 {
        let mm = lum([fg[0], fg[1], fg[2]], k).clamp(0.0, 1.0);
        let f = 1.0 * (1.0 - op) + mm * op;
        return bg.map(|v| v * f);
    }
    if m == 28 {
        let f = 1.0 * (1.0 - op) + fg[3] * op;
        return bg.map(|v| v * f);
    }
    let fa = fg[3] * op;
    let b = map3(|i| bg[i] / bg[3].max(1e-6));
    let s = map3(|i| fg[i] / fg[3].max(1e-6));
    let bl = blend_ex(m, b, s, k);
    let mixed = map3(|i| (1.0 - bg[3]) * s[i] + bg[3] * bl[i]);
    let rgb = map3(|i| fa * mixed[i] + (1.0 - fa) * bg[i]);
    [rgb[0], rgb[1], rgb[2], fa + bg[3] * (1.0 - fa)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const K: V3 = [0.2126, 0.7152, 0.0722];

    #[test]
    fn documented_values_and_excess_pass_through() {
        let opaque = |v: f32| [v, v, v, 1.0];
        // Screen of 0.5 over 0.5 = 0.75; Multiply 0.25; Normal = foreground.
        assert!((composite(5, opaque(0.5), opaque(0.5), 1.0, K)[0] - 0.75).abs() < 1e-6);
        assert!((composite(4, opaque(0.5), opaque(0.5), 1.0, K)[0] - 0.25).abs() < 1e-6);
        assert!((composite(0, opaque(0.5), opaque(0.2), 1.0, K)[0] - 0.2).abs() < 1e-6);
        // Screen keeps a base highlight of 3.0: blend(1, 0.5) = 1, plus the excess 2.
        assert!((composite(5, opaque(3.0), opaque(0.5), 1.0, K)[0] - 3.0).abs() < 1e-6);
        // Luma matte: white keeps the base, black clears it.
        assert_eq!(composite(27, opaque(0.4), opaque(1.0), 1.0, K), opaque(0.4));
        assert_eq!(composite(27, opaque(0.4), opaque(0.0), 1.0, K), [0.0; 4]);
    }
}
