//! Theme, density, per-monitor DPI scaling, and font resolution
//! (`docs/UI_TOKENS.md` §1–§5). Themes are TOML files (`assets/themes/*.toml`);
//! every colour and size used by panel code comes from [`Theme`] (HR-07).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

const BUILTIN_DARK: &str = include_str!("../../../assets/themes/umbra-dark.toml");
const BUILTIN_DARK_COMPACT: &str = include_str!("../../../assets/themes/umbra-dark-compact.toml");

#[derive(Debug, Error)]
pub enum ThemeError {
    #[error("unknown built-in theme '{0}'")]
    UnknownTheme(String),
    #[error("failed to read theme/font file {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("invalid theme TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("invalid font file {path}: {reason}")]
    InvalidFont { path: PathBuf, reason: String },
}

/// sRGB hex colour `"#RRGGBB"` or `"#RRGGBBAA"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hex(pub [u8; 4]);

impl Hex {
    /// Linear-ready float RGBA (`0.0..=1.0` in sRGB).
    #[must_use]
    pub fn to_rgba_f32(self) -> [f32; 4] {
        self.0.map(|c| f32::from(c) / 255.0)
    }

    /// Packed 32-bit `ABGR` colour (`0xAABBGGRR`, ImGui native format).
    #[must_use]
    pub const fn to_abgr_u32(self) -> u32 {
        (self.0[3] as u32) << 24
            | (self.0[2] as u32) << 16
            | (self.0[1] as u32) << 8
            | (self.0[0] as u32)
    }

    /// WCAG 2.2 relative luminance `L` in `0.0..=1.0`.
    #[must_use]
    pub fn relative_luminance(self) -> f64 {
        let lin = |u: u8| {
            let s = f64::from(u) / 255.0;
            if s <= 0.040_45 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(self.0[0]) + 0.7152 * lin(self.0[1]) + 0.0722 * lin(self.0[2])
    }
}

/// WCAG 2.2 contrast ratio `(L1 + 0.05) / (L2 + 0.05)` in `1.0..=21.0`.
#[must_use]
pub fn contrast_ratio(fg: Hex, bg: Hex) -> f64 {
    let l1 = fg.relative_luminance();
    let l2 = bg.relative_luminance();
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

impl TryFrom<String> for Hex {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        let h = s.strip_prefix('#').ok_or_else(|| format!("colour '{s}' must start with '#'"))?;
        let byte = |i: usize| {
            u8::from_str_radix(h.get(i..i + 2).unwrap_or("zz"), 16)
                .map_err(|_| format!("bad colour '{s}'"))
        };
        match h.len() {
            6 => Ok(Self([byte(0)?, byte(2)?, byte(4)?, 255])),
            8 => Ok(Self([byte(0)?, byte(2)?, byte(4)?, byte(6)?])),
            _ => Err(format!("colour '{s}' must be #RRGGBB or #RRGGBBAA")),
        }
    }
}

impl From<Hex> for String {
    fn from(h: Hex) -> Self {
        let [r, g, b, a] = h.0;
        if a == 255 {
            format!("#{r:02X}{g:02X}{b:02X}")
        } else {
            format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Colors {
    pub line: Hex,
    pub bar: Hex,
    pub panel: Hex,
    pub panel_lo: Hex,
    pub selected: Hex,
    pub hover: Hex,
    pub well: Hex,
    pub well_edge: Hex,
    pub tile: Hex,
    pub text: Hex,
    pub text_hi: Hex,
    pub text_mid: Hex,
    pub text_dim: Hex,
    pub accent: Hex,
    pub scope: Hex,
    pub playhead: Hex,
    pub track_video: Hex,
    pub track_audio: Hex,
    pub track_stage: Hex,
    pub node_corrector: Hex,
    pub node_mixer: Hex,
    pub key_port: Hex,
    pub rgb_port: Hex,
    pub warning: Hex,
    pub error: Hex,
}

/// Density scales every size token (compact 0.85, default 1.0, comfortable 1.15).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub density: f32,
    pub font_body_px: f32,
    pub font_title_px: f32,
    pub menu_bar_h_px: f32,
    pub toolbar_h_px: f32,
    pub page_bar_h_px: f32,
    pub panel_header_h_px: f32,
    pub row_h_px: f32,
    pub padding_px: f32,
    pub rounding_px: f32,
    pub splitter_px: f32,
}

/// Metrics multiplied by `density * dpi_scale` for a monitor (UI_TOKENS §4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScaledMetrics {
    pub dpi_scale: f32,
    pub font_body_px: f32,
    pub font_title_px: f32,
    pub menu_bar_h_px: f32,
    pub toolbar_h_px: f32,
    pub page_bar_h_px: f32,
    pub panel_header_h_px: f32,
    pub row_h_px: f32,
    pub min_hit_target_px: f32,
    pub padding_px: f32,
    pub rounding_px: f32,
    pub splitter_px: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fonts {
    pub ui: String,
    pub ui_semibold: String,
    pub cjk_fallback: String,
    pub icons: String,
}

/// Verified font file paths on disk plus OFL licence files (`assets/fonts/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFonts {
    pub ui: PathBuf,
    pub ui_semibold: PathBuf,
    pub cjk_fallback: PathBuf,
    pub ofl_notices: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub colors: Colors,
    pub metrics: Metrics,
    pub fonts: Fonts,
}

impl Theme {
    pub fn from_toml(s: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(s)
    }

    /// Load a built-in theme (`"umbra-dark"` or `"umbra-dark-compact"`).
    pub fn builtin(id: &str) -> Result<Self, ThemeError> {
        let src = match id {
            "umbra-dark" | "Umbra Dark" => BUILTIN_DARK,
            "umbra-dark-compact" | "Umbra Dark Compact" => BUILTIN_DARK_COMPACT,
            _ => return Err(ThemeError::UnknownTheme(id.to_owned())),
        };
        Ok(Self::from_toml(src)?)
    }

    /// Load a theme from `<dir>/<id>.toml`, falling back to built-ins if absent.
    pub fn load(themes_dir: &Path, id: &str) -> Result<Self, ThemeError> {
        let path = themes_dir.join(format!("{id}.toml"));
        if path.is_file() {
            let text =
                std::fs::read_to_string(&path).map_err(|source| ThemeError::Io { path, source })?;
            return Ok(Self::from_toml(&text)?);
        }
        Self::builtin(id)
    }

    /// A size token after density scaling and per-monitor DPI.
    #[must_use]
    pub fn px(&self, token: f32, dpi_scale: f32) -> f32 {
        (token * self.metrics.density * dpi_scale.max(0.5)).round()
    }

    /// Compute all metrics scaled for a monitor's DPI (`UI_TOKENS` §4).
    #[must_use]
    pub fn scaled_metrics(&self, dpi_scale: f32) -> ScaledMetrics {
        let dpi = dpi_scale.max(0.5);
        let min_hit_target_px = (24.0 * dpi).round();
        ScaledMetrics {
            dpi_scale: dpi,
            font_body_px: (self.metrics.font_body_px * dpi).round().max(10.0),
            font_title_px: (self.metrics.font_title_px * dpi).round().max(11.0),
            menu_bar_h_px: self.px(self.metrics.menu_bar_h_px, dpi).max(min_hit_target_px),
            toolbar_h_px: self.px(self.metrics.toolbar_h_px, dpi).max(min_hit_target_px),
            page_bar_h_px: self.px(self.metrics.page_bar_h_px, dpi).max(min_hit_target_px),
            panel_header_h_px: self.px(self.metrics.panel_header_h_px, dpi).max(min_hit_target_px),
            row_h_px: self.px(self.metrics.row_h_px, dpi).max(min_hit_target_px),
            min_hit_target_px,
            padding_px: self.px(self.metrics.padding_px, dpi).max(2.0),
            rounding_px: self.px(self.metrics.rounding_px, dpi),
            splitter_px: (self.metrics.splitter_px * dpi).round().max(1.0),
        }
    }

    /// Resolve and validate the TrueType font files and OFL texts under `fonts_dir`.
    pub fn resolve_fonts(&self, fonts_dir: &Path) -> Result<ResolvedFonts, ThemeError> {
        let ui = validate_ttf(&fonts_dir.join(&self.fonts.ui))?;
        let ui_semibold = validate_ttf(&fonts_dir.join(&self.fonts.ui_semibold))?;
        let cjk_fallback = validate_ttf(&fonts_dir.join(&self.fonts.cjk_fallback))?;
        let mut ofl_notices = Vec::new();
        for name in ["OFL-OpenSans.txt", "OFL-NotoSansJP.txt"] {
            let p = fonts_dir.join(name);
            if !p.is_file() {
                return Err(ThemeError::InvalidFont {
                    path: p,
                    reason: "missing SIL OFL 1.1 licence notice".to_owned(),
                });
            }
            ofl_notices.push(p);
        }
        Ok(ResolvedFonts { ui, ui_semibold, cjk_fallback, ofl_notices })
    }
}

fn validate_ttf(path: &Path) -> Result<PathBuf, ThemeError> {
    let bytes = std::fs::read(path)
        .map_err(|source| ThemeError::Io { path: path.to_path_buf(), source })?;
    if bytes.len() < 12 {
        return Err(ThemeError::InvalidFont {
            path: path.to_path_buf(),
            reason: "file smaller than SFNT header".to_owned(),
        });
    }
    let tag = &bytes[..4];
    let valid_sfnt =
        tag == [0x00, 0x01, 0x00, 0x00] || tag == b"OTTO" || tag == b"true" || tag == b"ttcf";
    if !valid_sfnt {
        return Err(ThemeError::InvalidFont {
            path: path.to_path_buf(),
            reason: "invalid SFNT/TTF magic header".to_owned(),
        });
    }
    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_themes_parse() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/themes");
        let mut n = 0;
        for e in std::fs::read_dir(dir)? {
            let p = e?.path();
            if p.extension().is_some_and(|x| x == "toml") {
                let t = Theme::from_toml(&std::fs::read_to_string(&p)?)?;
                assert!(!t.name.is_empty());
                assert!(t.metrics.density > 0.5 && t.metrics.density < 2.0);
                n += 1;
            }
        }
        assert!(n >= 2);
        assert_eq!(Theme::builtin("umbra-dark")?.name, "Umbra Dark");
        assert_eq!(Theme::builtin("umbra-dark-compact")?.name, "Umbra Dark Compact");
        Ok(())
    }

    #[test]
    fn hex_roundtrip() {
        let h = Hex::try_from("#E2563F".to_owned());
        assert_eq!(h, Ok(Hex([0xE2, 0x56, 0x3F, 0xFF])));
        assert!(Hex::try_from("E2563F".to_owned()).is_err());
    }

    #[test]
    fn ui_tokens_contrast_meets_wcag_aa() -> Result<(), Box<dyn std::error::Error>> {
        for id in ["umbra-dark", "umbra-dark-compact"] {
            let theme = Theme::builtin(id)?;
            let c = &theme.colors;
            for bg in [c.panel, c.bar, c.well, c.panel_lo, c.selected] {
                assert!(
                    contrast_ratio(c.text_hi, bg) >= 4.5,
                    "{id}: text_hi contrast {:.2} < 4.5",
                    contrast_ratio(c.text_hi, bg)
                );
                assert!(
                    contrast_ratio(c.text, bg) >= 4.5,
                    "{id}: text contrast {:.2} < 4.5",
                    contrast_ratio(c.text, bg)
                );
                assert!(
                    contrast_ratio(c.text_mid, bg) >= 4.5,
                    "{id}: text_mid contrast {:.2} < 4.5",
                    contrast_ratio(c.text_mid, bg)
                );
            }
            // Secondary text on button tiles uses `text`, not `text_mid` (UI_TOKENS §2).
            assert!(contrast_ratio(c.text, c.tile) >= 4.5);
            // Accent & semantic tokens (UI_TOKENS §3).
            assert!(contrast_ratio(c.accent, c.panel) >= 4.5);
            assert!(contrast_ratio(c.line, c.accent) >= 4.5);
            assert!(contrast_ratio(c.warning, c.panel) >= 4.5);
            assert!(contrast_ratio(c.playhead, c.panel) >= 3.0);
            assert!(contrast_ratio(c.error, c.panel) >= 3.0);
        }
        Ok(())
    }

    #[test]
    fn density_and_per_monitor_dpi_scale_metrics() -> Result<(), Box<dyn std::error::Error>> {
        let regular = Theme::builtin("umbra-dark")?;
        let compact = Theme::builtin("umbra-dark-compact")?;

        let r100 = regular.scaled_metrics(1.0);
        let r150 = regular.scaled_metrics(1.5);
        let c100 = compact.scaled_metrics(1.0);

        assert_eq!(r100.row_h_px, 34.0);
        assert_eq!(r150.row_h_px, 51.0);
        assert_eq!(c100.row_h_px, 24.0); // 28 * 0.85 = 23.8 -> clamped to 24 px min hit target!
        assert!(c100.row_h_px >= c100.min_hit_target_px);
        assert!(r150.panel_header_h_px > r100.panel_header_h_px);
        assert_eq!(r100.splitter_px, 1.0);
        Ok(())
    }

    #[test]
    fn fonts_and_ofl_notices_resolve() -> Result<(), Box<dyn std::error::Error>> {
        let theme = Theme::builtin("umbra-dark")?;
        let fonts_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        let resolved = theme.resolve_fonts(&fonts_dir)?;
        assert!(resolved.ui.is_file());
        assert!(resolved.ui_semibold.is_file());
        assert!(resolved.cjk_fallback.is_file());
        assert_eq!(resolved.ofl_notices.len(), 2);
        Ok(())
    }
}
