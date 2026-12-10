//! Gate VG-SHD-001: every non-library WGSL file under `shaders/` expands its
//! includes and passes naga parsing + validation. User FX examples must also
//! carry a valid `@fx` header.

use std::path::PathBuf;
use umbra_gpu::{shader_lib, user_fx};

fn shaders_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders")
}

#[test]
fn all_shaders_validate() -> Result<(), Box<dyn std::error::Error>> {
    let root = shaders_root();
    let files = shader_lib::collect_wgsl(&root)?;
    assert!(!files.is_empty(), "no shaders found under {}", root.display());
    let mut failures = Vec::new();
    let mut checked = 0usize;
    for f in &files {
        if shader_lib::is_library(&root, f) {
            continue;
        }
        let mut src = shader_lib::preprocess(&root, f)?;
        if f.components().any(|c| c.as_os_str() == "user_fx_examples") {
            let manifest = user_fx::parse(&src)?;
            src = format!("{}{}", user_fx::uniform_struct(&manifest), src);
        }
        if let Err(e) = shader_lib::validate(f, &src) {
            failures.push(e.to_string());
        }
        checked += 1;
    }
    assert!(failures.is_empty(), "{} shader(s) failed:\n{}", failures.len(), failures.join("\n\n"));
    assert!(checked > 0);
    Ok(())
}
