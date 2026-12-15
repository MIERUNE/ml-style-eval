//! Measure creation and repeated sampling separately. No renderer or external data.
use ml_style_eval::{EvalCtx, Value, create_expression};
use serde_json::json;
use std::hint::black_box;
#[path = "support/ci.rs"]
mod ci;
#[path = "support/timing.rs"]
mod timing;
use timing::{now, report};

const SAMPLES: usize = 1024;
const REPEATS: usize = 64;

fn median(mut run: impl FnMut()) -> f64 {
    run();
    const ROUNDS: usize = if ci::SAMPLING { 1 } else { 9 };
    let mut times = std::array::from_fn::<_, ROUNDS, _>(|_| {
        let start = now();
        run();
        now() - start
    });
    times.sort_unstable_by(f64::total_cmp);
    times[ROUNDS / 2] * 1e6
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn run_benchmarks() {
    let spec = json!({"type":"color"});
    let positions = (0..SAMPLES).map(|i| i as f64 / (SAMPLES - 1) as f64).collect::<Vec<_>>();
    for op in ["interpolate", "interpolate-lab", "interpolate-hcl", "interpolate-oklab", "interpolate-oklch"] {
        let input = json!([
            op,
            ["linear"],
            ["zoom"],
            0,
            "#ff000000",
            0.2,
            "#52bb8a",
            0.5,
            "#0044ee80",
            0.8,
            "#eee",
            1,
            "#fe4278"
        ]);
        let compile = || create_expression(black_box(&input), &spec, None).unwrap();
        let init = median(|| {
            for _ in 0..128 {
                black_box(compile());
            }
        }) / 128.;
        let expr = compile();
        let mut ctx = EvalCtx::default();
        let scalar = median(|| {
            for _ in 0..REPEATS {
                for &z in black_box(&positions) {
                    ctx.globals.zoom = z;
                    let Value::Color(c) = expr.evaluate_without_error_handling(&mut ctx).unwrap() else { panic!() };
                    black_box(c);
                }
            }
        }) / (REPEATS * SAMPLES) as f64;
        let ramp = expr.color_ramp().unwrap();
        let batch = median(|| {
            for _ in 0..REPEATS {
                for c in ramp.samples(black_box(&positions).iter().copied()) {
                    black_box(c.unwrap());
                }
            }
        }) / (REPEATS * SAMPLES) as f64;
        if ci::SAMPLING {
            ci::record(&format!("{op}/compile"), init);
            ci::record(&format!("{op}/evaluate"), scalar);
            ci::record(&format!("{op}/batch"), batch);
        } else {
            report(&format!("{op:20} compile {init:8.1} ns  evaluate {scalar:6.1} ns  batch {batch:6.1} ns"));
        }
    }
}

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args().any(|arg| arg == "--bench") {
        run_benchmarks();
    }
}
