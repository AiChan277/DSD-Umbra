//! Gate VG-FFI-001: the cxx bridge links, round-trips data, maps native errors,
//! and the C++ LUT reference matches analytic expectations.

use umbra_ffi::{CubeLut, FfiError, Status};

/// Build a 3D cube of size `n` from a function.
fn cube(n: u32, f: impl Fn([f32; 3]) -> [f32; 3]) -> String {
    let mut s = format!("TITLE \"test\"\nLUT_3D_SIZE {n}\n");
    let last = (n - 1) as f32;
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let o = f([r as f32 / last, g as f32 / last, b as f32 / last]);
                s.push_str(&format!("{:.7} {:.7} {:.7}\n", o[0], o[1], o[2]));
            }
        }
    }
    s
}

#[test]
fn identity_cube_is_identity() -> Result<(), FfiError> {
    let lut = CubeLut::parse(&cube(17, |c| c))?;
    assert_eq!(lut.size_3d(), 17);
    assert_eq!(lut.title(), "test");
    for rgb in [[0.0, 0.0, 0.0], [0.123, 0.456, 0.789], [1.0, 1.0, 1.0], [0.9, 0.1, 0.5]] {
        let o = lut.apply(rgb);
        for c in 0..3 {
            assert!((o[c] - rgb[c]).abs() < 1e-6, "{rgb:?} -> {o:?}");
        }
    }
    Ok(())
}

#[test]
fn tetrahedral_is_exact_for_affine_luts_and_trilinear_agrees() -> Result<(), FfiError> {
    // Any affine map is reproduced exactly by tetrahedral interpolation.
    let f = |c: [f32; 3]| {
        [0.2 + 0.5 * c[0] + 0.1 * c[2], 0.8 * c[1] + 0.05, 0.3 * c[0] + 0.3 * c[1] + 0.3 * c[2]]
    };
    let lut = CubeLut::parse(&cube(5, f))?;
    for rgb in [[0.11, 0.62, 0.93], [0.5, 0.5, 0.5], [0.97, 0.03, 0.4]] {
        let (o, t, e) = (lut.apply(rgb), lut.apply_trilinear(rgb), f(rgb));
        for c in 0..3 {
            assert!((o[c] - e[c]).abs() < 1e-5);
            assert!((t[c] - e[c]).abs() < 1e-5);
        }
    }
    Ok(())
}

#[test]
fn shaper_plus_cube_and_input_range() -> Result<(), FfiError> {
    let text = "LUT_1D_SIZE 2\nLUT_1D_INPUT_RANGE 0.0 2.0\nLUT_3D_SIZE 2\n0 0 0\n1 1 1\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
    let lut = CubeLut::parse(text)?;
    assert_eq!((lut.size_1d(), lut.size_3d()), (2, 2));
    let o = lut.apply([1.0, 2.0, 0.0]); // shaper halves the input range
    assert!((o[0] - 0.5).abs() < 1e-6 && (o[1] - 1.0).abs() < 1e-6 && o[2].abs() < 1e-6);
    Ok(())
}

#[test]
fn malformed_lut_is_an_error_not_a_crash() {
    assert!(CubeLut::parse("LUT_3D_SIZE 2\n0 0 0\n").is_err());
    assert!(CubeLut::parse("BOGUS 1\n").is_err());
    assert!(CubeLut::parse("LUT_3D_SIZE 1\n0 0 0\n").is_err());
}

#[test]
fn backends_report_and_unsupported_maps_cleanly() {
    let media = umbra_ffi::media_backend_info();
    if !media.ffmpeg_enabled {
        let r = umbra_ffi::probe_media("does-not-matter.mov");
        assert!(matches!(r, Err(FfiError::Native { status: Status::Unsupported, .. })), "{r:?}");
    }
    let color = umbra_ffi::color_backend_info();
    assert!(color.ocio_enabled || !color.message.is_empty());
    let _ = umbra_ffi::model3d_backend_info();
}

#[test]
fn dxgi_memory_budget_and_watcher_roundtrip() {
    let adapters = umbra_ffi::dxgi_enumerate_adapters();
    if cfg!(target_os = "windows") {
        assert!(!adapters.is_empty(), "Windows should report at least one DXGI adapter");
        let first = &adapters[0];
        assert!(first.found);
        let q = umbra_ffi::dxgi_query_adapter_memory(
            first.vendor_id,
            first.device_id,
            &first.description,
        );
        assert!(q.found);
        assert_eq!(q.vendor_id, first.vendor_id);
        assert_eq!(q.device_id, first.device_id);
        assert!(q.local.queried, "QueryVideoMemoryInfo(LOCAL) must populate queried=true");
        assert!(q.local.budget_bytes > 0 || q.shared_sys_bytes > 0);
        let watcher = umbra_ffi::DxgiBudgetWatcher::open(
            first.vendor_id,
            first.device_id,
            &first.description,
        );
        let cur = watcher.current();
        assert!(cur.found);
        if first.vendor_id != 0x1414 {
            assert!(watcher.is_registered());
        }
        let _ = watcher.poll_changed();
    } else {
        assert!(adapters.is_empty());
    }
}
