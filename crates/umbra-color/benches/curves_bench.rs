//! Criterion benchmarks for curve baking and evaluation (`M4-09`).

use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;
use umbra_color::curves::{apply_from_lut, bake_curves_lut};
use umbra_color::luma::BT709;
use umbra_core::color_graph::Curves;

fn bench_curves(c: &mut Criterion) {
    let curves = Curves {
        y: vec![[0.0, 0.0], [0.25, 0.20], [0.5, 0.55], [0.75, 0.82], [1.0, 1.0]],
        hue_vs_sat: vec![
            [0.0, 1.2],
            [0.166, 0.9],
            [0.333, 1.15],
            [0.5, 1.0],
            [0.666, 1.1],
            [0.833, 0.95],
        ],
        ..Curves::default()
    };
    c.bench_function("curves_bake_1024x9", |b| b.iter(|| bake_curves_lut(black_box(&curves))));
    let lut = bake_curves_lut(&curves);
    c.bench_function("curves_eval_4096_px", |b| {
        b.iter(|| {
            let mut acc = 0.0_f32;
            for i in 0..4096u32 {
                let t = i as f32 / 4096.0;
                let o =
                    apply_from_lut(&curves, &lut, [t, (t * 0.7).fract(), (t * 1.3).fract()], BT709);
                acc += o[0];
            }
            black_box(acc)
        });
    });
}

criterion_group!(benches, bench_curves);
criterion_main!(benches);
