//! M8-14 DCTL -> WGSL translation validated directly by `naga` (`VG-STU-002`).

#![allow(clippy::expect_used)]

use std::path::Path;

use umbra_color::dctl::translate_dctl_to_wgsl;
use umbra_gpu::shader_lib::validate;

#[test]
fn studio_m8_14_dctl_translates_to_naga_valid_wgsl() {
    let dctl = r#"
__DEVICE__ float3 transform(int p_Width, int p_Height, int p_X, int p_Y, float p_R, float p_G, float p_B) {
    const float3 out_c = make_float3(p_R * 1.15f, _powf(_fmaxf(p_G, 0.0f), 1.0f), _clampf(p_B, 0.0f, 1.0f));
    return out_c;
}
"#;
    let wgsl = translate_dctl_to_wgsl(dctl).expect("translate dctl");
    validate(Path::new("dctl_test.wgsl"), &wgsl).expect("naga validate translated DCTL WGSL");
}
