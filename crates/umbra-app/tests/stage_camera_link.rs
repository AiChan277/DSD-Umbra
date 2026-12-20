//! M7-07 3D camera link verification (`SPEC_STAGE_PAGE.md` §9.3).
//!
//! Confirms that a 3D object rendered with `Flat3dCamera::from_stage_camera` exhibits
//! parallax equal to a 2D Stage layer at the exact same world depth within `0.25 px`
//! across focal lengths and depths.

#![allow(clippy::expect_used)]

use umbra_stage::camera::{layer_inverse_homography, project_world_point};
use umbra_stage::eval::EvaluatedCamera;
use umbra_stage::flat3d::Flat3dCamera;
use umbra_stage::glam::{Mat4, Vec3, Vec4};

fn make_cam(pos: Vec3, focal_mm: f32) -> EvaluatedCamera {
    EvaluatedCamera {
        id: umbra_core::ids::SceneNodeId::new(),
        world: Mat4::from_translation(pos),
        view: Mat4::from_translation(-pos),
        focal_length_mm: focal_mm,
        sensor_width_mm: 24.89,
        f_stop: 4.0,
        focus_distance_cm: pos.z.abs().max(1.0),
        dof_enabled: false,
    }
}

#[test]
fn camera_link_parallax_3d_matches_2d_within_0_25_px() {
    let w = 1920u32;
    let h = 1080u32;
    for focal_mm in [24.0_f32, 35.0, 50.0, 85.0] {
        for z_world in [0.0_f32, -120.0, -350.0] {
            let cam0 = make_cam(Vec3::new(0.0, 0.0, 200.0), focal_mm);
            let cam1 = make_cam(Vec3::new(15.0, -6.0, 200.0), focal_mm);

            let (p0_2d, _) =
                project_world_point(&cam0, Vec3::new(0.0, 0.0, z_world), w, h).expect("project p0");
            let (p1_2d, _) =
                project_world_point(&cam1, Vec3::new(0.0, 0.0, z_world), w, h).expect("project p1");

            // Check 2D homography center matches analytic projection.
            let layer_world = Mat4::from_translation(Vec3::new(0.0, 0.0, z_world));
            let inv_h =
                layer_inverse_homography(&cam1, layer_world, [100.0, 100.0], 256, 256, w, h)
                    .expect("homography");
            let src_c = inv_h * Vec3::new(p1_2d.x, p1_2d.y, 1.0);
            let su = src_c.x / src_c.z;
            let sv = src_c.y / src_c.z;
            assert!((su - 128.0).abs() <= 0.25, "2D homography X drift {su}");
            assert!((sv - 128.0).abs() <= 0.25, "2D homography Y drift {sv}");

            // Check linked 3D camera parallax matches 2D layer parallax.
            let f0 = Flat3dCamera::from_stage_camera(&cam0, w, h);
            let f1 = Flat3dCamera::from_stage_camera(&cam1, w, h);
            let proj_px = |fc: &Flat3dCamera| {
                let c = fc.view_proj * Vec4::new(0.0, 0.0, z_world, 1.0);
                (((c.x / c.w) * 0.5 + 0.5) * w as f32, (0.5 - (c.y / c.w) * 0.5) * h as f32)
            };
            let p0_3d = proj_px(&f0);
            let p1_3d = proj_px(&f1);
            let dx_err = ((p1_3d.0 - p0_3d.0) - (p1_2d.x - p0_2d.x)).abs();
            let dy_err = ((p1_3d.1 - p0_3d.1) - (p1_2d.y - p0_2d.y)).abs();
            assert!(
                dx_err <= 0.25 && dy_err <= 0.25,
                "focal={focal_mm} z={z_world}: parallax error ({dx_err}, {dy_err}) > 0.25 px"
            );
        }
    }
}
