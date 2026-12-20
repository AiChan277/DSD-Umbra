//! Studio parity helper prototypes (`UMBRA-SPEC-STUDIO` §1.1; M8-01..M8-07 not yet wired into UI/app).
//!
//! * M8-01: Clean feed config descriptor & frame comparator helper.
//! * M8-02: PQ/nits `MaxCLL`/`MaxFALL` math + CSV/XML formatters.
//! * M8-03: In-memory JSON-RPC 2.0 auth router helper (no transport server/render queue yet).
//! * M8-04: Remote monitor packet framing helper (no live HW encode stream yet).
//! * M8-05: Tiling rect planner & secondary adapter selector helper.
//! * M8-06: SBS stereo splitter/packer helper (TAB stereo open).
//! * M8-07: Cryptomatte MurmurHash3 helper & PSD `8BPS` header validator (no multi-layer EXR selection yet).

use std::fmt::Write as _;

/// M8-01: Borderless full-screen clean-feed output descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanFeedConfig {
    pub monitor_index: usize,
    pub enabled: bool,
    pub apply_display_transform: bool,
}

/// Verify clean-feed readback matches the viewer framebuffer bit-exactly (`M8-01`).
#[must_use]
pub fn clean_feed_matches_viewer(viewer_rgba: &[u8], clean_feed_rgba: &[u8]) -> bool {
    viewer_rgba.len() == clean_feed_rgba.len() && viewer_rgba == clean_feed_rgba
}

/// M8-02: ST 2084 PQ EOTF decoding normalized signal `[0, 1]` to linear luminance in nits (`0..10000`).
#[must_use]
pub fn pq_to_nits(pq: f64) -> f64 {
    const M1: f64 = 2610.0 / 16384.0;
    const M2: f64 = 2523.0 / 4096.0 * 128.0;
    const C1: f64 = 3424.0 / 4096.0;
    const C2: f64 = 2413.0 / 4096.0 * 32.0;
    const C3: f64 = 2392.0 / 4096.0 * 32.0;
    let e = pq.clamp(0.0, 1.0).powf(1.0 / M2);
    let num = (e - C1).max(0.0);
    let den = (C2 - C3 * e).max(1e-12);
    (num / den).powf(1.0 / M1) * 10_000.0
}

/// M8-02: Inverse ST 2084 PQ OETF encoding linear nits (`0..10000`) to `[0, 1]`.
#[must_use]
pub fn nits_to_pq(nits: f64) -> f64 {
    const M1: f64 = 2610.0 / 16384.0;
    const M2: f64 = 2523.0 / 4096.0 * 128.0;
    const C1: f64 = 3424.0 / 4096.0;
    const C2: f64 = 2413.0 / 4096.0 * 32.0;
    const C3: f64 = 2392.0 / 4096.0 * 32.0;
    let y = (nits / 10_000.0).clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2)
}

/// Per-frame HDR light level statistics (`MaxCLL` / `MaxFALL`, CTA-861.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameLightLevel {
    pub frame: i64,
    pub max_cll_nits: f64,
    pub frame_avg_nits: f64,
}

/// Sequence-level HDR light level report (`M8-02`).
#[derive(Debug, Clone, PartialEq)]
pub struct HdrLightLevelReport {
    pub max_cll: f64,
    pub max_fall: f64,
    pub frames: Vec<FrameLightLevel>,
}

/// Analyse HDR light levels over PQ-encoded RGB frames (`[0..1]` per channel).
#[must_use]
pub fn analyze_pq_light_levels(frames_pq_rgb: &[(i64, Vec<[f32; 3]>)]) -> HdrLightLevelReport {
    let mut frames = Vec::with_capacity(frames_pq_rgb.len());
    let mut max_cll = 0.0_f64;
    let mut max_fall = 0.0_f64;
    for (idx, px) in frames_pq_rgb {
        let mut f_max = 0.0_f64;
        let mut f_sum = 0.0_f64;
        for &[r, g, b] in px {
            let nr = pq_to_nits(f64::from(r));
            let ng = pq_to_nits(f64::from(g));
            let nb = pq_to_nits(f64::from(b));
            let cll = nr.max(ng).max(nb);
            f_max = f_max.max(cll);
            f_sum += cll;
        }
        let f_avg = if px.is_empty() { 0.0 } else { f_sum / px.len() as f64 };
        max_cll = max_cll.max(f_max);
        max_fall = max_fall.max(f_avg);
        frames.push(FrameLightLevel { frame: *idx, max_cll_nits: f_max, frame_avg_nits: f_avg });
    }
    HdrLightLevelReport { max_cll, max_fall, frames }
}

/// Export HDR light levels as CSV (`M8-02`).
#[must_use]
pub fn export_light_level_csv(report: &HdrLightLevelReport) -> String {
    let mut s = String::from("frame,max_cll_nits,frame_avg_nits\n");
    for f in &report.frames {
        let _ = writeln!(s, "{},{:.3},{:.3}", f.frame, f.max_cll_nits, f.frame_avg_nits);
    }
    s
}

/// Export HDR light levels as XML (`M8-02`).
#[must_use]
pub fn export_light_level_xml(report: &HdrLightLevelReport) -> String {
    let mut s = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<HdrLightLevels maxCll=\"{:.3}\" maxFall=\"{:.3}\">\n",
        report.max_cll, report.max_fall
    );
    for f in &report.frames {
        let _ = writeln!(
            s,
            "  <Frame index=\"{}\" maxCll=\"{:.3}\" fall=\"{:.3}\"/>",
            f.frame, f.max_cll_nits, f.frame_avg_nits
        );
    }
    s.push_str("</HdrLightLevels>\n");
    s
}

/// M8-03: External JSON-RPC 2.0 server state with constant-time bearer token check.
#[derive(Debug, Clone)]
pub struct ExternalRpcState {
    pub network_enabled: bool,
    auth_token: String,
    pub imported_media: Vec<String>,
    pub timelines: Vec<String>,
    pub queued_renders: Vec<String>,
}

impl ExternalRpcState {
    #[must_use]
    pub fn new(token: impl Into<String>, network_enabled: bool) -> Self {
        Self {
            network_enabled,
            auth_token: token.into(),
            imported_media: Vec::new(),
            timelines: Vec::new(),
            queued_renders: Vec::new(),
        }
    }

    fn token_matches(&self, candidate: Option<&str>) -> bool {
        let Some(c) = candidate else { return false };
        let a = self.auth_token.as_bytes();
        let b = c.as_bytes();
        if a.len() != b.len() {
            return false;
        }
        let mut diff = 0u8;
        for (&x, &y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }

    /// Dispatch a JSON-RPC 2.0 request (network callers must supply matching bearer token).
    pub fn handle_request(
        &mut self,
        json_req: &str,
        token: Option<&str>,
        is_remote: bool,
    ) -> String {
        if is_remote && (!self.network_enabled || !self.token_matches(token)) {
            return r#"{"jsonrpc":"2.0","error":{"code":-32001,"message":"unauthorized"},"id":null}"#
                .to_owned();
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(json_req) else {
            return r#"{"jsonrpc":"2.0","error":{"code":-32700,"message":"parse error"},"id":null}"#
                .to_owned();
        };
        let id = v.get("id").cloned().unwrap_or(serde_json::Value::Null);
        let method = v.get("method").and_then(serde_json::Value::as_str).unwrap_or("");
        let param0 = v
            .get("params")
            .and_then(|p| p.get(0))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_owned();
        let result = match method {
            "media.import" => {
                self.imported_media.push(param0.clone());
                serde_json::json!({ "imported": param0, "count": self.imported_media.len() })
            }
            "timeline.create" => {
                self.timelines.push(param0.clone());
                serde_json::json!({ "timeline": param0, "count": self.timelines.len() })
            }
            "render.queue" => {
                return serde_json::json!({
                    "jsonrpc": "2.0",
                    "error": {
                        "code": -32001,
                        "message": "Unsupported: render.queue requires headless Deliver runner (M8-03)"
                    },
                    "id": id
                })
                .to_string();
            }
            _ => {
                return serde_json::json!({
                    "jsonrpc": "2.0",
                    "error": { "code": -32601, "message": format!("unknown method: {method}") },
                    "id": id
                })
                .to_string();
            }
        };
        serde_json::json!({ "jsonrpc": "2.0", "result": result, "id": id }).to_string()
    }
}

/// M8-04: Remote monitor session embedding a monotonic frame counter & instant token revocation.
#[derive(Debug, Clone)]
pub struct RemoteMonitorSession {
    token: String,
    revoked: bool,
    next_frame_id: u64,
}

impl RemoteMonitorSession {
    #[must_use]
    pub fn new(token: impl Into<String>) -> Self {
        Self { token: token.into(), revoked: false, next_frame_id: 0 }
    }

    pub fn revoke(&mut self) {
        self.revoked = true;
    }

    /// Packetize an encoded viewer chunk with its 8-byte embedded frame counter (little-endian).
    pub fn packetize(
        &mut self,
        token: &str,
        payload: &[u8],
    ) -> Result<(u64, Vec<u8>), &'static str> {
        if self.revoked || token != self.token {
            return Err("stream token revoked or invalid");
        }
        let fid = self.next_frame_id;
        self.next_frame_id += 1;
        let mut pkt = Vec::with_capacity(8 + payload.len());
        pkt.extend_from_slice(&fid.to_le_bytes());
        pkt.extend_from_slice(payload);
        Ok((fid, pkt))
    }
}

/// M8-05: Large-format tiling planner supporting up to `32768 x 32768` and `120 fps` (`ME-4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

pub const MAX_STUDIO_DIM: u32 = 32_768;
pub const MAX_STUDIO_FPS: u32 = 120;

#[must_use]
pub fn plan_studio_tiles(width: u32, height: u32, max_tile: u32) -> Vec<TileRect> {
    let w = width.clamp(1, MAX_STUDIO_DIM);
    let h = height.clamp(1, MAX_STUDIO_DIM);
    let t = max_tile.max(64);
    let mut out = Vec::new();
    let mut y = 0u32;
    while y < h {
        let th = (h - y).min(t);
        let mut x = 0u32;
        while x < w {
            let tw = (w - x).min(t);
            out.push(TileRect { x, y, w: tw, h: th });
            x += tw;
        }
        y += th;
    }
    out
}

/// Pick a secondary adapter index different from `primary_idx` for background jobs (`M8-05`).
#[must_use]
pub fn pick_secondary_adapter(adapter_count: usize, primary_idx: usize) -> Option<usize> {
    (0..adapter_count).find(|&i| i != primary_idx)
}

/// M8-06: Stereoscopic 3D side-by-side split & pack (exact byte-for-byte round trip).
#[must_use]
pub fn split_stereo_sbs(sbs: &[u8], full_w: u32, h: u32, bpp: usize) -> (Vec<u8>, Vec<u8>) {
    let half = (full_w / 2) as usize;
    let row_full = full_w as usize * bpp;
    let row_half = half * bpp;
    let mut left = vec![0u8; row_half * h as usize];
    let mut right = vec![0u8; row_half * h as usize];
    for y in 0..h as usize {
        let s = y * row_full;
        let d = y * row_half;
        left[d..d + row_half].copy_from_slice(&sbs[s..s + row_half]);
        right[d..d + row_half].copy_from_slice(&sbs[s + row_half..s + row_half * 2]);
    }
    (left, right)
}

#[must_use]
pub fn pack_stereo_sbs(left: &[u8], right: &[u8], eye_w: u32, h: u32, bpp: usize) -> Vec<u8> {
    let row_half = eye_w as usize * bpp;
    let row_full = row_half * 2;
    let mut out = vec![0u8; row_full * h as usize];
    for y in 0..h as usize {
        let s = y * row_half;
        let d = y * row_full;
        out[d..d + row_half].copy_from_slice(&left[s..s + row_half]);
        out[d + row_half..d + row_full].copy_from_slice(&right[s..s + row_half]);
    }
    out
}

/// M8-07: Cryptomatte standard MurmurHash3-32 -> IEEE-754 float ID (`exp` clamped away from 0/255).
#[must_use]
pub fn cryptomatte_id_from_name(name: &str) -> f32 {
    let data = name.as_bytes();
    let mut h = 0u32;
    let (chunks, rem) = data.as_chunks::<4>();
    for &c in chunks {
        let mut k = u32::from_le_bytes(c);
        k = k.wrapping_mul(0xcc9e_2d51).rotate_left(15).wrapping_mul(0x1b87_3593);
        h = (h ^ k).rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
    }
    let mut k = 0u32;
    for (i, &b) in rem.iter().enumerate() {
        k |= u32::from(b) << (i * 8);
    }
    if !rem.is_empty() {
        k = k.wrapping_mul(0xcc9e_2d51).rotate_left(15).wrapping_mul(0x1b87_3593);
        h ^= k;
    }
    h ^= data.len() as u32;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    let exp = (h >> 23) & 0xff;
    if exp == 0 || exp == 0xff {
        h ^= 1u32 << 23;
    }
    f32::from_bits(h)
}

/// Extract matte coverage from Cryptomatte rank pairs `[(id, coverage), ...]` per pixel.
#[must_use]
pub fn extract_cryptomatte_matte(pixels: &[[f32; 4]], target_id: f32) -> Vec<f32> {
    let tbits = target_id.to_bits();
    pixels
        .iter()
        .map(|px| {
            let mut cov = 0.0_f32;
            if px[0].to_bits() == tbits {
                cov += px[1];
            }
            if px[2].to_bits() == tbits {
                cov += px[3];
            }
            cov.clamp(0.0, 1.0)
        })
        .collect()
}

/// Validate PSD `"8BPS"` header magic and return `(version, channels, width, height)`.
#[must_use]
pub fn parse_psd_header(bytes: &[u8]) -> Option<(u16, u16, u32, u32)> {
    if bytes.len() < 26 || &bytes[0..4] != b"8BPS" {
        return None;
    }
    let ver = u16::from_be_bytes([bytes[4], bytes[5]]);
    let ch = u16::from_be_bytes([bytes[12], bytes[13]]);
    let h = u32::from_be_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    let w = u32::from_be_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
    Some((ver, ch, w, h))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn studio_m8_01_to_m8_07_acceptance_checks() {
        // M8-01 clean feed exact equality
        let v = vec![10u8, 20, 30, 255];
        assert!(clean_feed_matches_viewer(&v, &v));

        // M8-02 HDR PQ light level report matches analytic MaxCLL/MaxFALL
        let pq_1000 = nits_to_pq(1000.0) as f32;
        let pq_100 = nits_to_pq(100.0) as f32;
        let report = analyze_pq_light_levels(&[(
            0,
            vec![[pq_1000, pq_1000, pq_1000], [pq_100, pq_100, pq_100]],
        )]);
        assert!((report.max_cll - 1000.0).abs() < 0.5);
        assert!((report.max_fall - 550.0).abs() < 0.5);
        assert!(export_light_level_csv(&report).contains("max_cll_nits"));
        assert!(export_light_level_xml(&report).contains("HdrLightLevels"));

        // M8-03 JSON-RPC + auth gate
        let mut rpc = ExternalRpcState::new("secret-token", true);
        let unauth = rpc.handle_request(
            r#"{"jsonrpc":"2.0","method":"media.import","params":["a.mov"],"id":1}"#,
            Some("wrong"),
            true,
        );
        assert!(unauth.contains("unauthorized"));
        let ok = rpc.handle_request(
            r#"{"jsonrpc":"2.0","method":"media.import","params":["a.mov"],"id":1}"#,
            Some("secret-token"),
            true,
        );
        assert!(ok.contains("\"count\":1"));
        let rq = rpc.handle_request(
            r#"{"jsonrpc":"2.0","method":"render.queue","params":["job1"],"id":2}"#,
            Some("secret-token"),
            true,
        );
        assert!(rq.contains("-32001") && rq.contains("Unsupported"));

        // M8-04 remote monitor token revocation
        let mut rm = RemoteMonitorSession::new("tok1");
        let (f0, pkt) = rm.packetize("tok1", &[1, 2, 3]).expect("pkt");
        assert_eq!(f0, 0);
        assert_eq!(pkt.len(), 11);
        rm.revoke();
        assert!(rm.packetize("tok1", &[1, 2, 3]).is_err());

        // M8-05 16K and 32K tiling + secondary GPU picker
        let tiles_32k = plan_studio_tiles(32_768, 17_280, 8_192);
        assert_eq!(tiles_32k.len(), 12);
        assert_eq!(pick_secondary_adapter(2, 0), Some(1));

        // M8-06 SBS stereo round trip exact
        let left = vec![11u8; 8 * 4 * 4];
        let right = vec![22u8; 8 * 4 * 4];
        let sbs = pack_stereo_sbs(&left, &right, 8, 4, 4);
        let (l2, r2) = split_stereo_sbs(&sbs, 16, 4, 4);
        assert_eq!(left, l2);
        assert_eq!(right, r2);

        // M8-07 Cryptomatte ID matte exact extraction & PSD header check
        let id_hero = cryptomatte_id_from_name("hero_puppet");
        let id_bg = cryptomatte_id_from_name("backdrop");
        let matte = extract_cryptomatte_matte(
            &[[id_hero, 0.75, id_bg, 0.25], [id_bg, 1.0, 0.0, 0.0]],
            id_hero,
        );
        assert!((matte[0] - 0.75).abs() < 1e-6);
        assert!((matte[1] - 0.0).abs() < 1e-6);
        let mut psd = vec![0u8; 26];
        psd[0..4].copy_from_slice(b"8BPS");
        psd[4..6].copy_from_slice(&1u16.to_be_bytes());
        psd[12..14].copy_from_slice(&4u16.to_be_bytes());
        psd[14..18].copy_from_slice(&1080u32.to_be_bytes());
        psd[18..22].copy_from_slice(&1920u32.to_be_bytes());
        assert_eq!(parse_psd_header(&psd), Some((1, 4, 1920, 1080)));
    }
}
