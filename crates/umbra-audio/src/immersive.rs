//! Studio parity immersive audio helper prototypes (`UMBRA-SPEC-STUDIO` §1.4; M8-19, M8-20 open rebuild).
//!
//! Partial 2D VBAP panning, B-chain struct, ADM XML stub, and dialogue matcher math; Dolby Atmos
//! & Auro-3D renderers remain licence-gated (`R-18`, `STATUS.md`).

use std::fmt::Write as _;

/// M8-19: Channel-based immersive bus formats (`22.2` NHK & `9.1.6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImmersiveLayout {
    Stereo,
    Surround51,
    Surround71,
    Bed916,
    Nhk222,
}

impl ImmersiveLayout {
    #[must_use]
    pub const fn channel_count(self) -> usize {
        match self {
            Self::Stereo => 2,
            Self::Surround51 => 6,
            Self::Surround71 => 8,
            Self::Bed916 => 16,
            Self::Nhk222 => 24,
        }
    }
}

/// 2D Vector Base Amplitude Panning (`VBAP`) between two speaker unit vectors `(u1, u2)`
/// normalized to unit acoustic power (`g1^2 + g2^2 = 1`).
#[must_use]
pub fn vbap_2d_gains(src_dir: [f64; 2], spk1: [f64; 2], spk2: [f64; 2]) -> (f64, f64) {
    let det = spk1[0] * spk2[1] - spk1[1] * spk2[0];
    if det.abs() < 1e-12 {
        return (std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2);
    }
    let g1 = ((spk2[1] * src_dir[0] - spk2[0] * src_dir[1]) / det).max(0.0);
    let g2 = ((-spk1[1] * src_dir[0] + spk1[0] * src_dir[1]) / det).max(0.0);
    let norm = (g1 * g1 + g2 * g2).sqrt().max(1e-12);
    (g1 / norm, g2 / norm)
}

/// B-chain speaker monitor calibration parameters (`M8-19`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BChainSpeaker {
    pub delay_ms: f32,
    pub trim_db: f32,
}

/// Generate minimal ITU-R BS.2076 ADM XML chunk (`axml`) for channel-based immersive export (`M8-19`).
#[must_use]
pub fn generate_adm_bwf_xml(programme_name: &str, layout: ImmersiveLayout) -> String {
    let ch = layout.channel_count();
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <ebuCoreMain xmlns=\"urn:ebu:metadata-schema:ebuCore_2016\" version=\"1.8\">\n\
         <coreMetadata><format><audioFormatExtended version=\"ITU-R_BS.2076-2\">\n\
         <audioProgramme audioProgrammeID=\"APR_1001\" audioProgrammeName=\"{programme_name}\">\n\
         <audioContentIDRef>ACO_1001</audioContentIDRef></audioProgramme>\n\
         <audioContent audioContentID=\"ACO_1001\" audioContentName=\"MainMix\">\n"
    );
    for i in 1..=ch {
        let _ = writeln!(xml, "<audioObjectIDRef>AO_{i:04}</audioObjectIDRef>");
    }
    xml.push_str("</audioContent>\n");
    for i in 1..=ch {
        let _ = writeln!(
            xml,
            "<audioObject audioObjectID=\"AO_{i:04}\" audioObjectName=\"Ch{i}\">\
             <audioPackFormatIDRef>AP_00010002</audioPackFormatIDRef></audioObject>"
        );
    }
    xml.push_str("</audioFormatExtended></format></coreMetadata></ebuCoreMain>\n");
    xml
}

/// M8-20: Long-term spectral distance (Euclidean dB difference across log-spaced bands).
#[must_use]
pub fn spectral_distance_db(a_db: &[f64], b_db: &[f64]) -> f64 {
    let n = a_db.len().min(b_db.len()).max(1);
    let sum: f64 = a_db.iter().zip(b_db.iter()).map(|(x, y)| (x - y) * (x - y)).sum();
    (sum / n as f64).sqrt()
}

/// Compute matching EQ band gain adjustments aligning `src_env_db` toward `ref_env_db` (`M8-20`).
#[must_use]
pub fn match_dialogue_eq_bands(
    src_env_db: &[f64],
    ref_env_db: &[f64],
    max_boost_db: f64,
) -> Vec<f64> {
    src_env_db
        .iter()
        .zip(ref_env_db.iter())
        .map(|(&s, &r)| (r - s).clamp(-max_boost_db, max_boost_db))
        .collect()
}

/// M8-20: Rule-based Audio Assistant mix suggestions from loudness & clip classification.
#[must_use]
pub fn audio_assistant_suggest_gain_db(integrated_lufs: f64, category: &str) -> f64 {
    let target = match category {
        "dialogue" => -18.0,
        "music" => -24.0,
        "effects" => -22.0,
        "ambience" => -32.0,
        _ => -23.0,
    };
    if integrated_lufs.is_finite() { target - integrated_lufs } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_m8_19_vbap_and_adm_xml() {
        assert_eq!(ImmersiveLayout::Nhk222.channel_count(), 24);
        assert_eq!(ImmersiveLayout::Bed916.channel_count(), 16);
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let (gl, gr) = vbap_2d_gains([0.0, 1.0], [-s, s], [s, s]);
        assert!((gl - s).abs() < 1e-12 && (gr - s).abs() < 1e-12);
        let xml = generate_adm_bwf_xml("UmbraBed", ImmersiveLayout::Bed916);
        assert!(xml.contains("ITU-R_BS.2076-2"));
        assert!(xml.contains("AO_0016"));
    }

    #[test]
    fn studio_m8_20_dialogue_matcher_reduces_spectral_distance_over_80_pct() {
        let src = [-12.0, -6.0, 2.0, 4.0, -3.0, -8.0];
        let ref_e = [-4.0, -3.0, -2.0, -1.0, -3.0, -4.0];
        let before = spectral_distance_db(&src, &ref_e);
        let eq = match_dialogue_eq_bands(&src, &ref_e, 12.0);
        let matched: Vec<f64> = src.iter().zip(eq.iter()).map(|(a, b)| a + b).collect();
        let after = spectral_distance_db(&matched, &ref_e);
        assert!(after <= before * 0.2, "expected >=80% reduction: before={before} after={after}");
        assert!((audio_assistant_suggest_gain_db(-28.0, "dialogue") - 10.0).abs() < 1e-6);
    }
}
