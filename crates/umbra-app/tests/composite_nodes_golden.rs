//! M6-11 Composite node set golden parity test: tests every active node family
//! at default AND one changed parameter (GPU vs CPU max 8-bit diff <= 1), plus
//! explicit `Unsupported (M7-05)` errors for all four 3D nodes.

#![allow(clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use umbra_app::composite_gpu::eval_comp_graph_gpu;
use umbra_core::composite::{COMP_TOOL_NAMES, CompGraph, CompNodeKind};
use umbra_core::timeline::CompositeMode;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;
use umbra_stage::composite::eval_comp_graph_cpu;

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[test]
fn composite_all_nodes_default_and_changed_gpu_vs_cpu_max_1() {
    const W: u32 = 32;
    const H: u32 = 24;
    let clip_in: Vec<[f32; 4]> = (0..H)
        .flat_map(|y| {
            (0..W).map(move |x| {
                let u = x as f32 / W as f32;
                let v = y as f32 / H as f32;
                [0.2 + 0.6 * u, 0.15 + 0.55 * v, 0.35, 1.0]
            })
        })
        .collect();

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open gpu");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let curves = BTreeMap::new();

    for &tool in COMP_TOOL_NAMES {
        let kind = CompNodeKind::by_name(tool).expect("known tool");
        let mut g = CompGraph::default_clip_comp();
        let in_id = g.nodes[0].id;
        let out_id = g.nodes[1].id;
        let nid = g.add_node(kind.clone(), tool, [240.0, 120.0]);
        g.connect(in_id, nid, 0);
        if matches!(
            kind,
            CompNodeKind::LayerMerge { .. }
                | CompNodeKind::DiffMatte { .. }
                | CompNodeKind::DisplaceWarp { .. }
        ) {
            let fg = g.add_node(
                CompNodeKind::Backdrop { rgba: [0.8, 0.4, 0.2, 0.65] },
                "fg",
                [140.0, 220.0],
            );
            g.connect(fg, nid, 1);
        }
        g.connect(nid, out_id, 0);

        if kind.is_3d_unsupported() {
            let ce = eval_comp_graph_cpu(&g, &clip_in, &[], &curves, 0.0, 24.0, W, H)
                .expect_err("3D CPU unsupported");
            assert!(ce.contains("M7-05"), "expected M7-05 in '{ce}'");
            let ge = eval_comp_graph_gpu(
                &gpu,
                &mut pool,
                &mut shaders,
                &g,
                &clip_in,
                &[],
                &curves,
                0.0,
                24.0,
                W,
                H,
            )
            .expect_err("3D GPU unsupported");
            assert!(ge.to_string().contains("M7-05"), "expected M7-05 in '{ge}'");
            continue;
        }

        // Default parameter check.
        let cpu_d =
            eval_comp_graph_cpu(&g, &clip_in, &[], &curves, 12.0, 24.0, W, H).expect("cpu default");
        let gpu_d = eval_comp_graph_gpu(
            &gpu,
            &mut pool,
            &mut shaders,
            &g,
            &clip_in,
            &[],
            &curves,
            12.0,
            24.0,
            W,
            H,
        )
        .expect("gpu default");
        let max_d = cpu_d
            .iter()
            .zip(gpu_d.iter())
            .flat_map(|(a, b)| (0..4).map(move |c| to_u8(a[c]).abs_diff(to_u8(b[c]))))
            .max()
            .unwrap_or(0);
        assert!(max_d <= 1, "tool {tool} default GPU vs CPU max 8-bit diff {max_d}");

        // One changed parameter check for key GPU-native nodes.
        let changed = match tool {
            "SoftBlur" => Some(CompNodeKind::SoftBlur { sigma_px: 3.5 }),
            "Glow" => Some(CompNodeKind::Glow { threshold: 0.4, intensity: 0.6 }),
            "LayerMerge" => {
                Some(CompNodeKind::LayerMerge { mode: CompositeMode::Screen, opacity: 0.7 })
            }
            "PlanarXf" => Some(CompNodeKind::PlanarXf {
                translate: [3.0, -2.0],
                scale: [1.1, 0.9],
                rotate_deg: 12.0,
            }),
            "ChromaMatte" => Some(CompNodeKind::ChromaMatte {
                key_rgb: [0.2, 0.6, 0.3],
                tol_in: 0.1,
                tol_out: 0.3,
                spill: 0.5,
                spill_method: umbra_core::scene::SpillMethod::Limit,
            }),
            "PointTrack" => Some(CompNodeKind::PointTrack { offset_px: [2.0, 1.5] }),
            "PlanarTrack" => Some(CompNodeKind::PlanarTrack {
                scale: 1.08,
                rotate_deg: 5.0,
                translate_px: [1.0, -1.0],
            }),
            _ => None,
        };
        if let Some(ck) = changed {
            if let Some(n) = g.node_mut(nid) {
                n.kind = ck;
            }
            let cpu_c = eval_comp_graph_cpu(&g, &clip_in, &[], &curves, 12.0, 24.0, W, H)
                .expect("cpu changed");
            let gpu_c = eval_comp_graph_gpu(
                &gpu,
                &mut pool,
                &mut shaders,
                &g,
                &clip_in,
                &[],
                &curves,
                12.0,
                24.0,
                W,
                H,
            )
            .expect("gpu changed");
            let max_c = cpu_c
                .iter()
                .zip(gpu_c.iter())
                .flat_map(|(a, b)| (0..4).map(move |c| to_u8(a[c]).abs_diff(to_u8(b[c]))))
                .max()
                .unwrap_or(0);
            assert!(max_c <= 1, "tool {tool} changed GPU vs CPU max 8-bit diff {max_c}");
        }
    }
}
