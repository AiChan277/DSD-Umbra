//! Licence-gated camera formats (`docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` 3.6, task M3-18).
//!
//! These formats decode only through the camera maker's SDK under a licence (R-18). Umbra
//! recognises them from public container information (extension, QuickTime sample entry FourCC,
//! MXF essence container label) and never reads their essence.

use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// A camera format Umbra cannot decode without the owner's licensed SDK.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GatedFormat {
    BlackmagicRaw,
    Arriraw,
    Arricore,
    RedcodeRaw,
    NikonNRaw,
    CanonCinemaRawLight,
}

impl GatedFormat {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::BlackmagicRaw => "Blackmagic RAW",
            Self::Arriraw => "ARRIRAW",
            Self::Arricore => "ARRICORE",
            Self::RedcodeRaw => "REDCODE RAW",
            Self::NikonNRaw => "Nikon N-RAW",
            Self::CanonCinemaRawLight => "Canon Cinema RAW Light",
        }
    }

    #[must_use]
    pub fn owner(self) -> &'static str {
        match self {
            Self::BlackmagicRaw => "Blackmagic Design",
            Self::Arriraw | Self::Arricore => "ARRI",
            Self::RedcodeRaw => "RED Digital Cinema",
            Self::NikonNRaw => "Nikon",
            Self::CanonCinemaRawLight => "Canon",
        }
    }

    #[must_use]
    pub fn sdk(self) -> &'static str {
        match self {
            Self::BlackmagicRaw => "Blackmagic RAW SDK",
            Self::Arriraw | Self::Arricore => "ARRI Image SDK",
            Self::RedcodeRaw => "R3D SDK",
            Self::NikonNRaw => "N-RAW SDK",
            Self::CanonCinemaRawLight => "Cinema RAW Development SDK",
        }
    }

    /// The user-facing message of EMAD 3.6 for the clip file `file_name`.
    #[must_use]
    pub fn message(self, file_name: &str) -> String {
        format!(
            "Cannot open \"{file_name}\". This clip is {}. Decoding it needs the {}, licensed from \
             {}, and this copy of DSD Umbra has no licensed SDK installed. Support the creator of \
             DSD Umbra to help license this format for a future version. Until then, convert the \
             clip to ProRes or DNxHR with the camera maker's own software and relink it.",
            self.name(),
            self.sdk(),
            self.owner()
        )
    }
}

/// The gated format of the file at `path`, `None` for every other file (including unreadable
/// ones: the FFmpeg probe reports those).
#[must_use]
pub fn detect(path: &Path) -> Option<GatedFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "braw" => Some(GatedFormat::BlackmagicRaw),
        "ari" => Some(GatedFormat::Arriraw),
        "r3d" => Some(GatedFormat::RedcodeRaw),
        "nev" => Some(GatedFormat::NikonNRaw),
        "crm" => Some(GatedFormat::CanonCinemaRawLight),
        "mov" | "mp4" | "m4v" => {
            let mut f = std::fs::File::open(path).ok()?;
            quicktime_has_sample_entry(&mut f, &BRAW_FOURCCS).then_some(GatedFormat::BlackmagicRaw)
        }
        "mxf" => mxf_gated(&mut std::fs::File::open(path).ok()?),
        _ => None,
    }
}

/// Blackmagic RAW sample entry FourCCs seen in real clips (one per compression setting); a clip
/// with another one is still caught by its `.braw` extension.
const BRAW_FOURCCS: [[u8; 4]; 3] = [*b"brvo", *b"brlt", *b"brpx"];

/// Largest `moov` read into memory; real ones are well under 1 MiB per hour of footage.
const MAX_MOOV: u64 = 64 << 20;

/// Whether the first `stsd` sample entry of any track in the file's `moov` has a FourCC in `want`.
fn quicktime_has_sample_entry(f: &mut (impl Read + Seek), want: &[[u8; 4]]) -> bool {
    let Ok(len) = f.seek(SeekFrom::End(0)) else { return false };
    let mut pos = 0u64;
    while pos + 8 <= len {
        let mut h = [0u8; 16];
        if f.seek(SeekFrom::Start(pos)).is_err() || f.read_exact(&mut h[..8]).is_err() {
            return false;
        }
        let (size, hdr) = match u32::from_be_bytes([h[0], h[1], h[2], h[3]]) {
            0 => (len - pos, 8),
            1 => {
                if f.read_exact(&mut h[8..]).is_err() {
                    return false;
                }
                (u64::from_be_bytes([h[8], h[9], h[10], h[11], h[12], h[13], h[14], h[15]]), 16)
            }
            s => (u64::from(s), 8),
        };
        if size < hdr {
            return false;
        }
        if &h[4..8] == b"moov" {
            let body = size - hdr;
            if body > MAX_MOOV {
                return false;
            }
            let mut buf = vec![0u8; body as usize];
            return f.read_exact(&mut buf).is_ok() && atoms_have_entry(&buf, want);
        }
        pos += size;
    }
    false
}

fn atoms_have_entry(mut buf: &[u8], want: &[[u8; 4]]) -> bool {
    while buf.len() >= 8 {
        let size = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        if size < 8 || size > buf.len() {
            return false;
        }
        let (typ, body) = (&buf[4..8], &buf[8..size]);
        let hit = match typ {
            b"trak" | b"mdia" | b"minf" | b"stbl" => atoms_have_entry(body, want),
            // stsd: version/flags (4), entry count (4), then entries of size (4) + FourCC (4).
            b"stsd" => body.get(12..16).is_some_and(|c| want.iter().any(|w| c == w)),
            _ => false,
        };
        if hit {
            return true;
        }
        buf = &buf[size..];
    }
    false
}

/// MXF header partition pack key without its last three bytes (kind, status, reserved).
const MXF_PARTITION: [u8; 13] =
    [0x06, 0x0E, 0x2B, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0D, 0x01, 0x02, 0x01, 0x01];

/// ARRIRAW (SMPTE RDD 54 Table 2) or ARRICORE (RDD 61 Table 2) from the essence container labels
/// of the header partition pack (SMPTE ST 377-1); the label version byte is ignored.
fn mxf_gated(f: &mut impl Read) -> Option<GatedFormat> {
    let mut b = vec![0u8; 64 << 10];
    let n = f.read(&mut b).ok()?;
    let b = &b[..n];
    if b.get(..13)? != MXF_PARTITION || *b.get(13)? != 0x02 {
        return None;
    }
    let first = *b.get(16)?;
    let (len, value) = if first & 0x80 == 0 {
        (usize::from(first), 17)
    } else {
        let k = usize::from(first & 0x7F);
        let len = b.get(17..17 + k)?.iter().fold(0usize, |a, &x| (a << 8) | usize::from(x));
        (len, 17 + k)
    };
    let v = b.get(value..value + len)?;
    // Fixed fields up to the operational pattern take 80 bytes; then the batch header.
    let batch = v.get(80..88)?;
    let count = u32::from_be_bytes([batch[0], batch[1], batch[2], batch[3]]) as usize;
    let item = u32::from_be_bytes([batch[4], batch[5], batch[6], batch[7]]) as usize;
    if item != 16 {
        return None;
    }
    (0..count).find_map(|i| {
        let ul = v.get(88 + i * 16..104 + i * 16)?;
        match (&ul[..7], &ul[8..14]) {
            (p, [0x0D, 0x01, 0x03, 0x01, 0x02, 0x22]) if p == ESSENCE_LABEL => {
                Some(GatedFormat::Arriraw)
            }
            (p, [0x0D, 0x01, 0x03, 0x01, 0x02, 0x27]) if p == ESSENCE_LABEL => {
                Some(GatedFormat::Arricore)
            }
            _ => None,
        }
    })
}

/// First seven bytes of an SMPTE label UL (registry 04, labels).
const ESSENCE_LABEL: [u8; 7] = [0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    fn atom(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(typ);
        v.extend_from_slice(body);
        v
    }

    /// `wide` + `mdat` + `moov` with one video track whose sample entry is `fourcc`, laid out like
    /// the Blackmagic sample clips (moov at the end).
    pub(crate) fn quicktime(fourcc: &[u8; 4]) -> Vec<u8> {
        let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stsd.extend(atom(fourcc, &[0; 8]));
        let stbl = atom(b"stbl", &atom(b"stsd", &stsd));
        let trak = atom(b"trak", &atom(b"mdia", &atom(b"minf", &stbl)));
        let mut f = atom(b"wide", &[]);
        f.extend(atom(b"mdat", &[0; 32]));
        f.extend(atom(b"moov", &trak));
        f
    }

    /// Header partition pack with the given essence container labels (byte 14 varies).
    pub(crate) fn mxf(containers: &[u8]) -> Vec<u8> {
        let mut v = vec![0u8; 80];
        v.extend((containers.len() as u32).to_be_bytes());
        v.extend(16u32.to_be_bytes());
        for &c in containers {
            v.extend([0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01, 0x0D]);
            v.extend([0x0D, 0x01, 0x03, 0x01, 0x02, c, 0x01, 0x00]);
        }
        let mut f = MXF_PARTITION.to_vec();
        f.extend([0x02, 0x04, 0x00, 0x83, 0x00, 0x00, v.len() as u8]);
        f.extend(v);
        f
    }

    #[test]
    fn quicktime_sample_entry_identifies_braw() {
        assert!(quicktime_has_sample_entry(&mut Cursor::new(quicktime(b"brvo")), &BRAW_FOURCCS));
        assert!(!quicktime_has_sample_entry(&mut Cursor::new(quicktime(b"apch")), &BRAW_FOURCCS));
        assert!(!quicktime_has_sample_entry(&mut Cursor::new(vec![0u8; 3]), &BRAW_FOURCCS));
    }

    #[test]
    fn mxf_essence_container_identifies_arri() {
        // 0x7F generic multiple wrappings and 0x26 ISXD sit beside ARRIRAW in the ALEXA 35 sample.
        let alexa = mxf(&[0x7F, 0x22, 0x26]);
        assert_eq!(mxf_gated(&mut Cursor::new(alexa)), Some(GatedFormat::Arriraw));
        assert_eq!(mxf_gated(&mut Cursor::new(mxf(&[0x27]))), Some(GatedFormat::Arricore));
        // DNxHD/DNxUncompressed (0x1E) and an empty file are not gated.
        assert_eq!(mxf_gated(&mut Cursor::new(mxf(&[0x1E]))), None);
        assert_eq!(mxf_gated(&mut Cursor::new(Vec::new())), None);
    }

    #[test]
    fn message_names_format_sdk_and_owner() {
        let m = GatedFormat::BlackmagicRaw.message("A001_C003.braw");
        assert!(m.starts_with("Cannot open \"A001_C003.braw\". This clip is Blackmagic RAW."));
        assert!(m.contains("Blackmagic RAW SDK, licensed from Blackmagic Design"));
        assert!(m.contains("Support the creator of DSD Umbra"));
        assert!(!m.contains("paid"));
    }

    /// Detection on the real sample files when `UMBRA_GATED_SAMPLES` lists them (files or folders,
    /// separated like `PATH`); unset on CI, where the header fixtures above stand in.
    #[test]
    fn real_samples_when_available() {
        let Some(list) = std::env::var_os("UMBRA_GATED_SAMPLES") else {
            eprintln!("SKIPPED proprietary sample test (UMBRA_GATED_SAMPLES unset)");
            return;
        };
        let mut found = 0;
        let mut stack: Vec<_> = std::env::split_paths(&list).collect();
        while let Some(p) = stack.pop() {
            if p.is_dir() {
                stack.extend(
                    std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()),
                );
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("braw")) {
                let mut f = std::fs::File::open(&p).ok();
                let hit = f.as_mut().is_some_and(|f| quicktime_has_sample_entry(f, &BRAW_FOURCCS));
                assert!(hit, "{} has no brvo sample entry", p.display());
                found += 1;
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("mxf")) {
                assert_eq!(detect(&p), Some(GatedFormat::Arriraw), "{}", p.display());
                found += 1;
            }
        }
        assert!(found > 0, "UMBRA_GATED_SAMPLES holds no .braw or ARRIRAW .mxf");
    }
}
