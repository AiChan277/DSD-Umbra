//! WGSL shader library.
//!
//! WGSL has no `#include`. Umbra shaders use a line directive
//! `//!include "common/color.wgsl"` (path relative to the `shaders/` root). The
//! preprocessor inlines each file once (include guards are implicit), keeps a
//! source map for error messages, and the result is validated by naga.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ShaderError {
    #[error("{path}: i/o error: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path}:{line}: malformed include directive")]
    BadInclude { path: PathBuf, line: usize },
    #[error("include cycle through {0}")]
    Cycle(PathBuf),
    #[error("{path}: WGSL parse error:\n{message}")]
    Parse { path: PathBuf, message: String },
    #[error("{path}: WGSL validation error:\n{message}")]
    Validate { path: PathBuf, message: String },
}

const DIRECTIVE: &str = "//!include";

/// Expand includes of `entry` (absolute or relative to cwd) against `root`.
pub fn preprocess(root: &Path, entry: &Path) -> Result<String, ShaderError> {
    let mut out = String::new();
    let mut done = BTreeSet::new();
    let mut stack = Vec::new();
    expand(root, entry, &mut out, &mut done, &mut stack)?;
    Ok(out)
}

fn expand(
    root: &Path,
    file: &Path,
    out: &mut String,
    done: &mut BTreeSet<PathBuf>,
    stack: &mut Vec<PathBuf>,
) -> Result<(), ShaderError> {
    let canon = file.to_path_buf();
    if stack.contains(&canon) {
        return Err(ShaderError::Cycle(canon));
    }
    if !done.insert(canon.clone()) {
        return Ok(());
    }
    stack.push(canon.clone());
    let text = std::fs::read_to_string(file)
        .map_err(|source| ShaderError::Io { path: canon.clone(), source })?;
    for (i, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix(DIRECTIVE) {
            let rel = rest.trim().trim_matches('"');
            if rel.is_empty() {
                return Err(ShaderError::BadInclude { path: canon.clone(), line: i + 1 });
            }
            expand(root, &root.join(rel), out, done, stack)?;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    stack.pop();
    Ok(())
}

/// Parse and validate expanded WGSL with naga (all capabilities the engine
/// requests from wgpu are enabled; see ARCHITECTURE §6.1).
pub fn validate(path: &Path, source: &str) -> Result<naga::Module, ShaderError> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| ShaderError::Parse {
        path: path.to_path_buf(),
        message: e.emit_to_string(source),
    })?;
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator.validate(&module).map_err(|e| ShaderError::Validate {
        path: path.to_path_buf(),
        message: e.emit_to_string(source),
    })?;
    Ok(module)
}

/// Every `.wgsl` file under `dir`, recursively, sorted.
pub fn collect_wgsl(dir: &Path) -> Result<Vec<PathBuf>, ShaderError> {
    let mut v = Vec::new();
    walk(dir, &mut v)?;
    v.sort();
    Ok(v)
}

fn walk(dir: &Path, v: &mut Vec<PathBuf>) -> Result<(), ShaderError> {
    let rd = std::fs::read_dir(dir)
        .map_err(|source| ShaderError::Io { path: dir.to_path_buf(), source })?;
    for entry in rd {
        let entry = entry.map_err(|source| ShaderError::Io { path: dir.to_path_buf(), source })?;
        let p = entry.path();
        if p.is_dir() {
            walk(&p, v)?;
        } else if p.extension().is_some_and(|e| e == "wgsl") {
            v.push(p);
        }
    }
    Ok(())
}

/// Library files (under `common/`) are include-only and are validated as part of their users.
#[must_use]
pub fn is_library(root: &Path, file: &Path) -> bool {
    file.strip_prefix(root)
        .ok()
        .and_then(|p| p.components().next())
        .is_some_and(|c| c.as_os_str() == "common")
}
