//! Per-adapter hardware video codec matrix probing and driver-keyed disk caching
//! (`EMAD §7.6`, `ARCH §9.4`, `M2-10`, `VG-HW-001`).

use std::fmt;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use umbra_ffi::{
    AdapterCodecReport, AdapterProbeTarget, FfiError, HardwareCodecEntry, Status,
    dxgi_query_adapter_memory, media_backend_info, probe_adapter_codecs,
};
use umbra_gpu::device::{AdapterSummary, GpuBackend, enumerate_adapters};

const CODEC_CACHE_SCHEMA: u32 = 1;

/// Error returned when probing hardware video codecs fails.
#[derive(Debug)]
pub enum CodecProbeError {
    Unsupported(String),
    Failed(String),
}

impl fmt::Display for CodecProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(s) | Self::Failed(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for CodecProbeError {}

/// JSON-serializable hardware codec matrix entry (`M2-10`, `EMAD §7.6`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareCodecEntryJson {
    pub codec_key: String,
    pub label: String,
    pub codec: String,
    pub profile: String,
    pub bit_depth: u8,
    pub chroma: String,
    pub decode_supported: bool,
    pub decode_backend: String,
    pub decode_max_width: u32,
    pub decode_max_height: u32,
    pub encode_supported: bool,
    pub encode_backend: String,
    pub encode_max_width: u32,
    pub encode_max_height: u32,
    pub session_limit: u32,
    pub session_limit_open_ended: bool,
    pub zero_copy_surface_types: Vec<String>,
    pub notes: String,
}

impl From<HardwareCodecEntry> for HardwareCodecEntryJson {
    fn from(e: HardwareCodecEntry) -> Self {
        Self {
            codec_key: e.codec_key,
            label: e.label,
            codec: e.codec,
            profile: e.profile,
            bit_depth: e.bit_depth,
            chroma: e.chroma,
            decode_supported: e.decode_supported,
            decode_backend: e.decode_backend,
            decode_max_width: e.decode_max_width,
            decode_max_height: e.decode_max_height,
            encode_supported: e.encode_supported,
            encode_backend: e.encode_backend,
            encode_max_width: e.encode_max_width,
            encode_max_height: e.encode_max_height,
            session_limit: e.session_limit,
            session_limit_open_ended: e.session_limit_open_ended,
            zero_copy_surface_types: e.zero_copy_surface_types,
            notes: e.notes,
        }
    }
}

/// JSON-serializable per-adapter hardware codec report (also persisted as disk cache).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterCodecReportJson {
    pub schema_version: u32,
    pub adapter_index: usize,
    pub name: String,
    pub vendor_name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub luid: i64,
    pub dxgi_adapter_index: u32,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub ffmpeg_version: String,
    pub is_warp: bool,
    pub cached: bool,
    pub entries: Vec<HardwareCodecEntryJson>,
}

/// Top-level JSON document emitted by `umbra-app --info --codecs --json` (`VG-HW-001`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodecProbeReportJson {
    pub schema_version: u32,
    pub ffmpeg_enabled: bool,
    pub ffmpeg_version: String,
    pub ffmpeg_configure: String,
    pub gpl_free: bool,
    pub hw_decoders: Vec<String>,
    pub hw_encoders: Vec<String>,
    pub cache_dir: String,
    pub adapters: Vec<AdapterCodecReportJson>,
}

/// Resolve the driver-keyed probe cache directory (`UMBRA_CODEC_CACHE_DIR` or user local data).
#[must_use]
pub fn default_codec_cache_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("UMBRA_CODEC_CACHE_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA")
        && !local.is_empty()
    {
        return PathBuf::from(local).join("DSD-Umbra").join("cache").join("codec_probe");
    }
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("dsd-umbra").join("codec_probe");
    }
    std::env::temp_dir().join("dsd-umbra-codec-probe")
}

/// Build the adapter + driver string signature used for probing and cache invalidation.
#[must_use]
pub fn adapter_driver_string(s: &AdapterSummary) -> String {
    if s.driver_info.is_empty() {
        s.driver.clone()
    } else {
        format!("{} ({})", s.driver, s.driver_info)
    }
}

/// Probe all enumerated GPU adapters (`M2-10`), using or populating the adapter+driver cache.
pub fn probe_all_adapters_with_cache(
    cache_dir_override: Option<&Path>,
) -> Result<CodecProbeReportJson, CodecProbeError> {
    let media = media_backend_info();
    if !media.ffmpeg_enabled {
        return Err(CodecProbeError::Unsupported(
            "hardware codec probe requires UMBRA_WITH_FFMPEG=ON (M2-10)".to_owned(),
        ));
    }

    let cache_dir = cache_dir_override.map_or_else(default_codec_cache_dir, PathBuf::from);
    let adapters = enumerate_adapters(GpuBackend::Auto);
    let mut reports = Vec::with_capacity(adapters.len());

    for summary in &adapters {
        let rep =
            probe_single_adapter_cached(summary, &media.ffmpeg_version, Some(cache_dir.as_path()))?;
        reports.push(rep);
    }

    let gpl_free = !media.ffmpeg_configure.contains("--enable-gpl")
        && !media.ffmpeg_configure.contains("--enable-nonfree");

    Ok(CodecProbeReportJson {
        schema_version: CODEC_CACHE_SCHEMA,
        ffmpeg_enabled: media.ffmpeg_enabled,
        ffmpeg_version: media.ffmpeg_version,
        ffmpeg_configure: media.ffmpeg_configure,
        gpl_free,
        hw_decoders: media.hw_decoders,
        hw_encoders: media.hw_encoders,
        cache_dir: cache_dir.to_string_lossy().into_owned(),
        adapters: reports,
    })
}

/// Look up a cached per-adapter probe report on disk without spawning any GPU/FFmpeg probe.
#[must_use]
pub fn try_read_cached_adapter_report(
    summary: &AdapterSummary,
    ffmpeg_version: &str,
    cache_dir: &Path,
) -> Option<AdapterCodecReportJson> {
    let backend = format!("{:?}", summary.backend);
    let driver = adapter_driver_string(summary);
    let path = codec_cache_file_path(
        cache_dir,
        summary.vendor,
        summary.device,
        &backend,
        &driver,
        ffmpeg_version,
    );
    let text = fs::read_to_string(path).ok()?;
    let mut cached = serde_json::from_str::<AdapterCodecReportJson>(&text).ok()?;
    if cached.schema_version == CODEC_CACHE_SCHEMA
        && cached.vendor_id == summary.vendor
        && cached.device_id == summary.device
        && cached.backend == backend
        && cached.driver == driver
        && cached.ffmpeg_version == ffmpeg_version
    {
        cached.adapter_index = summary.index;
        cached.cached = true;
        return Some(cached);
    }
    None
}

/// Non-blocking cache lookup for the currently active GPU adapter in the GUI (`M2-11`).
#[must_use]
pub fn try_read_cached_adapter_report_for_active(
    summary: &AdapterSummary,
) -> Option<AdapterCodecReportJson> {
    let media = media_backend_info();
    if !media.ffmpeg_enabled {
        return None;
    }
    let cache_dir = default_codec_cache_dir();
    try_read_cached_adapter_report(summary, &media.ffmpeg_version, &cache_dir)
}

/// Probe a single adapter (`AdapterSummary`), checking and updating the adapter+driver cache.
pub fn probe_single_adapter_cached(
    summary: &AdapterSummary,
    ffmpeg_version: &str,
    cache_dir: Option<&Path>,
) -> Result<AdapterCodecReportJson, CodecProbeError> {
    let dxgi = dxgi_query_adapter_memory(summary.vendor, summary.device, &summary.name);
    let backend = format!("{:?}", summary.backend);
    let driver = adapter_driver_string(summary);
    let cache_path = cache_dir.map(|d| {
        codec_cache_file_path(d, summary.vendor, summary.device, &backend, &driver, ffmpeg_version)
    });

    if let Some(dir) = cache_dir
        && let Some(cached) = try_read_cached_adapter_report(summary, ffmpeg_version, dir)
    {
        return Ok(cached);
    }

    let target = AdapterProbeTarget {
        vendor_id: summary.vendor,
        device_id: summary.device,
        luid: if dxgi.found { dxgi.luid } else { 0 },
        dxgi_adapter_index: if dxgi.found { dxgi.adapter_index } else { 0 },
        name: summary.name.clone(),
        backend: backend.clone(),
        driver: driver.clone(),
        is_warp: summary.is_warp,
    };

    let native: AdapterCodecReport = probe_adapter_codecs(&target).map_err(|e| match e {
        FfiError::Native { status: Status::Unsupported, message } => {
            CodecProbeError::Unsupported(message)
        }
        other => CodecProbeError::Failed(other.to_string()),
    })?;

    let report = AdapterCodecReportJson {
        schema_version: CODEC_CACHE_SCHEMA,
        adapter_index: summary.index,
        name: summary.name.clone(),
        vendor_name: summary.vendor_name.to_owned(),
        vendor_id: summary.vendor,
        device_id: summary.device,
        luid: native.luid,
        dxgi_adapter_index: target.dxgi_adapter_index,
        backend,
        device_type: format!("{:?}", summary.device_type),
        driver,
        ffmpeg_version: ffmpeg_version.to_owned(),
        is_warp: summary.is_warp,
        cached: false,
        entries: native.entries.into_iter().map(HardwareCodecEntryJson::from).collect(),
    };

    if let Some(ref path) = cache_path
        && let Ok(json_text) = serde_json::to_string_pretty(&report)
    {
        let _ = write_cache_atomic(path, json_text.as_bytes());
    }

    Ok(report)
}

fn codec_cache_file_path(
    cache_dir: &Path,
    vendor_id: u32,
    device_id: u32,
    backend: &str,
    driver: &str,
    ffmpeg_version: &str,
) -> PathBuf {
    let key = format!(
        "{vendor_id:04x}_{device_id:04x}_{}_{}_{}_v{CODEC_CACHE_SCHEMA}.json",
        sanitize_token(backend),
        sanitize_token(driver),
        sanitize_token(ffmpeg_version)
    );
    cache_dir.join(key)
}

fn sanitize_token(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(64));
    for ch in s.chars() {
        if out.len() >= 64 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '.' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() { "_".to_owned() } else { out }
}

fn write_cache_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    use umbra_gpu::device::enumerate_adapters;

    fn temp_cache_dir(tag: &str) -> std::io::Result<PathBuf> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let d = std::env::temp_dir().join(format!(
            "umbra_codec_cache_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&d)?;
        Ok(d)
    }

    #[test]
    fn codec_probe_caches_by_adapter_and_driver_version() -> Result<(), Box<dyn std::error::Error>>
    {
        if !media_backend_info().ffmpeg_enabled {
            assert!(matches!(
                probe_all_adapters_with_cache(None),
                Err(CodecProbeError::Unsupported(_))
            ));
            return Ok(());
        }
        let cache = temp_cache_dir("driver_inv")?;
        let media = media_backend_info();
        let adapters = enumerate_adapters(GpuBackend::Auto);
        assert!(!adapters.is_empty());
        let target = adapters[0].clone();

        let first = probe_single_adapter_cached(&target, &media.ffmpeg_version, Some(&cache))?;
        assert!(!first.cached, "first probe must bypass empty cache");

        let second = probe_single_adapter_cached(&target, &media.ffmpeg_version, Some(&cache))?;
        assert!(second.cached, "second probe must hit cache");
        assert_eq!(second.entries, first.entries);

        // Driver-version change invalidates only matching cache key.
        let mut modified = target;
        modified.driver = "999.999.invalidated".to_owned();
        let invalidated =
            probe_single_adapter_cached(&modified, &media.ffmpeg_version, Some(&cache))?;
        assert!(!invalidated.cached, "changing driver string must force a fresh probe");

        // Changing FFmpeg version also invalidates the cache key.
        let ffmpeg_invalidated =
            probe_single_adapter_cached(&modified, "libavformat 0.0.0-invalid", Some(&cache))?;
        assert!(!ffmpeg_invalidated.cached, "changing ffmpeg version must miss cache");

        let _ = fs::remove_dir_all(&cache);
        Ok(())
    }
}
