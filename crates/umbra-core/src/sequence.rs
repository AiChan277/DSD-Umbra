//! Image sequence pattern detection, resolution, and gap reporting (`EMAD §2.3`, `M2-08`).
//!
//! Supports printf zero-padded patterns (`frame_%04d.png`), hash patterns (`frame_####.exr`),
//! single-member path expansion (`frame_0001.png`), and folder-wide auto-discovery.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::CoreResult;

/// Supported image-sequence file extensions for folder auto-discovery (lowercase, without dot).
const SEQUENCE_IMAGE_EXTENSIONS: &[&str] = &["png", "exr", "dpx", "tif", "tiff", "tga", "cin"];

/// Parsed sequence naming pattern (`prefix + padded frame index + suffix`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SequencePattern {
    pub prefix: String,
    pub suffix: String,
    pub pad_width: usize,
}

impl SequencePattern {
    /// Parse an explicit file-name pattern containing `%0Nd`, `%Nd`, or `###...`.
    #[must_use]
    pub fn parse_pattern_name(file_name: &str) -> Option<Self> {
        if let Some(parsed) = parse_printf_pattern(file_name) {
            return Some(parsed);
        }
        parse_hash_pattern(file_name)
    }

    /// Format a frame number into a concrete file name according to `pad_width`.
    #[must_use]
    pub fn format_file_name(&self, frame: u64) -> String {
        if self.pad_width > 1 {
            format!("{}{frame:0width$}{}", self.prefix, self.suffix, width = self.pad_width)
        } else {
            format!("{}{frame}{}", self.prefix, self.suffix)
        }
    }

    /// Format the printf-style name (`prefix%0Ndsuffix`).
    #[must_use]
    pub fn printf_name(&self) -> String {
        format!("{}%0{}d{}", self.prefix, self.pad_width.max(1), self.suffix)
    }

    /// Format the hash-style name (`prefix####suffix`).
    #[must_use]
    pub fn hash_name(&self) -> String {
        let hashes = "#".repeat(self.pad_width.max(1));
        format!("{}{hashes}{}", self.prefix, self.suffix)
    }

    /// Check whether a concrete file name matches this pattern and return `(frame, digit_len)`.
    #[must_use]
    pub fn match_file_name(&self, file_name: &str) -> Option<(u64, usize)> {
        if !file_name.starts_with(&self.prefix) || !file_name.ends_with(&self.suffix) {
            return None;
        }
        let end = file_name.len().checked_sub(self.suffix.len())?;
        if end <= self.prefix.len() {
            return None;
        }
        let mid = &file_name[self.prefix.len()..end];
        if !mid.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if self.pad_width > 1 && mid.len() < self.pad_width {
            return None;
        }
        let frame = mid.parse::<u64>().ok()?;
        Some((frame, mid.len()))
    }
}

/// One resolved frame file inside an image sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequenceFrame {
    pub frame: u64,
    pub path: PathBuf,
}

/// Inclusive range of missing frame indices (`start..=end`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequenceGap {
    pub start: u64,
    pub end: u64,
}

impl SequenceGap {
    /// Number of missing frames covered by this gap.
    #[must_use]
    pub const fn frame_count(self) -> u64 {
        self.end.saturating_sub(self.start) + 1
    }
}

/// Resolved image sequence metadata including sorted frames and missing-frame gap report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageSequenceSpec {
    pub directory: PathBuf,
    pub pattern: SequencePattern,
    pub frames: Vec<SequenceFrame>,
    pub start_frame: u64,
    pub end_frame: u64,
    pub missing_frames: Vec<u64>,
    pub gap_ranges: Vec<SequenceGap>,
}

impl ImageSequenceSpec {
    /// Build a sequence specification from a pattern and discovered `(frame, path)` entries.
    #[must_use]
    pub fn from_frames(
        directory: PathBuf,
        pattern: SequencePattern,
        mut frames: Vec<SequenceFrame>,
    ) -> Self {
        frames.sort_by(|a, b| a.frame.cmp(&b.frame).then_with(|| a.path.cmp(&b.path)));
        let (start_frame, end_frame) = match (frames.first(), frames.last()) {
            (Some(first), Some(last)) => (first.frame, last.frame),
            _ => (0, 0),
        };

        let mut present = BTreeSet::new();
        for f in &frames {
            present.insert(f.frame);
        }

        let mut missing_frames = Vec::new();
        let mut gap_ranges = Vec::new();
        if !present.is_empty() && end_frame > start_frame {
            let mut gap_start: Option<u64> = None;
            for idx in start_frame..=end_frame {
                if !present.contains(&idx) {
                    missing_frames.push(idx);
                    if gap_start.is_none() {
                        gap_start = Some(idx);
                    }
                } else if let Some(s) = gap_start.take() {
                    gap_ranges.push(SequenceGap { start: s, end: idx - 1 });
                }
            }
            if let Some(s) = gap_start {
                gap_ranges.push(SequenceGap { start: s, end: end_frame });
            }
        }

        Self { directory, pattern, frames, start_frame, end_frame, missing_frames, gap_ranges }
    }

    /// Printf-style path (e.g. `dir/shot_%04d.exr`).
    #[must_use]
    pub fn printf_path(&self) -> PathBuf {
        self.directory.join(self.pattern.printf_name())
    }

    /// Hash-style path (e.g. `dir/shot_####.exr`).
    #[must_use]
    pub fn hash_path(&self) -> PathBuf {
        self.directory.join(self.pattern.hash_name())
    }

    /// Expected file path for `frame` whether present on disk or missing.
    #[must_use]
    pub fn expected_frame_path(&self, frame: u64) -> PathBuf {
        self.directory.join(self.pattern.format_file_name(frame))
    }

    /// Existing path on disk for `frame`, or `None` if that frame is a gap.
    #[must_use]
    pub fn existing_frame_path(&self, frame: u64) -> Option<&Path> {
        self.frames
            .binary_search_by_key(&frame, |entry| entry.frame)
            .ok()
            .map(|idx| self.frames[idx].path.as_path())
    }

    /// Whether one or more frames are missing between `start_frame` and `end_frame`.
    #[must_use]
    pub fn has_gaps(&self) -> bool {
        !self.missing_frames.is_empty()
    }

    /// Human-readable summary of sequence completeness or missing frame ranges.
    #[must_use]
    pub fn gap_report(&self) -> String {
        if self.frames.is_empty() {
            return format!("empty sequence ({})", self.pattern.printf_name());
        }
        if self.missing_frames.is_empty() {
            return format!(
                "complete ({} frames, {}..={})",
                self.frames.len(),
                self.start_frame,
                self.end_frame
            );
        }
        let ranges = self
            .gap_ranges
            .iter()
            .map(|g| {
                if g.start == g.end {
                    g.start.to_string()
                } else {
                    format!("{}-{}", g.start, g.end)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "missing {} frames [{}] in {}..={} ({})",
            self.missing_frames.len(),
            ranges,
            self.start_frame,
            self.end_frame,
            self.pattern.printf_name()
        )
    }
}

/// Resolve an explicit `%0Nd` or `####` pattern path into its matching sequence spec.
///
/// Returns `Ok(None)` if `pattern` does not contain a sequence token.
pub fn resolve_sequence_pattern(pattern: &Path) -> CoreResult<Option<ImageSequenceSpec>> {
    let Some(file_name) = pattern.file_name().and_then(|s| s.to_str()) else {
        return Ok(None);
    };
    let Some(parsed) = SequencePattern::parse_pattern_name(file_name) else {
        return Ok(None);
    };

    let parent = match pattern.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    if !parent.is_dir() {
        return Ok(Some(ImageSequenceSpec::from_frames(parent, parsed, Vec::new())));
    }

    let mut frames = Vec::new();
    for entry in fs::read_dir(&parent)? {
        let entry = entry?;
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if let Some(name) = p.file_name().and_then(|s| s.to_str())
            && let Some((frame, _width)) = parsed.match_file_name(name)
        {
            frames.push(SequenceFrame { frame, path: p });
        }
    }

    Ok(Some(ImageSequenceSpec::from_frames(parent, parsed, frames)))
}

/// Resolve an explicit `%0Nd` or `####` pattern path into its sorted frame paths on disk.
///
/// Used by both media inspection (`M2-08`) and fingerprint hashing (`M2-06`).
pub fn resolve_sequence_files(pattern: &Path) -> CoreResult<Option<Vec<PathBuf>>> {
    Ok(resolve_sequence_pattern(pattern)?
        .map(|spec| spec.frames.into_iter().map(|entry| entry.path).collect()))
}

/// Resolve either a pattern path (`shot_%04d.exr` / `shot_####.exr`) or a concrete member
/// frame file path (`shot_1001.exr`) into its [`ImageSequenceSpec`].
pub fn detect_sequence_from_path(path: &Path) -> CoreResult<Option<ImageSequenceSpec>> {
    if let Some(spec) = resolve_sequence_pattern(path)? {
        return Ok(Some(spec));
    }

    let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
        return Ok(None);
    };
    let Some((prefix, _frame, pad_width, suffix)) = parse_member_name(file_name) else {
        return Ok(None);
    };
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let pattern = SequencePattern { prefix, suffix, pad_width };
    if !parent.is_dir() {
        return Ok(Some(ImageSequenceSpec::from_frames(parent, pattern, Vec::new())));
    }

    let mut frames = Vec::new();
    for entry in fs::read_dir(&parent)? {
        let entry = entry?;
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if let Some(name) = p.file_name().and_then(|s| s.to_str())
            && let Some((frame, _)) = pattern.match_file_name(name)
        {
            frames.push(SequenceFrame { frame, path: p });
        }
    }
    Ok(Some(ImageSequenceSpec::from_frames(parent, pattern, frames)))
}

/// Scan `dir` and group image-sequence files (`>= 2` frames sharing `prefix`/`suffix`) into
/// sorted [`ImageSequenceSpec`] entries with computed missing-frame gap reports.
pub fn scan_image_sequences(dir: &Path) -> CoreResult<Vec<ImageSequenceSpec>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }

    #[derive(Default)]
    struct Group {
        min_width: usize,
        frames: Vec<SequenceFrame>,
    }

    let mut groups: BTreeMap<(String, String), Group> = BTreeMap::new();

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() || !is_supported_sequence_extension(&path) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some((prefix, frame, width, suffix)) = parse_member_name(name) else {
            continue;
        };
        let entry = groups.entry((prefix, suffix)).or_default();
        entry.min_width = if entry.min_width == 0 { width } else { entry.min_width.min(width) };
        entry.frames.push(SequenceFrame { frame, path });
    }

    let mut out = Vec::new();
    for ((prefix, suffix), group) in groups {
        if group.frames.len() < 2 {
            continue;
        }
        let pattern = SequencePattern { prefix, suffix, pad_width: group.min_width };
        out.push(ImageSequenceSpec::from_frames(dir.to_path_buf(), pattern, group.frames));
    }
    Ok(out)
}

fn is_supported_sequence_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SEQUENCE_IMAGE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn parse_printf_pattern(file_name: &str) -> Option<SequencePattern> {
    let pct = file_name.find('%')?;
    let rest = &file_name[pct + 1..];
    let d_pos = rest.find('d')?;
    let width_str = &rest[..d_pos];
    if width_str.is_empty() || !width_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let pad_width = width_str.parse::<usize>().ok()?.max(1);
    Some(SequencePattern {
        prefix: file_name[..pct].to_owned(),
        suffix: rest[d_pos + 1..].to_owned(),
        pad_width,
    })
}

fn parse_hash_pattern(file_name: &str) -> Option<SequencePattern> {
    // Match the rightmost contiguous run of '#' before the extension (or inside the stem).
    let hash_end = file_name.rfind('#')? + 1;
    let mut hash_start = hash_end - 1;
    while hash_start > 0 && file_name.as_bytes()[hash_start - 1] == b'#' {
        hash_start -= 1;
    }
    let pad_width = hash_end - hash_start;
    Some(SequencePattern {
        prefix: file_name[..hash_start].to_owned(),
        suffix: file_name[hash_end..].to_owned(),
        pad_width,
    })
}

/// Extract the trailing digit run inside the file stem (`shot_1001.exr` -> `("shot_", 1001, 4, ".exr")`).
fn parse_member_name(file_name: &str) -> Option<(String, u64, usize, String)> {
    let dot_pos = file_name.rfind('.');
    let stem_end = dot_pos.unwrap_or(file_name.len());
    let stem = &file_name[..stem_end];
    let ext = &file_name[stem_end..];

    let bytes = stem.as_bytes();
    let mut digit_start = bytes.len();
    while digit_start > 0 && bytes[digit_start - 1].is_ascii_digit() {
        digit_start -= 1;
    }
    if digit_start == bytes.len() {
        return None;
    }
    let digits = &stem[digit_start..];
    let frame = digits.parse::<u64>().ok()?;
    Some((stem[..digit_start].to_owned(), frame, digits.len(), ext.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_seq_dir(tag: &str) -> CoreResult<PathBuf> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let dir =
            std::env::temp_dir().join(format!("umbra_seq_{tag}_{}_{}", std::process::id(), nanos));
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn parses_printf_and_hash_patterns() -> CoreResult<()> {
        let p = SequencePattern::parse_pattern_name("frame_%04d.png")
            .ok_or_else(|| crate::CoreError::NotFound("printf pattern".to_owned()))?;
        assert_eq!(
            p,
            SequencePattern {
                prefix: "frame_".to_owned(),
                suffix: ".png".to_owned(),
                pad_width: 4
            }
        );
        let h = SequencePattern::parse_pattern_name("plate.####.exr")
            .ok_or_else(|| crate::CoreError::NotFound("hash pattern".to_owned()))?;
        assert_eq!(
            h,
            SequencePattern {
                prefix: "plate.".to_owned(),
                suffix: ".exr".to_owned(),
                pad_width: 4
            }
        );
        assert_eq!(p.format_file_name(42), "frame_0042.png");
        assert_eq!(p.format_file_name(12345), "frame_12345.png");
        assert_eq!(p.match_file_name("frame_0042.png"), Some((42, 4)));
        assert_eq!(p.match_file_name("frame_42.png"), None);
        Ok(())
    }

    #[test]
    fn detects_sequences_overflow_digits_and_gap_ranges() -> CoreResult<()> {
        let dir = temp_seq_dir("gaps")?;
        for f in [1001u64, 1002, 1004, 1005, 1009, 1010] {
            fs::write(dir.join(format!("shot_{f:04}.exr")), b"exr")?;
        }
        // Unrelated sequence in same folder must stay distinct.
        for f in [0u64, 1, 2] {
            fs::write(dir.join(format!("bg_{f:04}.png")), b"png")?;
        }
        // Standalone frame (count == 1) must not appear as a multi-frame sequence.
        fs::write(dir.join("still_0001.png"), b"png")?;

        let found = scan_image_sequences(&dir)?;
        assert_eq!(found.len(), 2);

        let bg = &found[0];
        assert_eq!(bg.pattern.printf_name(), "bg_%04d.png");
        assert!(!bg.has_gaps());
        assert_eq!(bg.frames.len(), 3);

        let shot = &found[1];
        assert_eq!(shot.pattern.printf_name(), "shot_%04d.exr");
        assert_eq!(shot.start_frame, 1001);
        assert_eq!(shot.end_frame, 1010);
        assert_eq!(shot.missing_frames, vec![1003, 1006, 1007, 1008]);
        assert_eq!(
            shot.gap_ranges,
            vec![SequenceGap { start: 1003, end: 1003 }, SequenceGap { start: 1006, end: 1008 }]
        );
        assert!(shot.has_gaps());
        assert!(shot.gap_report().contains("missing 4 frames [1003, 1006-1008]"));
        assert!(shot.existing_frame_path(1001).is_some());
        assert!(shot.existing_frame_path(1003).is_none());

        // Resolving via hash pattern or member path reproduces the exact same spec.
        let by_hash = resolve_sequence_pattern(&dir.join("shot_####.exr"))?
            .ok_or_else(|| crate::CoreError::NotFound("hash seq".to_owned()))?;
        assert_eq!(by_hash.missing_frames, shot.missing_frames);
        let by_member = detect_sequence_from_path(&dir.join("shot_1001.exr"))?
            .ok_or_else(|| crate::CoreError::NotFound("member seq".to_owned()))?;
        assert_eq!(by_member.frames.len(), 6);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
