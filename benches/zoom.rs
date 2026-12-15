//! Cost of preparing an expression for one feature at a time as the camera moves.
#[path = "support/timing.rs"]
mod timing;

use ml_style_eval::{EvalCtx, Feature, Properties, Value, create_expression};
use serde_json::json;
use std::hint::black_box;
use timing::{now, report};

fn median(mut times: [f64; 9]) -> f64 {
    times.sort_by(f64::total_cmp);
    times[4]
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn run_benchmarks() {
    let labels: Vec<_> = (0..32).collect();
    let base = json!(["match", ["get", "kind"], labels, ["number", ["get", "width"]], -0.0]);
    let input = json!([
        "interpolate",
        ["exponential", 1.2],
        ["zoom"],
        4,
        ["*", 0.5, base],
        9,
        base,
        12,
        ["*", 3.2, base],
        16,
        ["*", 9, base],
        20,
        ["*", 72, base]
    ]);
    let expr = create_expression(&input, &json!({"type":"number"}), None).unwrap();
    let features: Vec<_> = (0..40)
        .map(|i| {
            let Value::Object(props) = Value::from_json(&json!({"kind":i,"width":i as f64 * 1.25})) else {
                unreachable!()
            };
            Feature { properties: Properties::Object(props), ..Default::default() }
        })
        .collect();

    // Start with distinct, unprepared expressions. Keep parsing and destruction outside the timer.
    let cold = median(std::array::from_fn(|_| {
        let fresh = vec![expr.clone(); 64];
        let mut plans = Vec::with_capacity(fresh.len());
        let start = now();
        plans.extend(fresh.iter().map(|e| e.prepare_zoom(14.25)));
        let elapsed = now() - start;
        elapsed * 1000. / black_box(plans).len() as f64
    }));
    report(&format!("first preparation: {cold:.2} us"));
    let mut seed = 7u32;
    for name in ["fixed", "continuous", "random"] {
        let zooms: Vec<_> = (0..1024)
            .map(|i| match name {
                "fixed" => 14.25,
                "continuous" => 4.01 + i as f64 * 15.98 / 1024.,
                _ => {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    4.01 + seed as f64 / u32::MAX as f64 * 15.98
                }
            })
            .collect();
        let mut ctx = EvalCtx::default();
        let mut output = vec![0; zooms.len()];
        let mut run = |mode, out: &mut [u64]| {
            for (i, &zoom) in zooms.iter().enumerate() {
                ctx.feature = Some(&features[i % features.len()]);
                ctx.globals.zoom = zoom;
                let v = match mode {
                    0 => expr.evaluate(&mut ctx),
                    1 => expr.prepare_zoom(zoom).evaluate(&mut ctx),
                    _ => {
                        black_box(expr.prepare_zoom(zoom));
                        continue;
                    }
                };
                out[i] = v.as_f64().unwrap().to_bits();
            }
            black_box(out);
        };
        run(0, &mut output);
        let expected = output.clone();
        run(1, &mut output);
        assert_eq!(expected, output);
        let mut times = [[0.; 3]; 9];
        for (i, round) in times.iter_mut().enumerate() {
            for j in 0..3 {
                let mode = (i + j) % 3;
                let start = now();
                run(mode, &mut output);
                round[mode] = (now() - start) * 1e6 / zooms.len() as f64;
            }
        }
        let [ordinary, combined, prepare] = std::array::from_fn(|mode| median(times.map(|round| round[mode])));
        report(&format!(
            "{name}: evaluate {ordinary:.1} ns, prepare + evaluate {combined:.1} ns, prepare {prepare:.1} ns"
        ));
    }
}

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args().any(|arg| arg == "--bench") {
        run_benchmarks();
    }
}
