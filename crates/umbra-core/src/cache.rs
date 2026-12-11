//! Proxy lookup, SHA-256 content fingerprinting, thumbnail/waveform disk caches,
//! moved-original relinking, and deterministic render cache keys (`M2-06`,
//! `SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §8, `ARCHITECTURE.md` §6.6).

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::color_graph::Grade;
use crate::ids::MediaId;
use crate::project::{MediaFingerprint, MediaItem, Project, ProxyMode};
use crate::timeline::{Clip, ClipSource};
use crate::{CoreError, CoreResult};

/// Bytes hashed from the head and tail of a media file (`1 MiB` per `EMAD` §2.3).
pub const FINGERPRINT_CHUNK_BYTES: usize = 1024 * 1024;

const THUMB_MAGIC: &[u8; 8] = b"UTHUMB01";
const PEAK_MAGIC: &[u8; 8] = b"UPEAK001";

/// Built-in proxy encoding presets (`assets/proxies.toml`, `EMAD` §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProxyPresetKind {
    /// ProRes 422 Proxy (`apco`) at 1/2 original dimensions (`yuv422p10le`, `.mov`).
    #[default]
    ProResProxyHalf,
    /// H.264 hardware-first (OpenH264 software twin) at 1/4 original dimensions (`.mov`).
    H264HwQuarter,
}

impl ProxyPresetKind {
    /// Resolve from preset identifier strings used in `ProjectSettings::proxy_preset`.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name.trim() {
            "h264_hw_quarter" => Self::H264HwQuarter,
            _ => Self::ProResProxyHalf,
        }
    }

    /// Stable preset key matching `assets/proxies.toml`.
    #[must_use]
    pub const fn as_name(self) -> &'static str {
        match self {
            Self::ProResProxyHalf => "prores_proxy_half",
            Self::H264HwQuarter => "h264_hw_quarter",
        }
    }

    /// Scale factor applied to source frame width and height.
    #[must_use]
    pub const fn scale_factor(self) -> (u32, u32) {
        match self {
            Self::ProResProxyHalf => (1, 2),
            Self::H264HwQuarter => (1, 4),
        }
    }

    /// Compute even-aligned proxy dimensions (`>= 2`) for a source raster.
    #[must_use]
    pub fn target_dimensions(self, src_width: u32, src_height: u32) -> (u32, u32) {
        let (num, den) = self.scale_factor();
        let scale_dim = |v: u32| -> u32 {
            let scaled = (v.saturating_mul(num) / den).max(2);
            (scaled & !1).max(2)
        };
        (scale_dim(src_width), scale_dim(src_height))
    }
}

/// Playback resolution divisor (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §10, `ME-5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum PlaybackResolution {
    #[default]
    Full,
    Half,
    Quarter,
}

impl PlaybackResolution {
    /// Factor applied to timeline dimensions.
    #[must_use]
    pub const fn divisor(self) -> u32 {
        match self {
            Self::Full => 1,
            Self::Half => 2,
            Self::Quarter => 4,
        }
    }
}

/// Caller purpose when resolving original vs proxy source paths (`EMAD` §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeUsage {
    /// Interactive timeline / viewer playback (`Playback > Use Proxy Media` respected).
    Playback,
    /// Deliver / export render (uses originals unless job explicitly sets `use_proxies = true`).
    Deliver { use_proxies: bool },
}

/// Resolved media path plus whether a proxy file is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDecodeSource {
    /// Path to open for decoding.
    pub path: PathBuf,
    /// `true` when `path` points to a generated proxy instead of the original media.
    pub using_proxy: bool,
}

/// Standard directory layout under `<cache>/` (`EMAD` §8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheLayout {
    root: PathBuf,
}

impl CacheLayout {
    /// Construct a cache layout rooted at `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Root cache directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<cache>/proxies/`
    #[must_use]
    pub fn proxies_dir(&self) -> PathBuf {
        self.root.join("proxies")
    }

    /// `<cache>/thumbs/`
    #[must_use]
    pub fn thumbs_dir(&self) -> PathBuf {
        self.root.join("thumbs")
    }

    /// `<cache>/waveforms/`
    #[must_use]
    pub fn waveforms_dir(&self) -> PathBuf {
        self.root.join("waveforms")
    }

    /// `<cache>/render/`
    #[must_use]
    pub fn render_dir(&self) -> PathBuf {
        self.root.join("render")
    }

    /// Canonical proxy file location `<cache>/proxies/<fingerprint>.mov`.
    #[must_use]
    pub fn proxy_path(&self, fingerprint_sha256: &str) -> PathBuf {
        self.proxies_dir().join(format!("{fingerprint_sha256}.mov"))
    }

    /// Thumbnail cache entry `<cache>/thumbs/<fingerprint>_f<frame>_<w>x<h>.uthumb`.
    #[must_use]
    pub fn thumbnail_path(
        &self,
        fingerprint_sha256: &str,
        frame: i64,
        width: u32,
        height: u32,
    ) -> PathBuf {
        self.thumbs_dir().join(format!("{fingerprint_sha256}_f{frame}_{width}x{height}.uthumb"))
    }

    /// Audio waveform envelope file `<cache>/waveforms/<fingerprint>_b<block>.peak`.
    #[must_use]
    pub fn waveform_path(&self, fingerprint_sha256: &str, block_frames: u32) -> PathBuf {
        self.waveforms_dir().join(format!("{fingerprint_sha256}_b{block_frames}.peak"))
    }

    /// Disk render cache frame path `<cache>/render/<key_hex>.exr`.
    #[must_use]
    pub fn render_frame_path(&self, key: &RenderCacheKey) -> PathBuf {
        self.render_dir().join(format!("{}.exr", key.to_hex()))
    }

    /// Create all cache subdirectories if missing.
    pub fn ensure_dirs(&self) -> CoreResult<()> {
        for dir in [self.proxies_dir(), self.thumbs_dir(), self.waveforms_dir(), self.render_dir()]
        {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

/// Compute SHA-256 fingerprint for a media file (`byte_len`, optional `mtime`, SHA-256 of
/// `[byte_len, first <= 1 MiB, last <= 1 MiB]`).
pub fn compute_file_fingerprint(path: &Path) -> CoreResult<MediaFingerprint> {
    let meta = fs::metadata(path)?;
    let byte_len = meta.len();
    let modified_unix_ns = meta.modified().ok().and_then(system_time_unix_ns);

    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    hasher.update(byte_len.to_le_bytes());

    let chunk_cap = (byte_len as usize).min(FINGERPRINT_CHUNK_BYTES);
    let mut buf = vec![0u8; chunk_cap];
    if chunk_cap > 0 {
        file.read_exact(&mut buf)?;
        hasher.update(&buf);

        let tail_start = byte_len.saturating_sub(FINGERPRINT_CHUNK_BYTES as u64);
        let tail_len = (byte_len - tail_start) as usize;
        file.seek(SeekFrom::Start(tail_start))?;
        file.read_exact(&mut buf[..tail_len])?;
        hasher.update(&buf[..tail_len]);
    }

    let digest = hasher.finalize();
    Ok(MediaFingerprint { byte_len, modified_unix_ns, sha256: encode_hex(&digest) })
}

/// Compute a media fingerprint for either a standalone file or an `%0Nd` image sequence pattern.
pub fn compute_media_fingerprint(path: &Path) -> CoreResult<MediaFingerprint> {
    if path.is_file() {
        return compute_file_fingerprint(path);
    }

    if let Some(seq_files) = resolve_sequence_files(path)?
        && let (Some(first), Some(last)) = (seq_files.first(), seq_files.last())
    {
        let mut total_bytes = 0u64;
        for f in &seq_files {
            total_bytes = total_bytes.saturating_add(fs::metadata(f)?.len());
        }
        let modified_unix_ns =
            fs::metadata(first).ok().and_then(|m| m.modified().ok()).and_then(system_time_unix_ns);

        let mut hasher = Sha256::new();
        hasher.update((seq_files.len() as u64).to_le_bytes());
        hasher.update(total_bytes.to_le_bytes());
        hash_head_tail(first, &mut hasher)?;
        if last != first {
            hash_head_tail(last, &mut hasher)?;
        }

        return Ok(MediaFingerprint {
            byte_len: total_bytes,
            modified_unix_ns,
            sha256: encode_hex(&hasher.finalize()),
        });
    }

    // Propagate clean I/O error when neither standalone file nor sequence exists.
    compute_file_fingerprint(path)
}

fn hash_head_tail(path: &Path, hasher: &mut Sha256) -> CoreResult<()> {
    let len = fs::metadata(path)?.len();
    hasher.update(len.to_le_bytes());
    let mut f = File::open(path)?;
    let n = (len as usize).min(FINGERPRINT_CHUNK_BYTES);
    let mut buf = vec![0u8; n];
    if n > 0 {
        f.read_exact(&mut buf)?;
        hasher.update(&buf);
        let tail_start = len.saturating_sub(FINGERPRINT_CHUNK_BYTES as u64);
        let tail_len = (len - tail_start) as usize;
        f.seek(SeekFrom::Start(tail_start))?;
        f.read_exact(&mut buf[..tail_len])?;
        hasher.update(&buf[..tail_len]);
    }
    Ok(())
}

/// Resolve whether to open the original media file or an available proxy (`EMAD` §8).
#[must_use]
pub fn resolve_decode_source(
    item: &MediaItem,
    proxy_mode: ProxyMode,
    usage: DecodeUsage,
    cache: &CacheLayout,
) -> ResolvedDecodeSource {
    let want_proxy = match usage {
        DecodeUsage::Playback => proxy_mode == ProxyMode::PreferProxies,
        DecodeUsage::Deliver { use_proxies } => use_proxies,
    };

    if want_proxy {
        if let Some(explicit) = &item.proxy_path {
            let p = PathBuf::from(explicit);
            if p.exists() {
                return ResolvedDecodeSource { path: p, using_proxy: true };
            }
        }
        if let Some(fp) = &item.fingerprint {
            let p = cache.proxy_path(&fp.sha256);
            if p.exists() {
                return ResolvedDecodeSource { path: p, using_proxy: true };
            }
        }
    }

    ResolvedDecodeSource { path: PathBuf::from(&item.path), using_proxy: false }
}

/// Result summary for [`relink_moved_originals`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelinkReport {
    /// Offline item ids whose new original file path was found and relinked.
    pub relinked_items: Vec<MediaId>,
    /// Offline item ids whose existing cache proxy was also attached after relink.
    pub reattached_proxies: Vec<MediaId>,
    /// Offline item ids still missing after scanning `search_dirs`.
    pub still_offline: Vec<MediaId>,
}

/// Relink moved or renamed offline `MediaItem`s by filename first and then SHA-256 content
/// fingerprint (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §3.2, §8), reattaching matching proxies
/// from `<cache>/proxies/<sha256>.mov`.
pub fn relink_moved_originals(
    items: &mut [MediaItem],
    search_dirs: &[&Path],
    cache: &CacheLayout,
) -> CoreResult<RelinkReport> {
    let mut candidate_files = Vec::new();
    for dir in search_dirs {
        collect_files_recursive(dir, &mut candidate_files)?;
    }

    let mut by_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut indexed_hashes: HashMap<PathBuf, MediaFingerprint> = HashMap::new();
    let mut by_sha: HashMap<String, Vec<PathBuf>> = HashMap::new();

    for path in candidate_files {
        if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
            by_name.entry(name.to_string()).or_default().push(path.clone());
        }
        if let Ok(fp) = compute_file_fingerprint(&path) {
            by_sha.entry(fp.sha256.clone()).or_default().push(path.clone());
            indexed_hashes.insert(path, fp);
        }
    }

    let mut report = RelinkReport::default();

    for item in items {
        if media_source_exists(Path::new(&item.path)) {
            continue;
        }

        let target_name =
            Path::new(&item.path).file_name().and_then(|s| s.to_str()).map(ToOwned::to_owned);

        let found_path = match &item.fingerprint {
            Some(expected_fp) => {
                // First check files whose filename matches AND whose SHA-256 agrees.
                let name_hit = target_name.as_deref().and_then(|n| {
                    by_name.get(n)?.iter().find(|cand| {
                        indexed_hashes.get(*cand).is_some_and(|fp| fp.sha256 == expected_fp.sha256)
                    })
                });
                // Otherwise match purely by SHA-256 fingerprint even across renames/moves.
                name_hit
                    .or_else(|| by_sha.get(&expected_fp.sha256).and_then(|v| v.first()))
                    .cloned()
            }
            None => target_name.as_deref().and_then(|n| by_name.get(n)?.first().cloned()),
        };

        let Some(new_path) = found_path else {
            report.still_offline.push(item.id);
            continue;
        };

        if item.fingerprint.is_none()
            && let Some(fp) = indexed_hashes.get(&new_path)
        {
            item.fingerprint = Some(fp.clone());
        }
        item.path = new_path.to_string_lossy().into_owned();
        report.relinked_items.push(item.id);

        if let Some(fp) = &item.fingerprint {
            let proxy = cache.proxy_path(&fp.sha256);
            if proxy.exists() {
                item.proxy_path = Some(proxy.to_string_lossy().into_owned());
                report.reattached_proxies.push(item.id);
            }
        }
    }

    Ok(report)
}

fn media_source_exists(path: &Path) -> bool {
    if path.exists() {
        return true;
    }
    resolve_sequence_files(path).ok().flatten().is_some_and(|v| !v.is_empty())
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> CoreResult<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_files_recursive(&p, out)?;
        } else if p.is_file() {
            out.push(p);
        }
    }
    Ok(())
}

/// Downscaled RGBA8 thumbnail stored under `<cache>/thumbs/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbnailCacheEntry {
    pub width: u32,
    pub height: u32,
    /// Tight RGBA8 pixel data (`width * height * 4` bytes).
    pub rgba8: Vec<u8>,
}

impl ThumbnailCacheEntry {
    /// Validate dimensions against `rgba8` length.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.rgba8.len()
                == (self.width as usize).saturating_mul(self.height as usize).saturating_mul(4)
    }

    /// Encode to binary `.uthumb` payload and atomically write to `path`.
    pub fn save_atomic(&self, path: &Path) -> CoreResult<()> {
        if !self.is_valid() {
            return Err(CoreError::Serialize("invalid thumbnail buffer dimensions".to_owned()));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut bytes = Vec::with_capacity(16 + self.rgba8.len());
        bytes.extend_from_slice(THUMB_MAGIC);
        bytes.extend_from_slice(&self.width.to_le_bytes());
        bytes.extend_from_slice(&self.height.to_le_bytes());
        bytes.extend_from_slice(&self.rgba8);
        write_atomic(path, &bytes)
    }

    /// Read and validate `.uthumb` binary file from disk.
    pub fn load(path: &Path) -> CoreResult<Self> {
        let bytes = fs::read(path)?;
        if bytes.len() < 16 || &bytes[..8] != THUMB_MAGIC {
            return Err(CoreError::Serialize("corrupt or unsupported .uthumb file".to_owned()));
        }
        let width = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let height = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| CoreError::Serialize("thumbnail dimension overflow".to_owned()))?;
        if bytes.len() != 16 + expected || width == 0 || height == 0 {
            return Err(CoreError::Serialize("truncated .uthumb pixel data".to_owned()));
        }
        Ok(Self { width, height, rgba8: bytes[16..].to_vec() })
    }
}

/// Cached audio min/max peak envelopes stored under `<cache>/waveforms/*.peak`.
#[derive(Debug, Clone, PartialEq)]
pub struct WaveformPeaks {
    pub sample_rate: u32,
    pub channels: u16,
    pub block_frames: u32,
    pub total_frames: u64,
    /// Interleaved `(min, max)` envelope pairs, `blocks * channels` entries (`block * channels + ch`).
    pub bins: Vec<[f32; 2]>,
}

impl WaveformPeaks {
    /// Build peak envelopes from planar `f32` audio (`ch * frames + i`).
    pub fn compute_from_planar(
        planar: &[f32],
        frames: usize,
        channels: u16,
        sample_rate: u32,
        block_frames: u32,
    ) -> CoreResult<Self> {
        let ch = usize::from(channels);
        let bs = block_frames.max(1) as usize;
        if ch == 0 || sample_rate == 0 {
            return Err(CoreError::Serialize(
                "invalid audio stream metadata for waveform".to_owned(),
            ));
        }
        let expected = ch
            .checked_mul(frames)
            .ok_or_else(|| CoreError::Serialize("waveform buffer size overflow".to_owned()))?;
        if planar.len() < expected {
            return Err(CoreError::Serialize(
                "planar buffer shorter than declared frames".to_owned(),
            ));
        }

        let block_count = if frames == 0 { 0 } else { frames.div_ceil(bs) };
        let mut bins = Vec::with_capacity(block_count * ch);
        for b in 0..block_count {
            let start = b * bs;
            let end = (start + bs).min(frames);
            for c in 0..ch {
                let slice = &planar[c * frames + start..c * frames + end];
                let mut mn = f32::INFINITY;
                let mut mx = f32::NEG_INFINITY;
                for &s in slice {
                    if s < mn {
                        mn = s;
                    }
                    if s > mx {
                        mx = s;
                    }
                }
                bins.push([mn, mx]);
            }
        }

        Ok(Self {
            sample_rate,
            channels,
            block_frames: block_frames.max(1),
            total_frames: frames as u64,
            bins,
        })
    }

    /// Atomic binary write to `<cache>/waveforms/*.peak`.
    pub fn save_atomic(&self, path: &Path) -> CoreResult<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut bytes = Vec::with_capacity(28 + self.bins.len() * 8);
        bytes.extend_from_slice(PEAK_MAGIC);
        bytes.extend_from_slice(&self.sample_rate.to_le_bytes());
        bytes.extend_from_slice(&self.channels.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&self.block_frames.to_le_bytes());
        bytes.extend_from_slice(&self.total_frames.to_le_bytes());
        bytes.extend_from_slice(&(self.bins.len() as u32).to_le_bytes());
        for [mn, mx] in &self.bins {
            bytes.extend_from_slice(&mn.to_le_bytes());
            bytes.extend_from_slice(&mx.to_le_bytes());
        }
        write_atomic(path, &bytes)
    }

    /// Read and validate `.peak` binary file from disk.
    pub fn load(path: &Path) -> CoreResult<Self> {
        let bytes = fs::read(path)?;
        if bytes.len() < 32 || &bytes[..8] != PEAK_MAGIC {
            return Err(CoreError::Serialize("corrupt or unsupported .peak file".to_owned()));
        }
        let sample_rate = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let channels = u16::from_le_bytes([bytes[12], bytes[13]]);
        let block_frames = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let total_frames = u64::from_le_bytes([
            bytes[20], bytes[21], bytes[22], bytes[23], bytes[24], bytes[25], bytes[26], bytes[27],
        ]);
        let bin_count = u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]) as usize;
        if bytes.len() != 32 + bin_count * 8 {
            return Err(CoreError::Serialize("truncated .peak envelope payload".to_owned()));
        }
        let mut bins = Vec::with_capacity(bin_count);
        for chunk in bytes[32..].as_chunks::<8>().0 {
            let mn = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            let mx = f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            bins.push([mn, mx]);
        }
        Ok(Self { sample_rate, channels, block_frames, total_frames, bins })
    }
}

/// Evict oldest files inside `dir` by modification time until total bytes `<= max_bytes`.
/// Returns total bytes freed.
pub fn prune_cache_dir_lru(dir: &Path, max_bytes: u64) -> CoreResult<u64> {
    if !dir.exists() {
        return Ok(0);
    }
    let mut entries = Vec::new();
    let mut total = 0u64;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_file() {
            let meta = entry.metadata()?;
            let size = meta.len();
            let modified = meta.modified().unwrap_or(UNIX_EPOCH);
            total = total.saturating_add(size);
            entries.push((modified, p, size));
        }
    }
    if total <= max_bytes {
        return Ok(0);
    }
    entries.sort_by_key(|(mtime, _, _)| *mtime);
    let mut freed = 0u64;
    for (_, path, size) in entries {
        if total <= max_bytes {
            break;
        }
        fs::remove_file(path)?;
        total = total.saturating_sub(size);
        freed = freed.saturating_add(size);
    }
    Ok(freed)
}

/// Deterministic SHA-256 content key for render-cache entries (`ARCHITECTURE.md` §6.6, `EMAD` §8).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RenderCacheKey(pub [u8; 32]);

impl RenderCacheKey {
    /// Compute the deterministic render cache key for rendering `clip` at `timeline_frame` /
    /// `source_frame`, hashing every setting, parameter, grade, and LUT fingerprint that affects
    /// output pixels (`EMAD` §2.2, `ARCH` §6.6).
    pub fn compute_for_clip(
        project: &Project,
        clip: &Clip,
        timeline_frame: i64,
        source_frame: i64,
        playback_scale: PlaybackResolution,
        grades: &[&Grade],
        external_lut_fingerprints: &[(&str, &str)],
    ) -> CoreResult<Self> {
        let mut hasher = Sha256::new();
        hasher.update(b"UMBRA_RENDER_KEY_V1");

        // 1. Project pipeline parameters affecting pixels (`EMAD` §2.2).
        let s = &project.settings;
        hasher.update(s.timeline_width.to_le_bytes());
        hasher.update(s.timeline_height.to_le_bytes());
        hasher.update(s.pixel_aspect.num.to_le_bytes());
        hasher.update(s.pixel_aspect.den.to_le_bytes());
        hasher.update(s.frame_rate.num.to_le_bytes());
        hasher.update(s.frame_rate.den.to_le_bytes());
        hasher.update([playback_scale.divisor() as u8]);
        let cs_ron =
            ron::to_string(&(&s.color_science, &s.output_space, &s.ocio_config)).map_err(|e| {
                CoreError::Serialize(format!("render key settings serialize error: {e}"))
            })?;
        hash_tagged(&mut hasher, b"SETTINGS", cs_ron.as_bytes());

        // 2. Clip source & media content fingerprint (moving an original does NOT invalidate).
        hasher.update(clip.id.to_string().as_bytes());
        hasher.update(timeline_frame.to_le_bytes());
        hasher.update(source_frame.to_le_bytes());
        if let ClipSource::Media(media_id) = clip.source
            && let Some(item) = project.media_pool.item(media_id)
        {
            hash_tagged(&mut hasher, b"MEDIA_ID", item.id.to_string().as_bytes());
            let fp = item.fingerprint.as_ref().map_or("", |f| f.sha256.as_str());
            hash_tagged(&mut hasher, b"MEDIA_SHA", fp.as_bytes());
            hash_tagged(&mut hasher, b"IN_CS", item.metadata.input_color_space.as_bytes());
        }

        // 3. Clip transform, opacity, blend mode, retime, and effects.
        let clip_ron = ron::to_string(&(
            &clip.source,
            &clip.speed,
            &clip.retime,
            clip.enabled,
            norm_f32(clip.opacity).to_bits(),
            &clip.composite,
            &clip.transform,
            &clip.effects,
        ))
        .map_err(|e| CoreError::Serialize(format!("render key clip serialize error: {e}")))?;
        hash_tagged(&mut hasher, b"CLIP", clip_ron.as_bytes());

        // 4. Associated Grades (PreClip -> Clip -> PostClip -> Timeline) and external LUTs.
        for grade in grades {
            let g_ron = ron::to_string(grade)
                .map_err(|e| CoreError::Serialize(format!("render key grade error: {e}")))?;
            hash_tagged(&mut hasher, b"GRADE", g_ron.as_bytes());
        }
        let mut sorted_luts = external_lut_fingerprints.to_vec();
        sorted_luts.sort_unstable();
        for (name, sha) in sorted_luts {
            hash_tagged(&mut hasher, b"LUT_NAME", name.as_bytes());
            hash_tagged(&mut hasher, b"LUT_SHA", sha.as_bytes());
        }

        let mut out = [0u8; 32];
        out.copy_from_slice(&hasher.finalize());
        Ok(Self(out))
    }

    /// Lowercase 64-character hex string.
    #[must_use]
    pub fn to_hex(&self) -> String {
        encode_hex(&self.0)
    }
}

impl fmt::Debug for RenderCacheKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RenderCacheKey({})", self.to_hex())
    }
}

/// Bounded in-memory LRU cache for rendered frame payloads (`ARCHITECTURE.md` §6.6).
#[derive(Debug)]
pub struct MemoryRenderCache {
    max_bytes: usize,
    used_bytes: usize,
    order: VecDeque<RenderCacheKey>,
    entries: HashMap<RenderCacheKey, Vec<u8>>,
}

impl MemoryRenderCache {
    /// Create a bounded cache limited to `max_bytes`.
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self { max_bytes, used_bytes: 0, order: VecDeque::new(), entries: HashMap::new() }
    }

    /// Bytes currently held by cached entries.
    #[must_use]
    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    /// Number of cached frames.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` if the cache contains zero frames.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Insert `payload`, evicting least-recently-used entries until `used_bytes <= max_bytes`.
    pub fn insert(&mut self, key: RenderCacheKey, payload: Vec<u8>) {
        if self.max_bytes == 0 || payload.len() > self.max_bytes {
            return;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(old.len());
            self.order.retain(|k| k != &key);
        }
        while self.used_bytes + payload.len() > self.max_bytes {
            let Some(victim) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.entries.remove(&victim) {
                self.used_bytes = self.used_bytes.saturating_sub(old.len());
            }
        }
        self.used_bytes += payload.len();
        self.order.push_back(key);
        self.entries.insert(key, payload);
    }

    /// Look up `key` and promote it to most-recently-used.
    pub fn get(&mut self, key: &RenderCacheKey) -> Option<&[u8]> {
        if !self.entries.contains_key(key) {
            return None;
        }
        self.order.retain(|k| k != key);
        self.order.push_back(*key);
        self.entries.get(key).map(Vec::as_slice)
    }
}

fn norm_f32(v: f32) -> f32 {
    if v == 0.0 { 0.0 } else { v }
}

fn hash_tagged(hasher: &mut Sha256, tag: &[u8], payload: &[u8]) {
    hasher.update(tag);
    hasher.update((payload.len() as u64).to_le_bytes());
    hasher.update(payload);
}

fn encode_hex(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(LUT[(b >> 4) as usize] as char);
        s.push(LUT[(b & 0x0F) as usize] as char);
    }
    s
}

fn system_time_unix_ns(t: SystemTime) -> Option<i128> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_nanos() as i128)
}

fn resolve_sequence_files(pattern: &Path) -> CoreResult<Option<Vec<PathBuf>>> {
    let Some(file_name) = pattern.file_name().and_then(|s| s.to_str()) else {
        return Ok(None);
    };
    let Some(pct) = file_name.find('%') else {
        return Ok(None);
    };
    let rest = &file_name[pct + 1..];
    let Some(d_pos) = rest.find('d') else {
        return Ok(None);
    };
    let width_str = &rest[..d_pos];
    if width_str.is_empty() || !width_str.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    let prefix = &file_name[..pct];
    let suffix = &rest[d_pos + 1..];
    let parent = pattern.parent().unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Ok(Some(Vec::new()));
    }

    let mut matches = Vec::new();
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if let Some(name) = p.file_name().and_then(|s| s.to_str())
            && name.starts_with(prefix)
            && name.ends_with(suffix)
        {
            let mid = &name[prefix.len()..name.len() - suffix.len()];
            if !mid.is_empty() && mid.bytes().all(|b| b.is_ascii_digit()) {
                matches.push(p);
            }
        }
    }
    matches.sort();
    Ok(Some(matches))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> CoreResult<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color_graph::{ColorNodeKind, Grade, NodeGraph};
    use crate::ids::{BinId, GradeId};
    use crate::project::ColorScience;
    use crate::time::FrameRange;

    fn temp_test_dir(name: &str) -> CoreResult<PathBuf> {
        let dir =
            std::env::temp_dir().join(format!("umbra_cache_test_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn fingerprint_survives_move_and_relinks_with_proxy() -> CoreResult<()> {
        let root = temp_test_dir("move_relink")?;
        let orig_dir = root.join("src_a");
        let moved_dir = root.join("src_b/nested");
        let cache = CacheLayout::new(root.join("cache"));
        fs::create_dir_all(&orig_dir)?;
        fs::create_dir_all(&moved_dir)?;
        cache.ensure_dirs()?;

        // Create > 2 MiB file so both first and last 1 MiB regions are exercised.
        let src_file = orig_dir.join("camera_A001.mov");
        let payload_len = 2 * FINGERPRINT_CHUNK_BYTES + 1234;
        let mut payload = vec![0x3Au8; payload_len];
        payload[7] = 0x99;
        payload[payload_len - 5] = 0xC1;
        fs::write(&src_file, &payload)?;

        let fp_orig = compute_file_fingerprint(&src_file)?;
        let expected_proxy = cache.proxy_path(&fp_orig.sha256);
        fs::write(&expected_proxy, b"DUMMY_PRORES_PROXY")?;

        // Move and rename file to another folder.
        let moved_file = moved_dir.join("camera_renamed.mov");
        fs::rename(&src_file, &moved_file)?;

        let mut items = vec![MediaItem {
            id: MediaId::new(),
            kind: crate::project::MediaKind::Video,
            path: src_file.to_string_lossy().into_owned(),
            name: "camera_A001".to_owned(),
            metadata: Default::default(),
            proxy_path: None,
            waveform_cache: None,
            fingerprint: Some(fp_orig.clone()),
            bin: BinId::new(),
        }];

        // Resolve proxy while item already uses cache lookup by fingerprint.
        let res_proxy = resolve_decode_source(
            &items[0],
            ProxyMode::PreferProxies,
            DecodeUsage::Playback,
            &cache,
        );
        assert!(res_proxy.using_proxy);
        assert_eq!(res_proxy.path, expected_proxy);

        // Relink offline original across nested folders even after rename.
        let report = relink_moved_originals(
            &mut items,
            &[moved_dir.parent().unwrap_or(&moved_dir)],
            &cache,
        )?;
        assert_eq!(report.relinked_items, vec![items[0].id]);
        assert_eq!(report.reattached_proxies, vec![items[0].id]);
        assert!(report.still_offline.is_empty());
        assert_eq!(PathBuf::from(&items[0].path), moved_file);
        assert_eq!(items[0].proxy_path.as_deref().map(PathBuf::from), Some(expected_proxy.clone()));

        // Deliver render ignores proxies unless explicitly requested.
        let res_deliver = resolve_decode_source(
            &items[0],
            ProxyMode::PreferProxies,
            DecodeUsage::Deliver { use_proxies: false },
            &cache,
        );
        assert!(!res_deliver.using_proxy);
        assert_eq!(res_deliver.path, moved_file);

        // Modifying a byte in the tail alters the SHA-256 fingerprint immediately.
        let mut modified = payload;
        let tail_idx = modified.len() - 5;
        modified[tail_idx] ^= 0xFF;
        fs::write(&moved_file, &modified)?;
        let fp_mod = compute_file_fingerprint(&moved_file)?;
        assert_ne!(fp_orig.sha256, fp_mod.sha256);

        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn thumb_and_waveform_roundtrip_and_lru_prune() -> CoreResult<()> {
        let root = temp_test_dir("thumb_peak")?;
        let cache = CacheLayout::new(root.join("cache"));
        cache.ensure_dirs()?;

        let thumb = ThumbnailCacheEntry { width: 4, height: 2, rgba8: vec![42u8; 4 * 2 * 4] };
        let t_path = cache.thumbnail_path("abc123", 12, 4, 2);
        thumb.save_atomic(&t_path)?;
        let loaded = ThumbnailCacheEntry::load(&t_path)?;
        assert_eq!(loaded, thumb);

        // 1024 stereo frames: ch0 ramp [-0.5, 0.5], ch1 inverted.
        let frames = 1024usize;
        let mut planar = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let v = -0.5 + (i as f32) / (frames as f32);
            planar[i] = v;
            planar[frames + i] = -v;
        }
        let peaks = WaveformPeaks::compute_from_planar(&planar, frames, 2, 48_000, 256)?;
        assert_eq!(peaks.bins.len(), 8);
        let p_path = cache.waveform_path("abc123", 256);
        peaks.save_atomic(&p_path)?;
        let loaded_peaks = WaveformPeaks::load(&p_path)?;
        assert_eq!(loaded_peaks, peaks);

        // Prune thumbnails down to 0 bytes -> file removed cleanly.
        let freed = prune_cache_dir_lru(&cache.thumbs_dir(), 0)?;
        assert!(freed >= 16);
        assert!(!t_path.exists());

        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn render_cache_key_tracks_every_pixel_affecting_input() -> CoreResult<()> {
        let mut project = Project::new("RenderKeyTest");
        let media_id = MediaId::new();
        project.media_pool.items.push(MediaItem {
            id: media_id,
            kind: crate::project::MediaKind::Video,
            path: "/a/clip.mov".to_owned(),
            name: "clip".to_owned(),
            metadata: Default::default(),
            proxy_path: None,
            waveform_cache: None,
            fingerprint: Some(MediaFingerprint {
                byte_len: 4096,
                modified_unix_ns: Some(100),
                sha256: "deadbeef".to_owned(),
            }),
            bin: BinId::new(),
        });

        let mut clip =
            Clip::new("clip", ClipSource::Media(media_id), FrameRange { start: 0, duration: 24 });
        let mut grade = Grade {
            id: GradeId::new(),
            versions: vec![("Version 1".to_owned(), NodeGraph::default_clip_graph())],
            active_version: 0,
            bypass: false,
        };

        let base = RenderCacheKey::compute_for_clip(
            &project,
            &clip,
            5,
            5,
            PlaybackResolution::Full,
            &[&grade],
            &[("show.cube", "lut_v1")],
        )?;

        // Changing media path (simulating moved original with same SHA-256) preserves key!
        project.media_pool.items[0].path = "/moved/clip.mov".to_owned();
        let moved = RenderCacheKey::compute_for_clip(
            &project,
            &clip,
            5,
            5,
            PlaybackResolution::Full,
            &[&grade],
            &[("show.cube", "lut_v1")],
        )?;
        assert_eq!(base, moved);

        // Changing resolution invalidates key.
        project.settings.timeline_width = 1920;
        let res_changed = RenderCacheKey::compute_for_clip(
            &project,
            &clip,
            5,
            5,
            PlaybackResolution::Full,
            &[&grade],
            &[("show.cube", "lut_v1")],
        )?;
        assert_ne!(base, res_changed);
        project.settings.timeline_width = 3840;

        // Changing colour science invalidates key.
        project.settings.color_science = ColorScience::AcesCct;
        let cs_changed = RenderCacheKey::compute_for_clip(
            &project,
            &clip,
            5,
            5,
            PlaybackResolution::Full,
            &[&grade],
            &[("show.cube", "lut_v1")],
        )?;
        assert_ne!(base, cs_changed);
        project.settings.color_science = ColorScience::UmbraManaged;

        // Changing clip opacity invalidates key.
        clip.opacity = 0.5;
        let op_changed = RenderCacheKey::compute_for_clip(
            &project,
            &clip,
            5,
            5,
            PlaybackResolution::Full,
            &[&grade],
            &[("show.cube", "lut_v1")],
        )?;
        assert_ne!(base, op_changed);
        clip.opacity = 1.0;

        // Changing LUT hash or grade invalidates key.
        let lut_changed = RenderCacheKey::compute_for_clip(
            &project,
            &clip,
            5,
            5,
            PlaybackResolution::Full,
            &[&grade],
            &[("show.cube", "lut_v2")],
        )?;
        assert_ne!(base, lut_changed);

        if let ColorNodeKind::Corrector(c) = &mut grade.versions[0].1.nodes[1].kind {
            c.primaries.contrast = 1.25;
        }
        let grade_changed = RenderCacheKey::compute_for_clip(
            &project,
            &clip,
            5,
            5,
            PlaybackResolution::Full,
            &[&grade],
            &[("show.cube", "lut_v1")],
        )?;
        assert_ne!(base, grade_changed);

        // MemoryRenderCache evicts oldest entry beyond max_bytes.
        let mut lru = MemoryRenderCache::new(8);
        lru.insert(base, vec![1, 2, 3, 4]);
        lru.insert(lut_changed, vec![5, 6, 7, 8]);
        assert!(lru.get(&base).is_some()); // promotes `base`
        lru.insert(grade_changed, vec![9, 10, 11, 12]);
        assert!(lru.get(&base).is_some());
        assert!(lru.get(&lut_changed).is_none());
        assert_eq!(lru.used_bytes(), 8);

        Ok(())
    }
}
