//! Physical camera model (`SPEC_STAGE_PAGE.md` §5.2).

/// Horizontal field of view (radians) from focal length and sensor width (mm).
#[must_use]
pub fn hfov(focal_mm: f32, sensor_width_mm: f32) -> f32 {
    2.0 * (sensor_width_mm / (2.0 * focal_mm.max(1e-3))).atan()
}

/// Thin-lens circle-of-confusion diameter on the sensor (mm) for an object at
/// `object_cm` when focused at `focus_cm`:
/// `c = |S2 - S1| / S2 · f² / (N · (S1 - f))`.
#[must_use]
pub fn coc_mm(focal_mm: f32, f_stop: f32, focus_cm: f32, object_cm: f32) -> f32 {
    let f = focal_mm;
    let s1 = focus_cm * 10.0;
    let s2 = object_cm * 10.0;
    if s2 <= 0.0 || s1 <= f || f_stop <= 0.0 {
        return 0.0;
    }
    ((s2 - s1).abs() / s2) * (f * f) / (f_stop * (s1 - f))
}

/// CoC diameter in output pixels.
#[must_use]
pub fn coc_px(coc_mm: f32, sensor_width_mm: f32, width_px: u32) -> f32 {
    coc_mm * width_px as f32 / sensor_width_mm.max(1e-3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fov_50mm_super35() {
        let deg = hfov(50.0, 24.89).to_degrees();
        assert!((deg - 28.0).abs() < 0.3, "{deg}");
    }

    #[test]
    fn in_focus_has_zero_coc_and_grows_away() {
        assert!(coc_mm(50.0, 2.8, 300.0, 300.0).abs() < 1e-6);
        let near = coc_mm(50.0, 2.8, 300.0, 150.0);
        let far = coc_mm(50.0, 2.8, 300.0, 3000.0);
        assert!(near > 0.0 && far > 0.0);
        // Stopping down shrinks the blur.
        assert!(coc_mm(50.0, 8.0, 300.0, 150.0) < near);
    }
}
