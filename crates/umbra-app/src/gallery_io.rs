//! Gallery EXR (half) + RON persistence and round-trip verification (`SPEC_COLOR_PAGE.md` §10, M5-07).

use std::path::Path;

use half::f16;
use umbra_core::color_graph::GradeOwner;
use umbra_core::gallery::{
    GalleryStill, GalleryStore, GradeSnapshot, album_dir, load_snapshot_ron, save_snapshot_ron,
};
use umbra_core::project::Project;

use crate::image_seq::{ExrCompression, ExrPixels, ImageSeqError, read_exr_rgba, write_exr_rgba};

/// Grab a still to disk: `<gallery>/stills/<album>/<id>.exr` (half-float) + `.ron` snapshot.
pub fn grab_still_to_disk(
    gallery_root: &Path,
    album: &str,
    id: &str,
    width: usize,
    height: usize,
    rgba32f: &[[f32; 4]],
    snapshot: GradeSnapshot,
) -> Result<GalleryStill, Box<dyn std::error::Error>> {
    let dir = album_dir(gallery_root, album);
    std::fs::create_dir_all(&dir)?;
    let exr_path = dir.join(format!("{id}.exr"));
    let ron_path = dir.join(format!("{id}.ron"));
    let half_buf: Vec<f16> =
        rgba32f.iter().flat_map(|p| p.iter().map(|&v| f16::from_f32(v))).collect();
    write_exr_rgba(
        &exr_path,
        width,
        height,
        ExrCompression::Zip16,
        None,
        &ExrPixels::Half(half_buf),
    )?;
    save_snapshot_ron(&ron_path, &snapshot)?;
    Ok(GalleryStill {
        id: id.to_owned(),
        label: snapshot.label.clone(),
        album: album.to_owned(),
        frame: snapshot.source_frame,
        exr_path: Some(exr_path),
        ron_path: Some(ron_path),
        snapshot,
    })
}

/// Loaded still image pixels alongside its grade snapshot.
#[derive(Debug, Clone)]
pub struct LoadedStill {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[f32; 4]>,
    pub snapshot: GradeSnapshot,
}

/// Destination metadata for grabbing a project still.
#[derive(Debug, Clone, Copy)]
pub struct StillLocation<'a> {
    pub root: &'a Path,
    pub album: &'a str,
    pub id: &'a str,
    pub label: &'a str,
    pub frame: i64,
}

/// Read back a grabbed still EXR frame as RGBA32F pixels alongside its grade snapshot.
pub fn load_still_from_disk(ron_path: &Path) -> Result<LoadedStill, Box<dyn std::error::Error>> {
    let snap = load_snapshot_ron(ron_path)?;
    let exr_path = ron_path.with_extension("exr");
    let img = read_exr_rgba(&exr_path)?;
    let pixels: Vec<[f32; 4]> = match img.pixels {
        ExrPixels::Half(v) => v
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| [c[0].to_f32(), c[1].to_f32(), c[2].to_f32(), c[3].to_f32()])
            .collect(),
        ExrPixels::Float(v) => v.as_chunks::<4>().0.to_vec(),
    };
    Ok(LoadedStill { width: img.width as u32, height: img.height as u32, pixels, snapshot: snap })
}

/// Convenience capture from a live `Project` grade + rendered framebuffer.
pub fn grab_project_still(
    project: &Project,
    owner: &GradeOwner,
    loc: StillLocation<'_>,
    (w, h): (usize, usize),
    rgba32f: &[[f32; 4]],
) -> Result<GalleryStill, Box<dyn std::error::Error>> {
    let snap = GalleryStore::capture_snapshot(project, owner, loc.frame, loc.label);
    grab_still_to_disk(loc.root, loc.album, loc.id, w, h, rgba32f, snap)
}

#[allow(dead_code)]
fn _err_marker(_: ImageSeqError) {}

#[cfg(test)]
mod tests {
    use super::*;
    use umbra_color::node_graph::{CompileMode, GradeImage, eval_node_graph};
    use umbra_core::color_edit;
    use umbra_core::color_graph::ColorNodeKind;
    use umbra_core::gallery::{ApplyGradeMode, apply_grade_to_owner};
    use umbra_core::ids::ClipId;

    #[test]
    fn gallery_grab_apply_roundtrip_reproduces_frame_exactly()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut proj = Project::new("still_rt");
        let owner = GradeOwner::Clip(ClipId::from_u128(7));
        let g = color_edit::ensure_grade_graph_mut(&mut proj, owner.clone());
        if let Some(ColorNodeKind::Corrector(c)) =
            g.nodes.iter_mut().find_map(|n| match &mut n.kind {
                ColorNodeKind::Corrector(_) => Some(&mut n.kind),
                _ => None,
            })
        {
            c.primaries.gain.r = 1.35;
            c.primaries.lift.b = 0.04;
            c.primaries.saturation = 62.0;
        }
        let src = GradeImage {
            width: 8,
            height: 8,
            rgb: (0..64).map(|i| [i as f32 / 64.0, 0.35, 0.25]).collect(),
            key: vec![1.0; 64],
        };
        let orig_ng = color_edit::grade_graph(&proj, &owner).ok_or("missing grade")?.clone();
        let before =
            eval_node_graph(&orig_ng, &src, &[], umbra_color::luma::BT709, CompileMode::Auto, 0)?;
        let rgba: Vec<[f32; 4]> =
            before.rgb.iter().zip(&before.key).map(|(c, &a)| [c[0], c[1], c[2], a]).collect();

        let dir = std::env::temp_dir().join(format!("umbra_gallery_io_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = umbra_core::gallery::gallery_dir(&dir.join("p.umbra"));
        let still = grab_project_still(
            &proj,
            &owner,
            StillLocation { root: &root, album: "Stills 1", id: "001", label: "Hero", frame: 10 },
            (8, 8),
            &rgba,
        )?;
        let ron_path = still.ron_path.ok_or("missing ron path")?;
        let loaded = load_still_from_disk(&ron_path)?;
        assert_eq!((loaded.width, loaded.height), (8, 8));
        let max_exr_err = loaded
            .pixels
            .iter()
            .zip(&rgba)
            .flat_map(|(a, b)| (0..4).map(|c| (a[c] - b[c]).abs()))
            .fold(0.0_f32, f32::max);
        assert!(max_exr_err < 1e-3, "EXR half err {max_exr_err}");

        // Reset grade on a target clip, apply still back, verify bit-exact frame reproduction.
        let target = GradeOwner::Clip(ClipId::from_u128(8));
        let _ = color_edit::ensure_grade_graph_mut(&mut proj, target.clone());
        apply_grade_to_owner(&mut proj, target.clone(), &loaded.snapshot, ApplyGradeMode::Replace)?;
        let applied_ng = color_edit::grade_graph(&proj, &target).ok_or("missing target")?;
        let after =
            eval_node_graph(applied_ng, &src, &[], umbra_color::luma::BT709, CompileMode::Auto, 0)?;
        assert_eq!(after.rgb, before.rgb, "grab-apply must reproduce frame bit-exactly");
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
