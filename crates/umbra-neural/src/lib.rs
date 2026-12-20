//! # umbra-neural
//!
//! Umbra Neural Engine (`ADR-0008`, `UMBRA-SPEC-STUDIO` §3, `ARCH ME-9`; M9-00..M9-15).
//!
//! Defines the [`NeuralRuntime`] trait (`ort` / Burn backends remain opt-in until the Licensor
//! consents to downloading model weights and approves vendor execution provider packages),
//! SHA-256 integrity checks, overlap-and-feather tiling, and deterministic Studio AI pipelines.

pub mod consent;
pub mod studio_ai;
pub mod subtitles;
pub mod tiling;
pub mod transcript;

use thiserror::Error;

/// Error returned by Neural Engine operations (`HR-09`: never fakes inference).
#[derive(Debug, Error, PartialEq, Eq)]
pub enum NeuralError {
    #[error("Unsupported: {0}")]
    Unsupported(String),
    #[error("model '{0}' is not installed (consent and download required per ADR-0008)")]
    ModelNotInstalled(String),
    #[error("user consent required before downloading or running '{0}'")]
    ConsentRequired(String),
    #[error("SHA-256 mismatch for '{id}': expected {expected}, got {actual}")]
    HashMismatch { id: String, expected: String, actual: String },
    #[error("voice model '{0}' rejected: missing documented speaker consent record (M9-15)")]
    VoiceConsentMissing(String),
}

/// Execution provider target reported by [`NeuralRuntime`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionProvider {
    CpuReference,
    DirectMl,
    WindowsMl,
    BurnWgpu,
}

/// Abstract neural inference runtime (`ADR-0008`, M9-00).
pub trait NeuralRuntime: Send + Sync {
    fn provider(&self) -> ExecutionProvider;
    fn available(&self) -> bool;
    fn run_f32(&self, model_id: &str, input: &[f32]) -> Result<Vec<f32>, NeuralError>;
}

/// Default built-in runtime when no `ort`/Burn weights are installed locally.
/// Always reports `Unsupported` / `ModelNotInstalled` honestly (`R-01`, `HR-09`).
#[derive(Debug, Default)]
pub struct OfflineStubRuntime;

impl NeuralRuntime for OfflineStubRuntime {
    fn provider(&self) -> ExecutionProvider {
        ExecutionProvider::CpuReference
    }

    fn available(&self) -> bool {
        false
    }

    fn run_f32(&self, model_id: &str, _input: &[f32]) -> Result<Vec<f32>, NeuralError> {
        Err(NeuralError::ModelNotInstalled(model_id.to_owned()))
    }
}
