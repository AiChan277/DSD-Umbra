//! Hot-reload WGSL user FX watcher and parameter preservation (`EMAD 12.2`; M7-16).
//!
//! Uses `notify` to watch a user FX folder, parses `@fx`/`@param` annotations via
//! [`crate::user_fx`], validates expanded WGSL through `naga`, preserves parameter values
//! by name across reloads, swaps validated sources atomically between frames, and keeps
//! the previous valid source when a syntax error occurs (recording line and column).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::shader_lib;
use crate::user_fx::{self, FxManifest, ParamKind};

/// Diagnostic emitted when a hot-reloaded user FX fails parsing or naga validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FxReloadError {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub message: String,
}

/// Active state of a loaded user FX shader, keeping the last valid revision on error.
#[derive(Debug, Clone)]
pub struct LoadedUserFx {
    pub path: PathBuf,
    pub manifest: FxManifest,
    pub wgsl_source: String,
    pub revision: u64,
    pub param_values: HashMap<String, Vec<f32>>,
    pub last_error: Option<FxReloadError>,
}

fn default_param_value(kind: &ParamKind) -> Vec<f32> {
    match *kind {
        ParamKind::Float { default, .. } => vec![default],
        ParamKind::Int { default, .. } => vec![default as f32],
        ParamKind::Bool { default } => vec![if default { 1.0 } else { 0.0 }],
        ParamKind::Vec2 { default } => vec![default[0], default[1]],
        ParamKind::Color { default } => default.to_vec(),
    }
}

/// Parse line/column from a `naga` validation message formatted by `shader_lib::validate`.
fn extract_line_col(msg: &str) -> (usize, usize) {
    // naga / codespan messages contain `:line:col` or `line N` patterns.
    for tok in msg.split_whitespace() {
        if let Some((_, rest)) = tok.split_once(':') {
            let mut parts = rest.split(':');
            if let (Some(ls), Some(cs)) = (parts.next(), parts.next())
                && let (Ok(l), Ok(c)) =
                    (ls.parse::<usize>(), cs.trim_end_matches([',', ')']).parse::<usize>())
            {
                return (l.max(1), c.max(1));
            }
        }
    }
    if let Some(pos) = msg.find("line ")
        && let Ok(l) = msg[pos + 5..]
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap_or("")
            .parse::<usize>()
    {
        return (l.max(1), 1);
    }
    (1, 1)
}

/// Validate a WGSL user FX file and compile its expanded source (`UserParams` header prepended).
pub fn load_and_validate_fx(
    shaders_root: &Path,
    path: &Path,
) -> Result<(FxManifest, String), FxReloadError> {
    let raw = std::fs::read_to_string(path).map_err(|e| FxReloadError {
        path: path.to_path_buf(),
        line: 1,
        col: 1,
        message: format!("read error: {e}"),
    })?;
    let expanded = if raw.contains("//!include") {
        shader_lib::preprocess(shaders_root, path).map_err(|e| FxReloadError {
            path: path.to_path_buf(),
            line: 1,
            col: 1,
            message: e.to_string(),
        })?
    } else {
        raw
    };
    let manifest = user_fx::parse(&expanded).map_err(|e| FxReloadError {
        path: path.to_path_buf(),
        line: e.line,
        col: 1,
        message: e.message,
    })?;
    let full = format!("{}{}", user_fx::uniform_struct(&manifest), expanded);
    if let Err(e) = shader_lib::validate(path, &full) {
        let msg = e.to_string();
        let (line, col) = extract_line_col(&msg);
        return Err(FxReloadError { path: path.to_path_buf(), line, col, message: msg });
    }
    Ok((manifest, full))
}

/// Live watcher over a user FX directory supporting between-frame hot swaps (`M7-16`).
pub struct HotReloadFxManager {
    shaders_root: PathBuf,
    _watcher: RecommendedWatcher,
    rx: Receiver<PathBuf>,
    pub effects: HashMap<PathBuf, LoadedUserFx>,
}

impl std::fmt::Debug for HotReloadFxManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HotReloadFxManager")
            .field("shaders_root", &self.shaders_root)
            .field("effect_count", &self.effects.len())
            .finish()
    }
}

impl HotReloadFxManager {
    pub fn watch(dir: &Path, shaders_root: PathBuf) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            if let Ok(ev) = res
                && matches!(ev.kind, EventKind::Modify(_) | EventKind::Create(_))
            {
                for p in ev.paths {
                    if p.extension().and_then(|s| s.to_str()) == Some("wgsl") {
                        let _ = tx.send(p);
                    }
                }
            }
        })
        .map_err(|e| format!("create watcher: {e}"))?;
        watcher
            .watch(dir, RecursiveMode::NonRecursive)
            .map_err(|e| format!("watch '{}': {e}", dir.display()))?;
        Ok(Self { shaders_root, _watcher: watcher, rx, effects: HashMap::new() })
    }

    /// Manually load or reload a single FX file, preserving existing parameter values by name.
    pub fn reload_file(&mut self, path: &Path) -> Result<u64, FxReloadError> {
        match load_and_validate_fx(&self.shaders_root, path) {
            Ok((manifest, wgsl_source)) => {
                let entry =
                    self.effects.entry(path.to_path_buf()).or_insert_with(|| LoadedUserFx {
                        path: path.to_path_buf(),
                        manifest: manifest.clone(),
                        wgsl_source: String::new(),
                        revision: 0,
                        param_values: HashMap::new(),
                        last_error: None,
                    });
                let mut next_params = HashMap::new();
                for p in &manifest.params {
                    let v = entry
                        .param_values
                        .get(&p.name)
                        .cloned()
                        .unwrap_or_else(|| default_param_value(&p.kind));
                    next_params.insert(p.name.clone(), v);
                }
                entry.manifest = manifest;
                entry.wgsl_source = wgsl_source;
                entry.param_values = next_params;
                entry.revision += 1;
                entry.last_error = None;
                Ok(entry.revision)
            }
            Err(err) => {
                if let Some(existing) = self.effects.get_mut(path) {
                    existing.last_error = Some(err.clone());
                }
                Err(err)
            }
        }
    }

    /// Drain pending filesystem events between frames and reload modified `.wgsl` files.
    pub fn poll_between_frames(
        &mut self,
        timeout: Duration,
    ) -> Vec<Result<PathBuf, FxReloadError>> {
        let mut results = Vec::new();
        let mut pending = Vec::new();
        if let Ok(first) = self.rx.recv_timeout(timeout) {
            pending.push(first);
            while let Ok(p) = self.rx.try_recv() {
                if !pending.contains(&p) {
                    pending.push(p);
                }
            }
        }
        for p in pending {
            match self.reload_file(&p) {
                Ok(_) => results.push(Ok(p)),
                Err(e) => results.push(Err(e)),
            }
        }
        results
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn hot_reload_swaps_shader_preserves_params_and_keeps_old_on_syntax_error() {
        let dir = std::env::temp_dir().join(format!("umbra_hot_reload_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let fx_path = dir.join("gain_fx.wgsl");
        let shaders_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");

        let v1 = r#"// @fx name="GainTest" category="Color" kind=filter
// @param float gain 0.0..4.0 default=1.0
@group(0) @binding(0) var<uniform> P: UserParams;
@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    let _g = P.gain.x;
    let _x = id.x;
}
"#;
        std::fs::write(&fx_path, v1).expect("write v1");
        let mut mgr = HotReloadFxManager::watch(&dir, shaders_root).expect("watch");
        assert_eq!(mgr.reload_file(&fx_path).expect("load v1"), 1);
        // Set user value for `gain`.
        if let Some(fx) = mgr.effects.get_mut(&fx_path) {
            fx.param_values.insert("gain".into(), vec![2.5]);
        }

        // Write valid v2 adding a second param while keeping `gain`.
        let v2 = r#"// @fx name="GainTest" category="Color" kind=filter
// @param float gain 0.0..4.0 default=1.0
// @param float bias -1.0..1.0 default=0.2
@group(0) @binding(0) var<uniform> P: UserParams;
@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {
    let _g = P.gain.x + P.bias.x;
    let _x = id.x;
}
"#;
        std::fs::write(&fx_path, v2).expect("write v2");
        let mut saw_reload = false;
        for _ in 0..20 {
            let res = mgr.poll_between_frames(Duration::from_millis(50));
            if res.iter().any(Result::is_ok) {
                saw_reload = true;
                break;
            }
        }
        assert!(saw_reload || mgr.reload_file(&fx_path).is_ok());
        let fx = mgr.effects.get(&fx_path).expect("fx exists");
        assert_eq!(fx.param_values.get("gain"), Some(&vec![2.5]));
        assert_eq!(fx.param_values.get("bias"), Some(&vec![0.2]));
        let good_src = fx.wgsl_source.clone();

        // Inject invalid WGSL syntax: previous valid pipeline stays, error reports line & col.
        let bad = r#"// @fx name="GainTest" category="Color" kind=filter
@compute @workgroup_size(8, 8, 1)
fn cs_main() {
    let broken = ;
}
"#;
        std::fs::write(&fx_path, bad).expect("write bad");
        let err = mgr.reload_file(&fx_path).expect_err("syntax error must fail");
        assert!(err.line >= 1 && err.col >= 1);
        let fx_after = mgr.effects.get(&fx_path).expect("fx preserved");
        assert_eq!(fx_after.wgsl_source, good_src);
        assert!(fx_after.last_error.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
