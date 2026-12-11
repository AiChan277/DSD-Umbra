//! GPU engine error types (`docs/ARCHITECTURE.md` §13).

use crate::shader_lib::ShaderError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GpuError {
    #[error("no suitable GPU adapter: {0}")]
    NoAdapter(String),
    #[error("failed to request GPU device: {0}")]
    RequestDevice(String),
    #[error("GPU device lost: {0}")]
    DeviceLost(String),
    #[error("GPU validation or internal error: {0}")]
    Validation(String),
    #[error(
        "GPU memory budget exceeded: requested {requested} B, allocated {allocated} B, budget {budget} B"
    )]
    BudgetExceeded { requested: u64, allocated: u64, budget: u64 },
    #[error("invalid render graph: {0}")]
    InvalidGraph(String),
    #[error(transparent)]
    Shader(#[from] ShaderError),
    #[error("GPU readback failed: {0}")]
    Readback(String),
    #[error("hardware video interop failed: {0}")]
    Interop(String),
}
