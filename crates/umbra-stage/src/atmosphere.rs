//! Aerial perspective / exponential height fog (`SPEC_STAGE_PAGE.md` §6.1).
//!
//! Density `σ(h) = σ0 · exp(-k · h)`. Along a view ray from camera height `h0`
//! to a layer at distance `d` and height `h1`, optical depth is the closed form
//! `τ = σ0 · d · (exp(-k·h0) - exp(-k·h1)) / (k · (h1 - h0))` (→ `σ0·d·exp(-k·h0)` when h1≈h0).
//! Transmittance `T = exp(-τ)`, in-scattered colour `(1 - T) · fog_color`.

#[must_use]
pub fn optical_depth(sigma0: f32, k: f32, h0: f32, h1: f32, distance: f32) -> f32 {
    let dh = h1 - h0;
    if k.abs() < 1e-6 || dh.abs() < 1e-4 {
        sigma0 * distance * (-k * h0).exp()
    } else {
        sigma0 * distance * ((-k * h0).exp() - (-k * h1).exp()) / (k * dh)
    }
}

#[must_use]
pub fn transmittance(tau: f32) -> f32 {
    (-tau.max(0.0)).exp()
}

/// Henyey-Greenstein phase function (god rays forward scattering), `g` in (-1, 1).
#[must_use]
pub fn henyey_greenstein(cos_theta: f32, g: f32) -> f32 {
    let g = g.clamp(-0.99, 0.99);
    let denom = (1.0 + g * g - 2.0 * g * cos_theta).max(1e-6);
    (1.0 - g * g) / (4.0 * std::f32::consts::PI * denom * denom.sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_fog_matches_beer_lambert() {
        let tau = optical_depth(0.01, 0.0, 0.0, 0.0, 100.0);
        assert!((transmittance(tau) - (-1.0f32).exp()).abs() < 1e-6);
    }

    #[test]
    fn height_fog_thins_upward() {
        let low = optical_depth(0.01, 0.01, 0.0, 0.0, 100.0);
        let high = optical_depth(0.01, 0.01, 200.0, 200.0, 100.0);
        assert!(high < low);
        // Sloped ray integrates continuously.
        let slope = optical_depth(0.01, 0.01, 0.0, 200.0, 100.0);
        assert!(slope < low && slope > high);
    }

    #[test]
    fn hg_isotropic_and_normalized_peak() {
        let iso = henyey_greenstein(0.3, 0.0);
        assert!((iso - 1.0 / (4.0 * std::f32::consts::PI)).abs() < 1e-6);
        assert!(henyey_greenstein(1.0, 0.8) > henyey_greenstein(-1.0, 0.8));
    }
}
