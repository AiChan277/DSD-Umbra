use thiserror::Error;

/// Errors produced by the data model. Every variant is recoverable; the core
/// never panics on user data (workspace lint `panic = "deny"`).
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid rational {num}/{den}: denominator must be > 0")]
    InvalidRational { num: i64, den: i64 },
    #[error("entity not found: {0}")]
    NotFound(String),
    #[error("edit rejected: {0}")]
    EditRejected(String),
    #[error("overlap on track {track}: clip would overlap existing clip {other}")]
    Overlap { track: String, other: String },
    #[error("nothing to undo")]
    NothingToUndo,
    #[error("nothing to redo")]
    NothingToRedo,
    #[error("project file is not an Umbra project (bad magic)")]
    BadMagic,
    #[error("project format version {found} is newer than supported {supported}")]
    UnsupportedVersion { found: u32, supported: u32 },
    #[error("cannot read the interchange file: {0}")]
    Parse(String),
    #[error("serialization error: {0}")]
    Serialize(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

pub type CoreResult<T> = Result<T, CoreError>;
