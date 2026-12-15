#![no_main]

use ml_style_eval::{CanonicalTileId, EvalCtx, Feature, Globals, Properties, Value, create_expression};
use serde_json::{Value as Json, json};
use std::time::{Duration, Instant};

// Flag unusually slow compilations or evaluations separately from libFuzzer's
// per-input timeout. Allow headroom for scheduling delays under load.
const SLOW: Duration = Duration::from_secs(1);

fn features() -> Vec<Feature> {
    let Value::Object(props) = Value::from_json(&json!({"x": 2, "y": -0.0, "class": "road", "name": "ab"})) else {
        unreachable!()
    };
    let shapes: [(&'static str, Vec<Vec<[f64; 2]>>); 4] = [
        ("Point", vec![vec![[4096.0, 4096.0]]]),
        ("LineString", vec![vec![[0.0, 0.0], [8192.0, 8192.0], [100.0, 8000.0]]]),
        ("Polygon", vec![vec![[0.0, 0.0], [8192.0, 0.0], [8192.0, 8192.0], [0.0, 0.0]]]),
        // Rings without area, which classify into no polygon.
        ("Polygon", vec![vec![[1.0, 1.0], [1.0, 1.0], [1.0, 1.0]], vec![[2.0, 2.0], [2.0, 2.0], [2.0, 2.0]]]),
    ];
    shapes
        .into_iter()
        .map(|(ty, geometry)| Feature {
            geom_type: Some(ty),
            properties: Properties::Object(props.clone()),
            geometry: Some(geometry),
            ..Default::default()
        })
        .collect()
}

/// # Safety
/// libFuzzer supplies a readable buffer of `size` bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn LLVMFuzzerTestOneInput(data: *const u8, size: usize) -> i32 {
    if size == 0 {
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, size) };
    let Ok(input) = serde_json::from_slice::<Json>(bytes) else { return -1 };
    let features = features();
    let canonical = Some(CanonicalTileId { z: 3, x: 4, y: 2 });
    for spec in [json!({}), json!({"type":"number"}), json!({"type":"boolean"}), json!({"type":"string"})] {
        let start = Instant::now();
        let compiled = create_expression(&input, &spec, None);
        assert!(start.elapsed() < SLOW, "compiling took {:?}", start.elapsed());
        let Ok(expr) = compiled else { continue };
        for feature in &features {
            for zoom in [0., 2., 14.5] {
                let mut ctx = EvalCtx {
                    feature: Some(feature),
                    canonical,
                    globals: Globals { zoom, ..Default::default() },
                    ..Default::default()
                };
                let start = Instant::now();
                let _ = expr.evaluate_without_error_handling(&mut ctx);
                assert!(start.elapsed() < SLOW, "evaluating took {:?}", start.elapsed());
            }
        }
    }
    0
}
