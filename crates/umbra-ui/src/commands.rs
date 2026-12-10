//! Command registry and keymaps (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §12.4).
//!
//! Every user action is a command with a stable dotted id (`edit.ripple_delete`).
//! Menus, toolbar buttons, keymaps, Lua/Rhai macros and the CLI all invoke the
//! same id. Keymaps are TOML files in `assets/keymaps/`; a user keymap overlays
//! a preset (DaVinci default, Premiere, Blender).

use serde::Deserialize;
use std::collections::BTreeMap;
use thiserror::Error;

/// Commands known to the shell. M1+ milestones append to this table; the
/// keymap test fails if a preset binds an unknown id.
pub const COMMANDS: &[(&str, &str)] = &[
    ("page.media", "Switch to Media page"),
    ("page.edit", "Switch to Edit page"),
    ("page.stage", "Switch to Stage page"),
    ("page.color", "Switch to Color page"),
    ("page.audio", "Switch to Audio page"),
    ("page.deliver", "Switch to Deliver page"),
    ("app.undo", "Undo"),
    ("app.redo", "Redo"),
    ("app.save", "Save project"),
    ("app.import_media", "Import media"),
    ("app.preferences", "Preferences"),
    ("app.command_palette", "Command palette"),
    ("window.tear_off_panel", "Move focused panel to a new window"),
    ("window.save_workspace", "Save workspace preset"),
    ("window.reset_workspace", "Reset UI layout"),
    ("transport.play_forward", "Play forward (J/K/L: L)"),
    ("transport.play_reverse", "Play reverse (J)"),
    ("transport.stop", "Stop (K)"),
    ("transport.toggle_play", "Play / Stop"),
    ("transport.prev_frame", "Previous frame"),
    ("transport.next_frame", "Next frame"),
    ("transport.prev_edit", "Previous edit"),
    ("transport.next_edit", "Next edit"),
    ("mark.in", "Mark in"),
    ("mark.out", "Mark out"),
    ("mark.clear_in_out", "Clear in and out"),
    ("mark.add_marker", "Add marker"),
    ("edit.insert", "Insert edit"),
    ("edit.overwrite", "Overwrite edit"),
    ("edit.replace", "Replace edit"),
    ("edit.place_on_top", "Place on top"),
    ("edit.append", "Append to end of timeline"),
    ("edit.blade", "Split clip at playhead"),
    ("edit.ripple_delete", "Ripple delete"),
    ("edit.delete", "Delete (lift)"),
    ("edit.select_mode", "Selection mode"),
    ("edit.trim_mode", "Trim edit mode"),
    ("edit.blade_mode", "Blade edit mode"),
    ("edit.slip", "Slip"),
    ("edit.slide", "Slide"),
    ("edit.roll", "Roll edit"),
    ("edit.ripple_trim_start", "Ripple trim start to playhead"),
    ("edit.ripple_trim_end", "Ripple trim end to playhead"),
    ("edit.link_toggle", "Toggle linked selection"),
    ("edit.snapping_toggle", "Toggle snapping"),
    ("edit.add_transition", "Add standard transition"),
    ("edit.compound_clip", "New compound clip"),
    ("edit.retime_controls", "Retime controls"),
    ("color.add_serial", "Add serial node"),
    ("color.add_serial_before", "Add serial node before"),
    ("color.add_parallel", "Add parallel node"),
    ("color.add_layer", "Add layer node"),
    ("color.add_outside", "Add outside node"),
    ("color.add_splitter_combiner", "Add splitter/combiner nodes"),
    ("color.append_node", "Append node at end of tree"),
    ("color.add_serial_cpw", "Add serial node with circular window"),
    ("color.add_serial_lpw", "Add serial node with linear window"),
    ("color.add_serial_ppw", "Add serial node with polygon window"),
    ("color.add_serial_pcw", "Add serial node with curve window"),
    ("color.toggle_node", "Enable/disable current node"),
    ("color.toggle_all_nodes", "Enable/disable all nodes"),
    ("color.bypass_all", "Bypass all grades"),
    ("color.highlight", "Highlight (qualifier view)"),
    ("color.highlight_bw", "Highlight black and white"),
    ("color.grab_still", "Grab still"),
    ("color.split_wipe", "Toggle split-screen wipe"),
    ("color.reset_node", "Reset selected node"),
    ("color.prev_node", "Previous node"),
    ("color.next_node", "Next node"),
    ("stage.toggle_quad_view", "Toggle Camera/Top/Side split view"),
    ("stage.add_keyframe", "Add keyframe"),
    ("stage.graph_editor", "Toggle graph editor"),
    ("deliver.add_to_queue", "Add to render queue"),
    ("deliver.render_all", "Render all"),
    ("script.console", "Toggle script console"),
];

#[derive(Debug, Error)]
pub enum KeymapError {
    #[error("toml: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("unknown command id '{0}'")]
    UnknownCommand(String),
    #[error("chord '{chord}' bound twice ({a} and {b})")]
    Duplicate { chord: String, a: String, b: String },
    #[error("bad chord '{0}'")]
    BadChord(String),
}

#[derive(Debug, Deserialize)]
struct KeymapFile {
    name: String,
    #[serde(default)]
    inherits: Option<String>,
    /// command id -> list of chords
    bindings: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    pub name: String,
    pub inherits: Option<String>,
    /// normalized chord -> command id
    pub by_chord: BTreeMap<String, String>,
}

const MODS: [&str; 4] = ["Ctrl", "Alt", "Shift", "Cmd"];

/// Normalize `"shift+ctrl+K"` -> `"Ctrl+Shift+K"`.
pub fn normalize_chord(s: &str) -> Result<String, KeymapError> {
    let parts: Vec<&str> = s.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let (key, mods) = parts.split_last().ok_or_else(|| KeymapError::BadChord(s.to_owned()))?;
    let mut out = Vec::new();
    for m in MODS {
        if mods.iter().any(|x| x.eq_ignore_ascii_case(m)) {
            out.push(m.to_owned());
        }
    }
    if out.len() != mods.len() {
        return Err(KeymapError::BadChord(s.to_owned()));
    }
    let key = if key.len() == 1 { key.to_ascii_uppercase() } else { (*key).to_owned() };
    out.push(key);
    Ok(out.join("+"))
}

impl Keymap {
    pub fn from_toml(s: &str) -> Result<Self, KeymapError> {
        let f: KeymapFile = toml::from_str(s)?;
        let mut by_chord = BTreeMap::new();
        for (cmd, chords) in f.bindings {
            if !COMMANDS.iter().any(|(id, _)| *id == cmd) {
                return Err(KeymapError::UnknownCommand(cmd));
            }
            for c in chords {
                let n = normalize_chord(&c)?;
                if let Some(prev) = by_chord.insert(n.clone(), cmd.clone()) {
                    return Err(KeymapError::Duplicate { chord: n, a: prev, b: cmd });
                }
            }
        }
        Ok(Self { name: f.name, inherits: f.inherits, by_chord })
    }

    /// Overlay `self` on `base` (user overrides win; a binding to `""` unbinds).
    #[must_use]
    pub fn overlay(&self, base: &Self) -> Self {
        let mut by_chord = base.by_chord.clone();
        for (k, v) in &self.by_chord {
            by_chord.insert(k.clone(), v.clone());
        }
        Self { name: self.name.clone(), inherits: Some(base.name.clone()), by_chord }
    }

    #[must_use]
    pub fn command_for(&self, chord: &str) -> Option<&str> {
        normalize_chord(chord).ok().and_then(|c| self.by_chord.get(&c).map(String::as_str))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize() -> Result<(), KeymapError> {
        assert_eq!(normalize_chord("shift+ctrl+k")?, "Ctrl+Shift+K");
        assert_eq!(normalize_chord("Alt+S")?, "Alt+S");
        assert!(normalize_chord("Hyper+K").is_err());
        Ok(())
    }

    #[test]
    fn presets_load_without_conflicts() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/keymaps");
        for name in ["davinci", "premiere", "blender"] {
            let km =
                Keymap::from_toml(&std::fs::read_to_string(dir.join(format!("{name}.toml")))?)?;
            assert!(km.by_chord.len() > 20, "{name} too small");
        }
        let dv = Keymap::from_toml(&std::fs::read_to_string(dir.join("davinci.toml"))?)?;
        assert_eq!(dv.command_for("Alt+S"), Some("color.add_serial"));
        assert_eq!(dv.command_for("shift+6"), Some("page.color"));
        Ok(())
    }
}
