//! Build-time SDF icon atlas (`docs/design/icons/**/*.svg`, `docs/UI_TOKENS.md` §6).

#[cfg(test)]
#[path = "atlas_gen.rs"]
mod atlas_gen;

/// One icon glyph packed into [`ATLAS_SDF`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconEntry {
    /// Relative identifier without extension, e.g. `"pages/page-media"` or `"tools/play"`.
    pub id: &'static str,
    /// Subdirectory category, e.g. `"pages"` or `"tools"`.
    pub category: &'static str,
    /// File stem, e.g. `"page-media"` or `"play"`.
    pub name: &'static str,
    /// Pixel rectangle `[x, y, width, height]` inside [`ATLAS_SDF`].
    pub px_rect: [u32; 4],
    /// Normalized texture coordinates `[u0, v0]`..`[u1, v1]`.
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
}

/// Raw 8-bit SDF pixels (`ATLAS_WIDTH * ATLAS_HEIGHT` bytes, `128` = stroke edge).
pub const ATLAS_SDF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon_atlas.bin"));

include!(concat!(env!("OUT_DIR"), "/icon_atlas.rs"));

/// Every packed icon entry in deterministic sorted order.
#[must_use]
pub fn all() -> &'static [IconEntry] {
    ICON_ENTRIES
}

/// Look up an icon by `"pages/page-media"`, `"page-media"`, or `"page-media.svg"`.
#[must_use]
pub fn find(query: &str) -> Option<&'static IconEntry> {
    let q = query.strip_suffix(".svg").unwrap_or(query);
    ICON_ENTRIES.iter().find(|e| e.id == q || e.name == q)
}

/// Convert the single-channel SDF atlas to straight-white RGBA8 (`[255, 255, 255, alpha]`)
/// with crisp anti-aliased coverage for immediate-mode UI texture upload.
#[must_use]
pub fn atlas_rgba_aa(edge_softness_px: f32) -> Vec<u8> {
    let half_band = (edge_softness_px / ICON_SDF_SPREAD_PX * 127.0).max(1.0);
    let mut rgba = Vec::with_capacity(ATLAS_SDF.len() * 4);
    for &sdf in ATLAS_SDF {
        let t = ((f32::from(sdf) - (128.0 - half_band)) / (2.0 * half_band)).clamp(0.0, 1.0);
        let smooth = t * t * (3.0 - 2.0 * t);
        let a = (smooth * 255.0).round() as u8;
        rgba.extend_from_slice(&[255, 255, 255, a]);
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Page;
    use std::path::PathBuf;

    #[test]
    fn every_icon_renders_into_sdf_atlas_without_missing_glyphs()
    -> Result<(), Box<dyn std::error::Error>> {
        let icons_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/icons");
        let built = atlas_gen::build_atlas(&icons_dir)?;
        assert_eq!(built.width, ATLAS_WIDTH);
        assert_eq!(built.height, ATLAS_HEIGHT);
        assert_eq!(built.sdf_bytes, ATLAS_SDF);
        assert_eq!(built.source_files.len(), all().len());
        assert_eq!(built.icons.len(), all().len());
        assert!(all().len() >= 35, "expected all page + tool icons, got {}", all().len());

        for (b, e) in built.icons.iter().zip(all().iter()) {
            assert_eq!(b.id, e.id);
            assert_eq!(b.category, e.category);
            assert_eq!(b.name, e.name);
            assert_eq!(b.px_rect, e.px_rect);
            assert!(
                b.inside_pixels > 0 && b.outside_pixels > 0,
                "icon '{}' failed to render ink/background (in={}, out={})",
                b.id,
                b.inside_pixels,
                b.outside_pixels
            );
            assert!(
                b.max_border_sdf < 128,
                "icon '{}' clipped cell border (max_border_sdf={})",
                b.id,
                b.max_border_sdf
            );
        }

        // Every page icon referenced by Page::ALL must resolve cleanly.
        for page in Page::ALL {
            assert!(
                find(page.icon()).is_some(),
                "missing page icon '{}' for {:?}",
                page.icon(),
                page
            );
        }

        let rgba = atlas_rgba_aa(1.0);
        assert_eq!(rgba.len(), ATLAS_SDF.len() * 4);
        Ok(())
    }
}
