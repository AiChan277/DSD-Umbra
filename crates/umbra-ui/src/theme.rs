//! Theme & density engine. Themes are TOML files (`assets/themes/*.toml`);
//! every colour used by panel code comes from [`Theme`] (no literals in panels, gate VG-UI-002).

use serde::{Deserialize, Serialize};

/// sRGB hex colour `"#RRGGBB"` or `"#RRGGBBAA"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hex(pub [u8; 4]);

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fonts {
    pub ui: String,
    pub ui_semibold: String,
    pub cjk_fallback: String,
    pub icons: String,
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

    /// A size token after density scaling and DPI.
    #[must_use]
    pub fn px(&self, token: f32, dpi_scale: f32) -> f32 {
        (token * self.metrics.density * dpi_scale).round()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_themes_parse() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/themes");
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
        Ok(())
    }

    #[test]
    fn hex_roundtrip() {
        let h = Hex::try_from("#E2563F".to_owned());
        assert_eq!(h, Ok(Hex([0xE2, 0x56, 0x3F, 0xFF])));
        assert!(Hex::try_from("E2563F".to_owned()).is_err());
    }
}
