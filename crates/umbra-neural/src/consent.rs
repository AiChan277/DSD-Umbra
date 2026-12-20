//! Model manifest parsing, explicit consent gate, and SHA-256 verification (`ADR-0008`; M9-00, M9-15).

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::NeuralError;

#[derive(Debug, Clone, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub task: String,
    pub purpose: String,
    pub url: String,
    pub sha256: String,
    pub code_license: String,
    pub weight_license: String,
    pub tile_overlap_px: u32,
    pub min_vram_mb: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelsManifest {
    pub models: Vec<ModelEntry>,
}

/// Verify that `code_license` and `weight_license` are permissive commercial-redistribution licences (`ADR-0008`).
#[must_use]
pub fn is_commercial_license_allowed(lic: &str) -> bool {
    matches!(lic.trim(), "MIT" | "Apache-2.0" | "BSD-2-Clause" | "BSD-3-Clause" | "CC0-1.0")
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
            url: "https://example.invalid/m.onnx".into(),
            sha256: sha256_hex(good_bytes),
            code_license: "Apache-2.0".into(),
            weight_license: "Apache-2.0".into(),
            tile_overlap_px: 32,
            min_vram_mb: 512,
        };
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
        for m in &manifest.models {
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
        Ok(())
    }
}
