//! Model manifest parsing, explicit consent gate, and SHA-256 verification (`ADR-0008`; M9-00, M9-15).

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::NeuralError;

#[derive(Debug, Clone, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub task: String,
    pub purpose: String,
    #[serde(default)]
    pub model_card_url: String,
    pub url: String,
    pub sha256: String,
    pub code_license: String,
    pub weight_license: String,
    #[serde(default)]
    pub training_data: String,
    #[serde(default)]
    pub requires_hf_account: bool,
    #[serde(default)]
    pub requires_voice_consent: bool,
    pub tile_overlap_px: u32,
    pub min_vram_mb: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelsManifest {
    pub models: Vec<ModelEntry>,
}

/// Verify that `code_license` and `weight_license` are open permissive commercial-redistribution
/// licences (`ADR-0008`: `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `CC0-1.0`, and
/// `CC-BY-4.0` when attributed).
#[must_use]
pub fn is_commercial_license_allowed(lic: &str) -> bool {
    matches!(
        lic.trim(),
        "MIT" | "Apache-2.0" | "BSD-2-Clause" | "BSD-3-Clause" | "CC0-1.0" | "CC-BY-4.0"
    )
}

/// Compute lowercase hex SHA-256 of downloaded model bytes.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Enforce explicit user consent + pinned SHA-256 before admitting downloaded model bytes (`M9-00`).
pub fn verify_model_download(
    entry: &ModelEntry,
    user_consented: bool,
    bytes: &[u8],
) -> Result<(), NeuralError> {
    if !user_consented {
        return Err(NeuralError::ConsentRequired(entry.id.clone()));
    }
    if !is_commercial_license_allowed(&entry.code_license)
        || !is_commercial_license_allowed(&entry.weight_license)
    {
        return Err(NeuralError::Unsupported(format!(
            "model '{}' licence rejected ({}/{})",
            entry.id, entry.code_license, entry.weight_license
        )));
    }
    let actual = sha256_hex(bytes);
    if !actual.eq_ignore_ascii_case(&entry.sha256) {
        return Err(NeuralError::HashMismatch {
            id: entry.id.clone(),
            expected: entry.sha256.clone(),
            actual,
        });
    }
    Ok(())
}

/// Voice Convert consent record (`M9-15`): no voice model loads without documented consent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceModelConsent {
    pub model_id: String,
    pub speaker_name: String,
    pub consent_document_sha256: String,
    pub licensor_approved: bool,
}

/// Enforce offline-only documented speaker consent before Voice Convert (`M9-15`).
pub fn require_voice_consent(
    model_id: &str,
    record: Option<&VoiceModelConsent>,
) -> Result<(), NeuralError> {
    match record {
        Some(r)
            if r.model_id == model_id
                && r.licensor_approved
                && r.consent_document_sha256.len() == 64 =>
        {
            Ok(())
        }
        _ => Err(NeuralError::VoiceConsentMissing(model_id.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m9_00_tampered_download_and_missing_consent_rejected() {
        let good_bytes = b"clean-onnx-weights";
        let entry = ModelEntry {
            id: "test-seg".into(),
            task: "M9-03".into(),
            purpose: "seg".into(),
            model_card_url: "https://example.invalid/card".into(),
            url: "https://example.invalid/m.onnx".into(),
            sha256: sha256_hex(good_bytes),
            code_license: "Apache-2.0".into(),
            weight_license: "Apache-2.0".into(),
            training_data: "SA-V".into(),
            requires_hf_account: false,
            requires_voice_consent: false,
            tile_overlap_px: 32,
            min_vram_mb: 512,
        };
        assert!(is_commercial_license_allowed("CC-BY-4.0"));
        assert!(!is_commercial_license_allowed("GPL-3.0"));
        assert!(matches!(
            verify_model_download(&entry, false, good_bytes),
            Err(NeuralError::ConsentRequired(_))
        ));
        assert!(verify_model_download(&entry, true, good_bytes).is_ok());
        assert!(matches!(
            verify_model_download(&entry, true, b"tampered-bytes"),
            Err(NeuralError::HashMismatch { .. })
        ));
        let mut nc = entry.clone();
        nc.weight_license = "CC-BY-NC-4.0".into();
        assert!(matches!(
            verify_model_download(&nc, true, good_bytes),
            Err(NeuralError::Unsupported(_))
        ));
    }

    #[test]
    fn m9_15_voice_convert_refuses_unconsented_model() {
        assert!(require_voice_consent("v1", None).is_err());
        let ok = VoiceModelConsent {
            model_id: "v1".into(),
            speaker_name: "Alice".into(),
            consent_document_sha256: "a".repeat(64),
            licensor_approved: true,
        };
        assert!(require_voice_consent("v1", Some(&ok)).is_ok());
        let mut unapproved = ok.clone();
        unapproved.licensor_approved = false;
        assert!(require_voice_consent("v1", Some(&unapproved)).is_err());
    }

    #[test]
    fn m9_00_models_manifest_loads_and_allows_commercial_redistribution() -> Result<(), String> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/models/models.toml");
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let manifest: ModelsManifest = toml::from_str(&text).map_err(|e| e.to_string())?;
        assert!(!manifest.models.is_empty());
        let forbidden = [
            "insightface",
            "ultralytics",
            "yolo",
            "propainter",
            "ast-audio-tag",
            "sepformer",
            "depth-anything-v2-base",
            "depth-anything-v2-large",
            "face-parsing",
        ];
        for m in &manifest.models {
            let id_low = m.id.to_ascii_lowercase();
            let url_low = m.url.to_ascii_lowercase();
            for bad in forbidden {
                assert!(
                    !id_low.contains(bad) && !url_low.contains(bad),
                    "forbidden model token '{bad}' found in {}",
                    m.id
                );
            }
            assert!(!m.model_card_url.is_empty(), "model {} missing model_card_url", m.id);
            assert!(!m.training_data.is_empty(), "model {} missing training_data", m.id);
            assert!(m.url.starts_with("https://"), "model {} URL must be https", m.id);
            if id_low.starts_with("sam2-") || id_low == "realesrgan-x2plus" {
                assert!(url_low.ends_with(".onnx"), "model {} must point to ONNX weights", m.id);
            }
            if !m.requires_hf_account {
                assert!(
                    m.sha256.len() == 64 && m.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
                    "model {} must have a pinned 64-hex SHA-256",
                    m.id
                );
            }
            assert!(
                is_commercial_license_allowed(&m.code_license),
                "model {} code licence rejected: {}",
                m.id,
                m.code_license
            );
            assert!(
                is_commercial_license_allowed(&m.weight_license),
                "model {} weight licence rejected: {}",
                m.id,
                m.weight_license
            );
        }
        for req_id in [
            "whisper-base-en-encoder",
            "sam2-tiny-encoder",
            "sam2-tiny-decoder",
            "rife-v4.25-lite",
            "realesrgan-x2plus",
            "depth-anything-v2-small",
            "lama",
            "panns-cnn14",
            "yunet",
            "sface",
            "mediapipe-face-landmarker",
            "transnetv2",
            "rtdetr-r18vd",
            "silero-vad",
            "pyannote-seg-3",
            "demucs-htdemucs",
            "deepfilternet3",
            "openvoice-v2",
        ] {
            assert!(
                manifest.models.iter().any(|m| m.id == req_id),
                "manifest missing required model {req_id}"
            );
        }
        let openvoice = manifest
            .models
            .iter()
            .find(|m| m.id == "openvoice-v2")
            .ok_or_else(|| "missing openvoice-v2".to_owned())?;
        assert!(openvoice.requires_voice_consent, "openvoice-v2 must require consent record");
        let pyannote = manifest
            .models
            .iter()
            .find(|m| m.id == "pyannote-seg-3")
            .ok_or_else(|| "missing pyannote-seg-3".to_owned())?;
        assert!(pyannote.requires_hf_account, "pyannote-seg-3 must be flagged requires_hf_account");
        Ok(())
    }
}
