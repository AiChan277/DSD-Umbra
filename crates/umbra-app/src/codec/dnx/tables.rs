//! Origin: storytold/craft-libs (commit f9bc79a98c309c908380f4b75015384ba6ccc324)
//!   crates/video/src/dnx/tables.rs
//!   Licence: MIT OR Apache-2.0.
//!
//! VC-3 compression-ID parameters, zig-zag scan, and two-level VLC lookup tables.

use std::sync::OnceLock;

use super::spec_tables::{
    AMP_E_1, AMP_E_4, AMP_E_7, AMP_E_10, AMP_E_13, AMP_E_16, DC_E_1, DC_E_4, DC_E_7, DC_E_10,
    DC_E_13, DC_E_16, RUN_E_1, RUN_E_4, RUN_E_7, RUN_E_10, RUN_E_13, RUN_E_16, W_D_1, W_D_2, W_D_3,
    W_D_4, W_D_5, W_D_6, W_D_7, W_D_8, W_D_9, W_D_10, W_D_11,
};

/// Bitstream coefficient index `r` -> raster position `v*8 + u`.
pub(crate) const ZIGZAG: [u8; 64] = {
    const GRID: [[u8; 8]; 8] = [
        [0, 1, 5, 6, 14, 15, 27, 28],
        [2, 4, 7, 13, 16, 26, 29, 42],
        [3, 8, 12, 17, 25, 30, 41, 43],
        [9, 11, 18, 24, 31, 40, 44, 53],
        [10, 19, 23, 32, 39, 45, 52, 54],
        [20, 22, 33, 38, 46, 51, 55, 60],
        [21, 34, 37, 47, 50, 56, 59, 61],
        [35, 36, 48, 49, 57, 58, 62, 63],
    ];
    let mut z = [0u8; 64];
    let mut v = 0;
    while v < 8 {
        let mut u = 0;
        while u < 8 {
            z[GRID[v][u] as usize] = (v * 8 + u) as u8;
            u += 1;
        }
        v += 1;
    }
    z
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Hd { width: u16, height: u16, interlaced: bool, depth: u8, frame_size: u32 },
    Ri { c0: u32 },
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CidInfo {
    pub cid: u32,
    pub kind: Kind,
    pub weights: &'static [[u8; 63]; 2],
    pub vlc: usize,
    pub p: u32,
}

const fn hd(cid: u32, kind: Kind, weights: &'static [[u8; 63]; 2], vlc: usize) -> CidInfo {
    let p = if cid == 1235 || cid == 1241 || cid == 1250 { 8 } else { 32 };
    CidInfo { cid, kind, weights, vlc, p }
}

const fn ri(cid: u32, c0: u32, weights: &'static [[u8; 63]; 2], vlc: usize) -> CidInfo {
    CidInfo { cid, kind: Kind::Ri { c0 }, weights, vlc, p: 32 }
}

pub(crate) const CIDS: [CidInfo; 20] = [
    hd(
        1235,
        Kind::Hd { width: 1920, height: 1080, interlaced: false, depth: 10, frame_size: 917_504 },
        &W_D_1,
        0,
    ),
    hd(
        1237,
        Kind::Hd { width: 1920, height: 1080, interlaced: false, depth: 8, frame_size: 606_208 },
        &W_D_2,
        1,
    ),
    hd(
        1238,
        Kind::Hd { width: 1920, height: 1080, interlaced: false, depth: 8, frame_size: 917_504 },
        &W_D_3,
        2,
    ),
    hd(
        1241,
        Kind::Hd { width: 1920, height: 1080, interlaced: true, depth: 10, frame_size: 917_504 },
        &W_D_4,
        0,
    ),
    hd(
        1242,
        Kind::Hd { width: 1920, height: 1080, interlaced: true, depth: 8, frame_size: 606_208 },
        &W_D_5,
        1,
    ),
    hd(
        1243,
        Kind::Hd { width: 1920, height: 1080, interlaced: true, depth: 8, frame_size: 917_504 },
        &W_D_6,
        2,
    ),
    hd(
        1244,
        Kind::Hd { width: 1440, height: 1080, interlaced: true, depth: 8, frame_size: 606_208 },
        &W_D_7,
        1,
    ),
    hd(
        1250,
        Kind::Hd { width: 1280, height: 720, interlaced: false, depth: 10, frame_size: 458_752 },
        &W_D_8,
        3,
    ),
    hd(
        1251,
        Kind::Hd { width: 1280, height: 720, interlaced: false, depth: 8, frame_size: 458_752 },
        &W_D_9,
        4,
    ),
    hd(
        1252,
        Kind::Hd { width: 1280, height: 720, interlaced: false, depth: 8, frame_size: 303_104 },
        &W_D_10,
        5,
    ),
    hd(
        1253,
        Kind::Hd { width: 1920, height: 1080, interlaced: false, depth: 8, frame_size: 188_416 },
        &W_D_2,
        1,
    ),
    hd(
        1256,
        Kind::Hd { width: 1920, height: 1080, interlaced: false, depth: 10, frame_size: 1_835_008 },
        &W_D_11,
        0,
    ),
    hd(
        1258,
        Kind::Hd { width: 960, height: 720, interlaced: false, depth: 8, frame_size: 212_992 },
        &W_D_10,
        5,
    ),
    hd(
        1259,
        Kind::Hd { width: 1440, height: 1080, interlaced: false, depth: 8, frame_size: 417_792 },
        &W_D_2,
        1,
    ),
    hd(
        1260,
        Kind::Hd { width: 1440, height: 1080, interlaced: true, depth: 8, frame_size: 417_792 },
        &W_D_7,
        1,
    ),
    ri(1270, 1_835_008, &W_D_11, 0),
    // DNxHR HQX shares the progressive 10-bit weights of CID 1235 (upstream mapped it to the
    // interlaced 1241 table, which mis-decodes HQX streams written by FFmpeg and other encoders).
    ri(1271, 917_504, &W_D_1, 0),
    ri(1272, 917_504, &W_D_3, 2),
    ri(1273, 606_208, &W_D_2, 1),
    ri(1274, 188_416, &W_D_2, 1),
];

pub(crate) fn cid_info(cid: u32) -> Option<&'static CidInfo> {
    CIDS.iter().find(|c| c.cid == cid)
}

#[must_use]
pub fn ri_frame_size(width: u32, height: u32, c0: u32, alpha: bool) -> u32 {
    let nw = u64::from(width.div_ceil(16));
    let ns = u64::from(height.div_ceil(16));
    let num = u64::from(c0) * nw * ns;
    let num_scaled = if alpha { num + num / 2 } else { num };
    let mut size = num_scaled / 8160;
    let rem = size % 4096;
    if rem >= 2048 {
        size += 4096 - rem;
    } else {
        size -= rem;
    }
    size.max(8192) as u32
}

pub(crate) struct Lut {
    pub primary: Vec<u32>,
    pub secondary: Vec<u32>,
    pub bits: u32,
}

pub(crate) const LINK: u32 = 1 << 31;

impl Lut {
    fn build(codes: &[(u32, u32, u32)], bits: u32) -> Lut {
        let max_len = codes.iter().map(|c| c.1).max().unwrap_or(1);
        let bits = bits.min(max_len);
        let mut primary = vec![0u32; 1 << bits];
        let mut sub_len = vec![0u32; 1 << bits];
        for &(code, len, _) in codes {
            if len > bits {
                let pre = (code >> (len - bits)) as usize;
                sub_len[pre] = sub_len[pre].max(len - bits);
            }
        }
        let mut secondary = Vec::new();
        for (pre, &slen) in sub_len.iter().enumerate() {
            if slen > 0 {
                let off = secondary.len() as u32;
                secondary.resize(secondary.len() + (1 << slen), 0);
                primary[pre] = LINK | (slen << 24) | off;
            }
        }
        for &(code, len, value) in codes {
            if len <= bits {
                let shift = bits - len;
                let base = (code << shift) as usize;
                for e in &mut primary[base..base + (1 << shift)] {
                    *e = (len << 16) | value;
                }
            } else {
                let pre = (code >> (len - bits)) as usize;
                let link = primary[pre];
                let sb = (link >> 24) & 0x7f;
                let off = (link & 0xff_ffff) as usize;
                let rest_len = len - bits;
                let rest = code & ((1 << rest_len) - 1);
                let shift = sb - rest_len;
                let base = off + ((rest << shift) as usize);
                for e in &mut secondary[base..base + (1 << shift)] {
                    *e = (len << 16) | value;
                }
            }
        }
        Lut { primary, secondary, bits }
    }
}

pub(crate) const AMP_FRUN: u32 = 1 << 8;
pub(crate) const AMP_FINDEX: u32 = 1 << 9;
pub(crate) const AMP_EOB: u32 = 1 << 10;

pub(crate) struct VlcSet {
    pub amp: Lut,
    pub run: Lut,
    pub dc: Lut,
    pub amp_code: [[[(u16, u8); 64]; 2]; 2],
    pub eob: (u16, u8),
    pub run_code: [(u16, u8); 63],
    pub dc_code: Vec<(u16, u8)>,
}

fn build_set(amp: &[(u16, u8, u8, u8, u8)], run: &[(u16, u8, u8); 62], dc: &[(u16, u8)]) -> VlcSet {
    let ac: Vec<(u32, u32, u32)> = amp
        .iter()
        .map(|&(c, l, a, fr, fi)| {
            let v = if a == 0 {
                AMP_EOB
            } else {
                u32::from(a) | (u32::from(fr) << 8) | (u32::from(fi) << 9)
            };
            (u32::from(c), u32::from(l), v)
        })
        .collect();
    let rc: Vec<(u32, u32, u32)> =
        run.iter().map(|&(c, l, r)| (u32::from(c), u32::from(l), u32::from(r))).collect();
    let dcc: Vec<(u32, u32, u32)> =
        dc.iter().enumerate().map(|(i, &(c, l))| (u32::from(c), u32::from(l), i as u32)).collect();
    let mut amp_code = [[[(0u16, 0u8); 64]; 2]; 2];
    let mut eob = (0, 0);
    for &(c, l, a, fr, fi) in amp {
        if a == 0 {
            eob = (c, l);
        } else {
            amp_code[fr as usize][fi as usize][a as usize - 1] = (c, l);
        }
    }
    let mut run_code = [(0u16, 0u8); 63];
    for &(c, l, r) in run {
        run_code[r as usize] = (c, l);
    }
    VlcSet {
        amp: Lut::build(&ac, 11),
        run: Lut::build(&rc, 10),
        dc: Lut::build(&dcc, 8),
        amp_code,
        eob,
        run_code,
        dc_code: dc.to_vec(),
    }
}

pub(crate) fn vlc(i: usize) -> &'static VlcSet {
    static SETS: [OnceLock<VlcSet>; 6] = [const { OnceLock::new() }; 6];
    SETS[i].get_or_init(|| match i {
        0 => build_set(&AMP_E_1, &RUN_E_1, &DC_E_1),
        1 => build_set(&AMP_E_4, &RUN_E_4, &DC_E_4),
        2 => build_set(&AMP_E_7, &RUN_E_7, &DC_E_7),
        3 => build_set(&AMP_E_10, &RUN_E_10, &DC_E_10),
        4 => build_set(&AMP_E_13, &RUN_E_13, &DC_E_13),
        _ => build_set(&AMP_E_16, &RUN_E_16, &DC_E_16),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ri_size_matches_examples() {
        assert_eq!(ri_frame_size(1920, 1080, 917_504, false), 917_504);
        assert_eq!(ri_frame_size(16, 16, 188_416, false), 8192);
        assert_eq!(ri_frame_size(640, 544, 188_416, true), 49_152);
    }

    #[test]
    fn luts_decode_every_code() {
        for i in 0..6 {
            let s = vlc(i);
            for f in 0..2 {
                for x in 0..2 {
                    for a in 0..64 {
                        let (c, l) = s.amp_code[f][x][a];
                        assert!(l > 0);
                        let v = lookup(&s.amp, u32::from(c), u32::from(l));
                        assert_eq!(v, (a as u32 + 1) | ((f as u32) << 8) | ((x as u32) << 9));
                    }
                }
            }
            assert_eq!(lookup(&s.amp, u32::from(s.eob.0), u32::from(s.eob.1)), AMP_EOB);
            for r in 1..63 {
                let (c, l) = s.run_code[r];
                assert_eq!(lookup(&s.run, u32::from(c), u32::from(l)), r as u32);
            }
        }
    }

    fn lookup(t: &Lut, code: u32, len: u32) -> u32 {
        let w = code << (32 - len);
        let e = t.primary[(w >> (32 - t.bits)) as usize];
        let e = if e & LINK != 0 {
            let sb = (e >> 24) & 0x7f;
            let off = (e & 0xff_ffff) as usize;
            t.secondary[off + ((w << t.bits) >> (32 - sb)) as usize]
        } else {
            e
        };
        assert_eq!(e >> 16, len);
        e & 0xffff
    }
}
