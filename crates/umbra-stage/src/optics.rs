//! Shadow-puppet optics (`SPEC_STAGE_PAGE.md` §3).
//!
//! Geometry along the light axis (all distances in cm, positive):
//!
//! ```text
//!   light (diameter D) ---- a ----> puppet layer ---- b ----> diffuser screen
//! ```
//!
//! * Magnification of the shadow on the screen: `M = (a + b) / a`.
//! * Penumbra (half-shadow) radius on the screen for a disk emitter: `r_p = (D / 2) · b / a`.
//!   The umbra shrinks by the same amount, the penumbra grows — the hallmark of
//!   a puppet pulled away from the screen toward the lamp.
//! * Directional light of angular diameter θ: `M = 1`, `r_p = b · tan(θ / 2)`.
//! * The diffuser adds Gaussian scattering `σ_d` (cm). The shadow edge seen by
//!   the camera is the disk kernel of radius `r_p` convolved with `N(0, σ_d²)`;
//!   the GPU pass approximates it with an equivalent Gaussian of
//!   `σ_eq = sqrt((r_p / 2)² + σ_d²)` (a disk of radius r has variance r²/4 per axis).

/// Shadow magnification for a point/spot/area light. Returns `None` when the
/// puppet is at or behind the light (`a <= 0`): no shadow is cast.
#[must_use]
pub fn magnification(a_light_to_object: f32, b_object_to_screen: f32) -> Option<f32> {
    (a_light_to_object > 0.0 && b_object_to_screen >= 0.0)
        .then(|| (a_light_to_object + b_object_to_screen) / a_light_to_object)
}

/// Penumbra radius on the screen (cm) for a disk light of `light_diameter` (cm).
#[must_use]
pub fn penumbra_radius(
    light_diameter: f32,
    a_light_to_object: f32,
    b_object_to_screen: f32,
) -> Option<f32> {
    (a_light_to_object > 0.0 && b_object_to_screen >= 0.0)
        .then(|| 0.5 * light_diameter.max(0.0) * b_object_to_screen / a_light_to_object)
}

/// Penumbra radius (cm) for a directional light with angular diameter in degrees.
#[must_use]
pub fn penumbra_radius_directional(angular_diameter_deg: f32, b_object_to_screen: f32) -> f32 {
    b_object_to_screen.max(0.0) * (0.5 * angular_diameter_deg.to_radians()).tan()
}

/// Equivalent Gaussian sigma (cm) of penumbra disk + diffuser scattering.
#[must_use]
pub fn equivalent_sigma(penumbra_radius_cm: f32, diffuser_sigma_cm: f32) -> f32 {
    ((0.5 * penumbra_radius_cm).powi(2) + diffuser_sigma_cm.powi(2)).sqrt()
}

/// Convert a length on the screen plane (cm) to output pixels, for a screen at
/// distance `screen_distance_cm` from a camera with horizontal FOV `hfov_rad`
/// rendering `width_px` wide.
#[must_use]
pub fn screen_cm_to_px(len_cm: f32, screen_distance_cm: f32, hfov_rad: f32, width_px: u32) -> f32 {
    let visible_width_cm = 2.0 * screen_distance_cm * (0.5 * hfov_rad).tan();
    if visible_width_cm <= 0.0 { 0.0 } else { len_cm * width_px as f32 / visible_width_cm }
}

/// Inverse-square falloff with a soft minimum distance (avoids the singularity
/// when a puppet touches the lamp).
#[must_use]
pub fn inverse_square(intensity: f32, distance_cm: f32, emitter_radius_cm: f32) -> f32 {
    let d2 = distance_cm * distance_cm + emitter_radius_cm * emitter_radius_cm;
    if d2 <= 0.0 { intensity } else { intensity * 10_000.0 / d2 } // normalized so 1 m -> 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puppet_on_screen_is_sharp_and_unscaled() {
        assert_eq!(magnification(100.0, 0.0), Some(1.0));
        assert_eq!(penumbra_radius(10.0, 100.0, 0.0), Some(0.0));
    }

    #[test]
    fn halfway_doubles_size() {
        // Puppet halfway between lamp and screen: shadow is 2x, penumbra = D/2.
        assert_eq!(magnification(50.0, 50.0), Some(2.0));
        assert_eq!(penumbra_radius(4.0, 50.0, 50.0), Some(2.0));
    }

    #[test]
    fn behind_light_casts_nothing() {
        assert_eq!(magnification(0.0, 10.0), None);
        assert_eq!(penumbra_radius(4.0, -5.0, 10.0), None);
    }

    #[test]
    fn sun_penumbra() {
        // Sun ~0.53 deg: 100 cm gap -> ~0.46 cm radius.
        let r = penumbra_radius_directional(0.53, 100.0);
        assert!((r - 0.4625).abs() < 0.01, "{r}");
    }

    #[test]
    fn sigma_combines_in_quadrature() {
        assert!((equivalent_sigma(0.0, 0.3) - 0.3).abs() < 1e-6);
        assert!((equivalent_sigma(0.8, 0.3) - 0.5).abs() < 1e-6);
    }
}
