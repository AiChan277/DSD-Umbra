//! Deliver page hardware encoder settings and capability gating (`EMAD §6.2, §6.3, §7.5, §7.6`,
//! `M2-11`).
//!
//! `umbra-ui` stays decoupled from `umbra-ffi`: `umbra-app` pushes the probed adapter report
//! snapshot as [`DeliverAdapterProbeSnapshot`] and translates [`DeliverRenderSettings`] back into
//! `umbra_ffi::EncodeJobSpec`.

use dear_imgui_rs::{ItemHoveredFlags, StyleColor, Ui};

use crate::theme::{ScaledMetrics, Theme};

/// Output container formats exposed on the Deliver page (`EMAD §6.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeliverContainer {
    Mp4,
    #[default]
    Mov,
    Mkv,
    Mxf,
}

impl DeliverContainer {
    pub const ALL: [Self; 4] = [Self::Mp4, Self::Mov, Self::Mkv, Self::Mxf];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mov => "QuickTime MOV",
            Self::Mkv => "Matroska MKV",
            Self::Mxf => "MXF OP1a",
        }
    }
}

/// Output video codecs exposed on the Deliver page (`EMAD §6.3, §7.6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeliverVideoCodec {
    H264,
    Hevc,
    Av1,
    Vp9,
    #[default]
    ProRes,
    Dnxhr,
    Ffv1,
}

impl DeliverVideoCodec {
    pub const ALL: [Self; 7] =
        [Self::H264, Self::Hevc, Self::Av1, Self::Vp9, Self::ProRes, Self::Dnxhr, Self::Ffv1];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::Hevc => "HEVC (H.265)",
            Self::Av1 => "AV1",
            Self::Vp9 => "VP9",
            Self::ProRes => "Apple ProRes",
            Self::Dnxhr => "DNxHR",
            Self::Ffv1 => "FFV1",
        }
    }
}

/// Rate control selector (`EMAD §7.5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeliverRateControl {
    #[default]
    ConstantQuality,
    Vbr,
    Cbr,
}

impl DeliverRateControl {
    pub const ALL: [Self; 3] = [Self::ConstantQuality, Self::Vbr, Self::Cbr];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ConstantQuality => "Constant Quality",
            Self::Vbr => "VBR",
            Self::Cbr => "CBR",
        }
    }
}

/// Chroma subsampling selector (`EMAD §7.5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeliverChroma {
    #[default]
    Chroma420,
    Chroma422,
    Chroma444,
}

impl DeliverChroma {
    pub const ALL: [Self; 3] = [Self::Chroma420, Self::Chroma422, Self::Chroma444];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Chroma420 => "4:2:0",
            Self::Chroma422 => "4:2:2",
            Self::Chroma444 => "4:4:4",
        }
    }
}

/// Probed codec capability row mirrored from `M2-10` JSON reports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeliverProbedCodecRow {
    pub codec_key: String,
    pub codec: String,
    pub profile: String,
    pub bit_depth: u8,
    pub chroma: String,
    pub encode_supported: bool,
    pub encode_backend: String,
    pub encode_max_width: u32,
    pub encode_max_height: u32,
    pub session_limit: u32,
    pub session_limit_open_ended: bool,
}

/// Active GPU adapter hardware codec snapshot pushed into `UiShellState`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeliverAdapterProbeSnapshot {
    pub adapter_name: String,
    pub vendor_id: u32,
    pub backend: String,
    pub is_warp: bool,
    pub entries: Vec<DeliverProbedCodecRow>,
}

impl DeliverAdapterProbeSnapshot {
    fn row(&self, key: &str) -> Option<&DeliverProbedCodecRow> {
        self.entries.iter().find(|e| e.codec_key == key)
    }

    fn row_enc(&self, key: &str) -> bool {
        self.row(key).is_some_and(|e| e.encode_supported)
    }
}

/// Container compatibility rule (`EMAD §6.3`).
#[must_use]
pub const fn container_allows_codec(c: DeliverContainer, v: DeliverVideoCodec) -> bool {
    match c {
        DeliverContainer::Mp4 => {
            matches!(v, DeliverVideoCodec::H264 | DeliverVideoCodec::Hevc | DeliverVideoCodec::Av1)
        }
        DeliverContainer::Mov => matches!(
            v,
            DeliverVideoCodec::ProRes
                | DeliverVideoCodec::Dnxhr
                | DeliverVideoCodec::H264
                | DeliverVideoCodec::Hevc
        ),
        DeliverContainer::Mkv => matches!(
            v,
            DeliverVideoCodec::H264
                | DeliverVideoCodec::Hevc
                | DeliverVideoCodec::Av1
                | DeliverVideoCodec::Vp9
                | DeliverVideoCodec::Ffv1
        ),
        DeliverContainer::Mxf => matches!(v, DeliverVideoCodec::Dnxhr),
    }
}

/// Resolved capability mask driving UI disabling & sanitization for a `(container, codec)` pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliverCodecCapabilities {
    pub container_compatible: bool,
    pub encode_supported: bool,
    pub hardware_backed: bool,
    pub encoder_label: String,
    pub disabled_reason: Option<String>,
    pub supports_rate_control: bool,
    pub supports_8bit: bool,
    pub supports_10bit: bool,
    pub supports_420: bool,
    pub supports_422: bool,
    pub supports_444: bool,
    pub supports_422_10bit: bool,
    pub supports_444_10bit: bool,
    pub supports_b_frames: bool,
    pub max_b_frames: u8,
    pub supports_look_ahead: bool,
    pub supports_hdr10_sei: bool,
    pub supports_split_encode: bool,
    pub session_limit: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub profiles: Vec<&'static str>,
    pub levels: Vec<&'static str>,
    pub preset_labels: [&'static str; 7],
}

fn default_preset_labels(backend: &str) -> [&'static str; 7] {
    if backend.ends_with("_nvenc") {
        ["1 (P1 Fastest)", "2 (P2)", "3 (P3)", "4 (P4)", "5 (P5)", "6 (P6 High)", "7 (P7 Best)"]
    } else if backend.ends_with("_qsv") {
        [
            "1 (veryfast)",
            "2 (faster)",
            "3 (fast)",
            "4 (medium)",
            "5 (slow)",
            "6 (slower High)",
            "7 (veryslow)",
        ]
    } else if backend.ends_with("_amf") {
        [
            "1 (Speed)",
            "2 (Speed+)",
            "3 (Balanced-)",
            "4 (Balanced)",
            "5 (Balanced+)",
            "6 (Quality)",
            "7 (High Quality)",
        ]
    } else {
        ["1 (Fastest)", "2 (Faster)", "3 (Fast)", "4 (Medium)", "5 (Slow)", "6 (High)", "7 (Best)"]
    }
}

impl DeliverCodecCapabilities {
    /// Compute Deliver capabilities for `(container, codec)` from the probed adapter matrix.
    #[must_use]
    pub fn from_probe(
        snapshot: &DeliverAdapterProbeSnapshot,
        container: DeliverContainer,
        codec: DeliverVideoCodec,
    ) -> Self {
        let container_ok = container_allows_codec(container, codec);
        let has_probe = !snapshot.entries.is_empty();

        match codec {
            DeliverVideoCodec::H264 => {
                let r8 = snapshot.row("h264_high_8_420");
                let r10 = snapshot.row("h264_high10_422");
                let hw_ok = r8.is_some_and(|r| r.encode_supported);
                let backend = r8
                    .filter(|r| r.encode_supported)
                    .map_or_else(|| "libopenh264 (SW)".to_owned(), |r| r.encode_backend.clone());
                let is_nvenc = backend.ends_with("_nvenc");
                let is_qsv = backend.ends_with("_qsv");
                let supports_10_422 = r10.is_some_and(|r| r.encode_supported);
                let mut profiles = vec!["baseline", "main", "high"];
                if supports_10_422 {
                    profiles.push("high10");
                    profiles.push("high422");
                    profiles.push("high444p");
                }
                let sess = r8.map_or(0, |r| r.session_limit);
                Self {
                    container_compatible: container_ok,
                    encode_supported: container_ok,
                    hardware_backed: hw_ok,
                    encoder_label: backend.clone(),
                    disabled_reason: (!container_ok).then(|| {
                        format!("H.264 is unsupported in {} container", container.label())
                    }),
                    supports_rate_control: true,
                    supports_8bit: true,
                    supports_10bit: supports_10_422,
                    supports_420: true,
                    supports_422: supports_10_422,
                    supports_444: is_nvenc && supports_10_422,
                    supports_422_10bit: supports_10_422,
                    supports_444_10bit: is_nvenc && supports_10_422,
                    supports_b_frames: hw_ok,
                    max_b_frames: if hw_ok { 4 } else { 0 },
                    supports_look_ahead: is_nvenc || is_qsv,
                    supports_hdr10_sei: false,
                    supports_split_encode: hw_ok && sess >= 2,
                    session_limit: sess,
                    max_width: r8.map_or(4096, |r| r.encode_max_width.max(1920)),
                    max_height: r8.map_or(4096, |r| r.encode_max_height.max(1080)),
                    profiles,
                    levels: vec!["auto", "4.0", "4.1", "4.2", "5.0", "5.1", "5.2"],
                    preset_labels: default_preset_labels(&backend),
                }
            }
            DeliverVideoCodec::Hevc => {
                let r8 = snapshot.row("hevc_main_8_420");
                let r10 = snapshot.row("hevc_main10_420");
                let hw_ok = r8.is_some_and(|r| r.encode_supported)
                    || r10.is_some_and(|r| r.encode_supported);
                let backend = r8
                    .or(r10)
                    .filter(|r| r.encode_supported)
                    .map_or_else(|| "none".to_owned(), |r| r.encode_backend.clone());
                let is_nvenc = backend.ends_with("_nvenc");
                let is_qsv = backend.ends_with("_qsv");
                let s8 = has_probe && r8.is_some_and(|r| r.encode_supported);
                let s10 = has_probe && r10.is_some_and(|r| r.encode_supported);
                let s422 = snapshot.row_enc("hevc_rext_422_10");
                let s444_8 = snapshot.row_enc("hevc_rext_444_8");
                let s444_10 = snapshot.row_enc("hevc_rext_444_10");
                let mut profiles = Vec::new();
                if s8 {
                    profiles.push("main");
                }
                if s10 {
                    profiles.push("main10");
                }
                if s422 || s444_8 || s444_10 {
                    profiles.push("rext");
                }
                if profiles.is_empty() {
                    profiles.push("main");
                }
                let sess = r8.or(r10).map_or(0, |r| r.session_limit);
                let reason = if !container_ok {
                    Some(format!("HEVC is unsupported in {} container", container.label()))
                } else if !hw_ok {
                    Some(
                        "HEVC requires a probed hardware encoder (no software fallback in v1)"
                            .to_owned(),
                    )
                } else {
                    None
                };
                Self {
                    container_compatible: container_ok,
                    encode_supported: container_ok && hw_ok,
                    hardware_backed: hw_ok,
                    encoder_label: backend.clone(),
                    disabled_reason: reason,
                    supports_rate_control: true,
                    supports_8bit: s8,
                    supports_10bit: s10,
                    supports_420: s8 || s10,
                    supports_422: s422,
                    supports_444: s444_8 || s444_10,
                    supports_422_10bit: s422,
                    supports_444_10bit: s444_10,
                    supports_b_frames: hw_ok,
                    max_b_frames: if hw_ok { 4 } else { 0 },
                    supports_look_ahead: is_nvenc || is_qsv,
                    supports_hdr10_sei: s10,
                    supports_split_encode: hw_ok && sess >= 2,
                    session_limit: sess,
                    max_width: r8.or(r10).map_or(8192, |r| r.encode_max_width.max(3840)),
                    max_height: r8.or(r10).map_or(8192, |r| r.encode_max_height.max(2160)),
                    profiles,
                    levels: vec!["auto", "4.1", "5.0", "5.1", "5.2", "6.0", "6.1"],
                    preset_labels: default_preset_labels(&backend),
                }
            }
            DeliverVideoCodec::Av1 => {
                let r8 = snapshot.row("av1_main_8_420");
                let r10 = snapshot.row("av1_main_10_420");
                let hw_ok = r8.is_some_and(|r| r.encode_supported)
                    || r10.is_some_and(|r| r.encode_supported);
                let backend = r8
                    .filter(|r| r.encode_supported)
                    .map_or_else(|| "libsvtav1 (SW)".to_owned(), |r| r.encode_backend.clone());
                let is_nvenc = backend.ends_with("_nvenc");
                let is_qsv = backend.ends_with("_qsv");
                let s10 = if hw_ok { r10.is_some_and(|r| r.encode_supported) } else { true };
                let sess = r8.map_or(0, |r| r.session_limit);
                Self {
                    container_compatible: container_ok,
                    encode_supported: container_ok,
                    hardware_backed: hw_ok,
                    encoder_label: backend.clone(),
                    disabled_reason: (!container_ok)
                        .then(|| format!("AV1 is unsupported in {} container", container.label())),
                    supports_rate_control: true,
                    supports_8bit: true,
                    supports_10bit: s10,
                    supports_420: true,
                    supports_422: false,
                    supports_444: false,
                    supports_422_10bit: false,
                    supports_444_10bit: false,
                    supports_b_frames: is_nvenc || is_qsv,
                    max_b_frames: if is_nvenc || is_qsv { 3 } else { 0 },
                    supports_look_ahead: is_nvenc || is_qsv,
                    supports_hdr10_sei: s10,
                    supports_split_encode: hw_ok && sess >= 2,
                    session_limit: sess,
                    max_width: r8.map_or(8192, |r| r.encode_max_width.max(3840)),
                    max_height: r8.map_or(8192, |r| r.encode_max_height.max(2160)),
                    profiles: vec!["main"],
                    levels: vec!["auto", "4.1", "5.1", "5.3", "6.0"],
                    preset_labels: default_preset_labels(&backend),
                }
            }
            DeliverVideoCodec::Vp9 => {
                let r8 = snapshot.row("vp9_profile0_8_420");
                let r10 = snapshot.row("vp9_profile2_10_420");
                let hw_ok = r8.is_some_and(|r| r.encode_supported)
                    || r10.is_some_and(|r| r.encode_supported);
                let backend = r8
                    .filter(|r| r.encode_supported)
                    .map_or_else(|| "libvpx-vp9 (SW)".to_owned(), |r| r.encode_backend.clone());
                let s10 = hw_ok && r10.is_some_and(|r| r.encode_supported);
                let sess = r8.map_or(0, |r| r.session_limit);
                let mut profiles = vec!["profile0"];
                if s10 {
                    profiles.push("profile2");
                }
                Self {
                    container_compatible: container_ok,
                    encode_supported: container_ok,
                    hardware_backed: hw_ok,
                    encoder_label: backend.clone(),
                    disabled_reason: (!container_ok)
                        .then(|| format!("VP9 is unsupported in {} container", container.label())),
                    supports_rate_control: true,
                    supports_8bit: true,
                    supports_10bit: s10,
                    supports_420: true,
                    supports_422: false,
                    supports_444: false,
                    supports_422_10bit: false,
                    supports_444_10bit: false,
                    supports_b_frames: false,
                    max_b_frames: 0,
                    supports_look_ahead: false,
                    supports_hdr10_sei: false,
                    supports_split_encode: hw_ok && sess >= 2,
                    session_limit: sess,
                    max_width: r8.map_or(4096, |r| r.encode_max_width.max(1920)),
                    max_height: r8.map_or(4096, |r| r.encode_max_height.max(1080)),
                    profiles,
                    levels: vec!["auto"],
                    preset_labels: default_preset_labels(&backend),
                }
            }
            DeliverVideoCodec::ProRes => Self {
                container_compatible: container_ok,
                encode_supported: container_ok,
                hardware_backed: snapshot.row_enc("prores"),
                encoder_label: if snapshot.row_enc("prores") {
                    "prores_ks_vulkan / prores_ks".to_owned()
                } else {
                    "prores_ks (SW)".to_owned()
                },
                disabled_reason: (!container_ok)
                    .then(|| format!("ProRes requires MOV container (not {})", container.label())),
                supports_rate_control: false,
                supports_8bit: false,
                supports_10bit: true,
                supports_420: false,
                supports_422: true,
                supports_444: true,
                supports_422_10bit: true,
                supports_444_10bit: true,
                supports_b_frames: false,
                max_b_frames: 0,
                supports_look_ahead: false,
                supports_hdr10_sei: false,
                supports_split_encode: false,
                session_limit: 0,
                max_width: 8192,
                max_height: 8192,
                profiles: vec!["proxy", "lt", "standard", "hq", "4444", "4444xq"],
                levels: vec!["auto"],
                preset_labels: default_preset_labels("prores"),
            },
            DeliverVideoCodec::Dnxhr => Self {
                container_compatible: container_ok,
                encode_supported: container_ok,
                hardware_backed: false,
                encoder_label: "dnxhd (SW)".to_owned(),
                disabled_reason: (!container_ok).then(|| {
                    format!("DNxHR requires MOV or MXF container (not {})", container.label())
                }),
                supports_rate_control: false,
                supports_8bit: true,
                supports_10bit: true,
                supports_420: false,
                supports_422: true,
                supports_444: true,
                supports_422_10bit: true,
                supports_444_10bit: true,
                supports_b_frames: false,
                max_b_frames: 0,
                supports_look_ahead: false,
                supports_hdr10_sei: false,
                supports_split_encode: false,
                session_limit: 0,
                max_width: 8192,
                max_height: 8192,
                profiles: vec!["dnxhr_lb", "dnxhr_sq", "dnxhr_hq", "dnxhr_hqx", "dnxhr_444"],
                levels: vec!["auto"],
                preset_labels: default_preset_labels("dnxhr"),
            },
            DeliverVideoCodec::Ffv1 => Self {
                container_compatible: container_ok,
                encode_supported: container_ok,
                hardware_backed: false,
                encoder_label: "ffv1 (Lossless)".to_owned(),
                disabled_reason: (!container_ok)
                    .then(|| format!("FFV1 requires MKV container (not {})", container.label())),
                supports_rate_control: false,
                supports_8bit: true,
                supports_10bit: true,
                supports_420: true,
                supports_422: true,
                supports_444: false,
                supports_422_10bit: true,
                supports_444_10bit: false,
                supports_b_frames: false,
                max_b_frames: 0,
                supports_look_ahead: false,
                supports_hdr10_sei: false,
                supports_split_encode: false,
                session_limit: 0,
                max_width: 8192,
                max_height: 8192,
                profiles: vec!["archival"],
                levels: vec!["auto"],
                preset_labels: default_preset_labels("ffv1"),
            },
        }
    }

    /// True if `(bit_depth, chroma)` combination is supported by this encoder configuration.
    #[must_use]
    pub const fn supports_depth_chroma(&self, bit_depth: u8, chroma: DeliverChroma) -> bool {
        let depth_ok = if bit_depth >= 10 { self.supports_10bit } else { self.supports_8bit };
        let chroma_ok = match chroma {
            DeliverChroma::Chroma420 => self.supports_420,
            DeliverChroma::Chroma422 => {
                self.supports_422 && (bit_depth < 10 || self.supports_422_10bit)
            }
            DeliverChroma::Chroma444 => {
                self.supports_444 && (bit_depth < 10 || self.supports_444_10bit)
            }
        };
        depth_ok && chroma_ok
    }
}

/// Interactive Deliver > Render Settings state (`EMAD §6.2, §7.5`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliverRenderSettings {
    pub container: DeliverContainer,
    pub codec: DeliverVideoCodec,
    pub profile: String,
    pub level: String,
    pub rate_control: DeliverRateControl,
    pub quality_cq: u32,
    pub bitrate_kbps: u32,
    pub preset_step: u8,
    pub b_frames: u8,
    pub look_ahead_frames: u8,
    pub gop_size: u32,
    pub closed_gop: bool,
    pub bit_depth: u8,
    pub chroma: DeliverChroma,
    pub hdr10_sei: bool,
    pub split_encode: bool,
    pub split_workers: u32,
}

impl Default for DeliverRenderSettings {
    fn default() -> Self {
        Self {
            container: DeliverContainer::Mov,
            codec: DeliverVideoCodec::ProRes,
            profile: "hq".to_owned(),
            level: "auto".to_owned(),
            rate_control: DeliverRateControl::ConstantQuality,
            quality_cq: 16,
            bitrate_kbps: 25_000,
            preset_step: 6, // High preset
            b_frames: 0,
            look_ahead_frames: 0,
            gop_size: 24,
            closed_gop: true,
            bit_depth: 10,
            chroma: DeliverChroma::Chroma422,
            hdr10_sei: false,
            split_encode: false,
            split_workers: 2,
        }
    }
}

impl DeliverRenderSettings {
    /// Clamp unsupported settings combinations to valid capabilities without silently swapping
    /// codecs (`EMAD §7.5`).
    pub fn sanitize(&mut self, cap: &DeliverCodecCapabilities) {
        if !cap.supports_8bit && self.bit_depth < 10 {
            self.bit_depth = 10;
        }
        if !cap.supports_10bit && self.bit_depth >= 10 {
            self.bit_depth = 8;
        }
        if !cap.supports_depth_chroma(self.bit_depth, self.chroma) {
            if cap.supports_depth_chroma(self.bit_depth, DeliverChroma::Chroma422) {
                self.chroma = DeliverChroma::Chroma422;
            } else if cap.supports_depth_chroma(self.bit_depth, DeliverChroma::Chroma420) {
                self.chroma = DeliverChroma::Chroma420;
            } else if cap.supports_depth_chroma(8, DeliverChroma::Chroma420) {
                self.bit_depth = 8;
                self.chroma = DeliverChroma::Chroma420;
            }
        }
        if !cap.profiles.iter().any(|p| *p == self.profile)
            && let Some(first) = cap.profiles.first()
        {
            self.profile = (*first).to_owned();
        }
        if !cap.levels.iter().any(|l| *l == self.level) {
            self.level = "auto".to_owned();
        }
        self.preset_step = self.preset_step.clamp(1, 7);
        self.quality_cq = self.quality_cq.clamp(1, 51);
        self.bitrate_kbps = self.bitrate_kbps.clamp(100, 1_000_000);
        if !cap.supports_b_frames {
            self.b_frames = 0;
        } else {
            self.b_frames = self.b_frames.min(cap.max_b_frames);
        }
        if self.gop_size <= u32::from(self.b_frames) + 1 {
            self.gop_size = (u32::from(self.b_frames) + 2).max(24);
        }
        if !cap.supports_look_ahead {
            self.look_ahead_frames = 0;
        } else {
            self.look_ahead_frames = self.look_ahead_frames.min(32);
        }
        if !cap.supports_hdr10_sei || self.bit_depth < 10 {
            self.hdr10_sei = false;
        }
        if !cap.supports_split_encode {
            self.split_encode = false;
        } else {
            self.split_workers = self.split_workers.clamp(2, cap.session_limit.clamp(2, 4));
        }
    }
}

fn tip_if_disabled(ui: &Ui, enabled: bool, reason: &str) {
    if !enabled && ui.is_item_hovered_with_flags(ItemHoveredFlags::ALLOW_WHEN_DISABLED) {
        ui.tooltip_text(reason);
    }
}

/// Render Deliver > Render Settings panel body with probe-driven option disabling (`EMAD §7.5`).
pub fn render_deliver_settings_panel(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    probe: &DeliverAdapterProbeSnapshot,
    settings: &mut DeliverRenderSettings,
) {
    let adapter_line = if probe.adapter_name.is_empty() {
        "Adapter probe: pending (defaults active)".to_owned()
    } else {
        format!("Adapter: {} ({})", probe.adapter_name, probe.backend)
    };
    {
        let _col = ui.push_style_color(StyleColor::Text, theme.colors.text_mid.to_rgba_f32());
        ui.text(adapter_line);
    }
    ui.separator();

    ui.text("Format:");
    for (idx, c) in DeliverContainer::ALL.into_iter().enumerate() {
        if idx > 0 {
            ui.same_line();
        }
        let active = settings.container == c;
        let col = if active { theme.colors.accent } else { theme.colors.tile }.to_rgba_f32();
        let _c = ui.push_style_color(StyleColor::Button, col);
        if ui.button(format!("{}##dlv_fmt_{idx}", c.label())) {
            settings.container = c;
            if !container_allows_codec(c, settings.codec)
                && let Some(first_ok) =
                    DeliverVideoCodec::ALL.into_iter().find(|v| container_allows_codec(c, *v))
            {
                settings.codec = first_ok;
            }
        }
    }

    ui.text("Video Codec:");
    for (idx, v) in DeliverVideoCodec::ALL.into_iter().enumerate() {
        if idx > 0 && idx != 4 {
            ui.same_line();
        }
        let allowed = container_allows_codec(settings.container, v);
        let row_cap = DeliverCodecCapabilities::from_probe(probe, settings.container, v);
        let enabled = allowed && row_cap.encode_supported;
        let _dis = ui.begin_disabled_with_cond(!enabled);
        let active = settings.codec == v;
        let col = if active { theme.colors.accent } else { theme.colors.tile }.to_rgba_f32();
        let _c = ui.push_style_color(StyleColor::Button, col);
        if ui.button(format!("{}##dlv_v_{idx}", v.label())) {
            settings.codec = v;
        }
        if let Some(reason) = row_cap.disabled_reason {
            tip_if_disabled(ui, enabled, &reason);
        }
    }

    let cap = DeliverCodecCapabilities::from_probe(probe, settings.container, settings.codec);
    settings.sanitize(&cap);
    ui.separator();
    ui.text(format!(
        "Encoder: {} (max {}x{}, sessions={})",
        cap.encoder_label, cap.max_width, cap.max_height, cap.session_limit
    ));

    // Bit depth + chroma matrix gated directly from probe.
    ui.text("Bit Depth:");
    for depth in [8_u8, 10_u8] {
        ui.same_line();
        let ok = cap.supports_depth_chroma(depth, settings.chroma)
            || (if depth >= 10 { cap.supports_10bit } else { cap.supports_8bit });
        let _dis = ui.begin_disabled_with_cond(!ok);
        let col = if settings.bit_depth == depth { theme.colors.accent } else { theme.colors.tile }
            .to_rgba_f32();
        let _c = ui.push_style_color(StyleColor::Button, col);
        if ui.button(format!("{depth}-bit##dlv_depth_{depth}")) {
            settings.bit_depth = depth;
        }
        tip_if_disabled(ui, ok, "Bit depth not supported by probed encoder");
    }

    ui.text("Chroma:");
    for (idx, ch) in DeliverChroma::ALL.into_iter().enumerate() {
        ui.same_line();
        let ok = cap.supports_depth_chroma(settings.bit_depth, ch);
        let _dis = ui.begin_disabled_with_cond(!ok);
        let col = if settings.chroma == ch { theme.colors.accent } else { theme.colors.tile }
            .to_rgba_f32();
        let _c = ui.push_style_color(StyleColor::Button, col);
        if ui.button(format!("{}##dlv_chr_{idx}", ch.label())) {
            settings.chroma = ch;
        }
        tip_if_disabled(ui, ok, "Chroma subsampling not supported at this bit depth");
    }

    ui.text("Profile:");
    for (idx, p) in cap.profiles.iter().enumerate() {
        ui.same_line();
        let col = if settings.profile == *p { theme.colors.accent } else { theme.colors.tile }
            .to_rgba_f32();
        let _c = ui.push_style_color(StyleColor::Button, col);
        if ui.button(format!("{p}##dlv_prof_{idx}")) {
            settings.profile = (*p).to_owned();
        }
    }

    {
        let _dis = ui.begin_disabled_with_cond(!cap.supports_rate_control);
        ui.text("Rate Control:");
        for (idx, rc) in DeliverRateControl::ALL.into_iter().enumerate() {
            ui.same_line();
            let col =
                if settings.rate_control == rc { theme.colors.accent } else { theme.colors.tile }
                    .to_rgba_f32();
            let _c = ui.push_style_color(StyleColor::Button, col);
            if ui.button(format!("{}##dlv_rc_{idx}", rc.label())) {
                settings.rate_control = rc;
            }
        }
        ui.set_next_item_width(180.0 * metrics.dpi_scale);
        if settings.rate_control == DeliverRateControl::ConstantQuality {
            let mut q = settings.quality_cq as i32;
            if ui.slider("Quality (CQ/QP)", &mut q, 1, 51) {
                settings.quality_cq = q.clamp(1, 51) as u32;
            }
        } else {
            let mut kbps = settings.bitrate_kbps as i32;
            if ui.slider("Bitrate (kbps)", &mut kbps, 1000, 120_000) {
                settings.bitrate_kbps = kbps.clamp(100, 1_000_000) as u32;
            }
        }
    }

    ui.set_next_item_width(180.0 * metrics.dpi_scale);
    let mut step = settings.preset_step as i32;
    let step_idx = usize::from(settings.preset_step.clamp(1, 7) - 1);
    if ui.slider(format!("Preset: {}", cap.preset_labels[step_idx]), &mut step, 1, 7) {
        settings.preset_step = step.clamp(1, 7) as u8;
    }

    ui.set_next_item_width(140.0 * metrics.dpi_scale);
    let mut gop = settings.gop_size as i32;
    if ui.slider("GOP Length", &mut gop, 2, 240) {
        settings.gop_size = gop.clamp(2, 240) as u32;
    }

    {
        let _dis = ui.begin_disabled_with_cond(!cap.supports_b_frames);
        ui.set_next_item_width(140.0 * metrics.dpi_scale);
        let mut bf = settings.b_frames as i32;
        if ui.slider("B-frames", &mut bf, 0, i32::from(cap.max_b_frames)) {
            settings.b_frames = bf.clamp(0, i32::from(cap.max_b_frames)) as u8;
        }
        tip_if_disabled(ui, cap.supports_b_frames, "B-frames unsupported for this codec");
    }

    {
        let _dis = ui.begin_disabled_with_cond(!cap.supports_look_ahead);
        ui.set_next_item_width(140.0 * metrics.dpi_scale);
        let mut la = settings.look_ahead_frames as i32;
        if ui.slider("Look-ahead", &mut la, 0, 32) {
            settings.look_ahead_frames = la.clamp(0, 32) as u8;
        }
        tip_if_disabled(ui, cap.supports_look_ahead, "Look-ahead requires NVENC or QSV encoder");
    }

    {
        let hdr_ok = cap.supports_hdr10_sei && settings.bit_depth >= 10;
        let _dis = ui.begin_disabled_with_cond(!hdr_ok);
        ui.checkbox("HDR10 SEI (ST 2086 + MaxCLL)", &mut settings.hdr10_sei);
        tip_if_disabled(ui, hdr_ok, "HDR10 SEI requires 10-bit HEVC or AV1 encoder");
    }

    {
        let _dis = ui.begin_disabled_with_cond(!cap.supports_split_encode);
        ui.checkbox(
            format!("Split Encode across engines (max {} sessions)", cap.session_limit),
            &mut settings.split_encode,
        );
        tip_if_disabled(
            ui,
            cap.supports_split_encode,
            "Split encode requires a probed HW encoder with >= 2 concurrent sessions",
        );
    }
    settings.sanitize(&cap);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &str, enc_ok: bool, enc: &str, sessions: u32) -> DeliverProbedCodecRow {
        DeliverProbedCodecRow {
            codec_key: key.to_owned(),
            codec: key.to_owned(),
            profile: String::new(),
            bit_depth: if key.contains("10") { 10 } else { 8 },
            chroma: if key.contains("422") {
                "4:2:2"
            } else if key.contains("444") {
                "4:4:4"
            } else {
                "4:2:0"
            }
            .to_owned(),
            encode_supported: enc_ok,
            encode_backend: enc.to_owned(),
            encode_max_width: if enc_ok { 8192 } else { 0 },
            encode_max_height: if enc_ok { 8192 } else { 0 },
            session_limit: sessions,
            session_limit_open_ended: false,
        }
    }

    #[test]
    fn nvidia_and_intel_capabilities_gate_unsupported_combinations() {
        let nvidia = DeliverAdapterProbeSnapshot {
            adapter_name: "NVIDIA RTX 5060".to_owned(),
            vendor_id: 0x10DE,
            backend: "Dx12".to_owned(),
            is_warp: false,
            entries: vec![
                row("h264_high_8_420", true, "h264_nvenc", 12),
                row("h264_high10_422", true, "h264_nvenc", 12),
                row("hevc_main_8_420", true, "hevc_nvenc", 12),
                row("hevc_main10_420", true, "hevc_nvenc", 12),
                row("hevc_rext_422_10", true, "hevc_nvenc", 12),
                row("hevc_rext_444_8", true, "hevc_nvenc", 12),
                row("hevc_rext_444_10", true, "hevc_nvenc", 12),
                row("av1_main_8_420", true, "av1_nvenc", 12),
                row("av1_main_10_420", true, "av1_nvenc", 12),
                row("vp9_profile0_8_420", false, "none", 0),
                row("vp9_profile2_10_420", false, "none", 0),
            ],
        };
        let hevc_nv = DeliverCodecCapabilities::from_probe(
            &nvidia,
            DeliverContainer::Mp4,
            DeliverVideoCodec::Hevc,
        );
        assert!(hevc_nv.encode_supported);
        assert!(hevc_nv.supports_422_10bit);
        assert!(hevc_nv.supports_444_10bit);
        assert!(hevc_nv.supports_hdr10_sei);
        assert!(hevc_nv.supports_split_encode);

        // AV1 never supports 4:2:2 or 4:4:4; sanitize clamps back cleanly.
        let av1_nv = DeliverCodecCapabilities::from_probe(
            &nvidia,
            DeliverContainer::Mp4,
            DeliverVideoCodec::Av1,
        );
        assert!(!av1_nv.supports_422);
        assert!(!av1_nv.supports_444);
        let mut s = DeliverRenderSettings {
            container: DeliverContainer::Mp4,
            codec: DeliverVideoCodec::Av1,
            bit_depth: 10,
            chroma: DeliverChroma::Chroma422,
            split_encode: true,
            ..DeliverRenderSettings::default()
        };
        s.sanitize(&av1_nv);
        assert_eq!(s.chroma, DeliverChroma::Chroma420);
        assert!(s.split_encode);

        // Intel H.264 10-bit 4:2:2 unsupported, VP9 QSV supported (`EMAD §7.6`).
        let intel = DeliverAdapterProbeSnapshot {
            adapter_name: "Intel(R) Graphics".to_owned(),
            vendor_id: 0x8086,
            backend: "Dx12".to_owned(),
            is_warp: false,
            entries: vec![
                row("h264_high_8_420", true, "h264_qsv", 16),
                row("h264_high10_422", false, "none", 0),
                row("vp9_profile0_8_420", true, "vp9_qsv", 16),
                row("vp9_profile2_10_420", true, "vp9_qsv", 16),
            ],
        };
        let h264_in = DeliverCodecCapabilities::from_probe(
            &intel,
            DeliverContainer::Mp4,
            DeliverVideoCodec::H264,
        );
        assert!(!h264_in.supports_10bit);
        assert!(!h264_in.supports_422);
        let vp9_in = DeliverCodecCapabilities::from_probe(
            &intel,
            DeliverContainer::Mkv,
            DeliverVideoCodec::Vp9,
        );
        assert!(vp9_in.hardware_backed);
        assert!(vp9_in.supports_10bit);
        assert!(vp9_in.supports_split_encode);
        assert!(!vp9_in.supports_b_frames);

        // WARP rasterizer disables HW-only HEVC and split encode.
        let warp = DeliverAdapterProbeSnapshot {
            adapter_name: "WARP".to_owned(),
            vendor_id: 0x1414,
            backend: "Dx12".to_owned(),
            is_warp: true,
            entries: vec![row("hevc_main_8_420", false, "none", 0)],
        };
        let hevc_warp = DeliverCodecCapabilities::from_probe(
            &warp,
            DeliverContainer::Mp4,
            DeliverVideoCodec::Hevc,
        );
        assert!(!hevc_warp.encode_supported);
        assert!(!hevc_warp.supports_split_encode);
    }
}
