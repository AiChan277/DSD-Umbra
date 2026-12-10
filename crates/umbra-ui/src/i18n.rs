//! Localised UI strings loaded from `assets/i18n/*.toml` (`docs/UI_TOKENS.md` §8.1, §8.3).

use crate::pages::{Page, Panel};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use thiserror::Error;

const BUILTIN_EN: &str = include_str!("../../../assets/i18n/en.toml");

#[derive(Debug, Error)]
pub enum I18nError {
    #[error("failed to read localisation file {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("invalid localisation TOML: {0}")]
    Parse(#[from] toml::de::Error),
}

#[derive(Debug, Clone, Deserialize)]
pub struct AppStrings {
    pub name: String,
    pub tagline: String,
    pub about_copyright: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChromeStrings {
    pub tear_off: String,
    pub redock: String,
    pub floating_badge: String,
    pub empty_hint: String,
    pub show_icons_and_labels: String,
    pub show_icons_only: String,
    pub show_page_navigation: String,
    pub project_manager: String,
    pub project_settings: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LocaleStrings {
    pub app: AppStrings,
    pub pages: BTreeMap<String, String>,
    pub panels: BTreeMap<String, String>,
    pub menus: BTreeMap<String, String>,
    pub panel_chrome: ChromeStrings,
    pub features: BTreeMap<String, String>,
}

impl LocaleStrings {
    /// Built-in English UI string table (`assets/i18n/en.toml`).
    pub fn builtin_en() -> Result<Self, I18nError> {
        Ok(toml::from_str(BUILTIN_EN)?)
    }

    /// Load `<i18n_dir>/<lang>.toml`, falling back to built-in English if absent.
    pub fn load(i18n_dir: &Path, lang: &str) -> Result<Self, I18nError> {
        let path = i18n_dir.join(format!("{lang}.toml"));
        if path.is_file() {
            let text =
                std::fs::read_to_string(&path).map_err(|source| I18nError::Io { path, source })?;
            return Ok(toml::from_str(&text)?);
        }
        Self::builtin_en()
    }

    #[must_use]
    pub fn page_title(&self, page: Page) -> &str {
        self.pages.get(page.stable_id()).map_or(page.title(), String::as_str)
    }

    #[must_use]
    pub fn panel_title(&self, panel: Panel) -> &str {
        self.panels.get(panel.stable_id()).map_or(panel.default_title(), String::as_str)
    }

    #[must_use]
    pub fn menu_title<'a>(&'a self, id: &str, fallback: &'a str) -> &'a str {
        self.menus.get(id).map_or(fallback, String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_en_covers_all_pages_and_panels() -> Result<(), Box<dyn std::error::Error>> {
        let s = LocaleStrings::builtin_en()?;
        for page in Page::ALL {
            assert!(
                s.pages.contains_key(page.stable_id()),
                "missing en.toml page entry '{}'",
                page.stable_id()
            );
        }
        for panel in Panel::ALL {
            assert!(
                s.panels.contains_key(panel.stable_id()),
                "missing en.toml panel entry '{}'",
                panel.stable_id()
            );
        }
        assert_eq!(s.app.name, "DSD Umbra");
        Ok(())
    }
}
