use ml_style_eval::{CanonicalTileId, EvalCtx, Feature, create_expression};
use serde_json::{Value, json};
use std::{f64::consts::TAU, hint::black_box, time::Instant};
#[path = "support/ci.rs"]
mod ci;

const CALLS: usize = 10_000;

fn ring(center: f64, radius: f64) -> Vec<[f64; 2]> {
    (0..=256)
        .map(|i| {
            let angle = (i % 256) as f64 * TAU / 256.;
            [center + radius * angle.cos(), center + radius * angle.sin()]
        })
        .collect()
}

fn measure(input: &Value, ty: &'static str, geometry: Vec<Vec<[f64; 2]>>) {
    let expr = create_expression(input, &json!({}), None).unwrap();
    let feature = Feature { geom_type: Some(ty), geometry: Some(geometry), ..Default::default() };
    let mut ctx = EvalCtx {
        feature: Some(&feature),
        canonical: Some(CanonicalTileId { z: 0, x: 0, y: 0 }),
        ..Default::default()
    };
    let expected = expr.evaluate_without_error_handling(&mut ctx).unwrap();
    assert!(expected.truthy(), "{input} returned {expected:?}");
    let mut times = Vec::new();
    let rounds = if ci::SAMPLING { 3 } else { 9 };
    for _ in 0..rounds {
        let start = Instant::now();
        for _ in 0..CALLS {
            black_box(expr.evaluate_without_error_handling(black_box(&mut ctx)).unwrap());
        }
        times.push(start.elapsed());
    }
    times.sort_unstable();
    let elapsed = times[rounds / 2];
    let op = input[0].as_str().unwrap();
    if ci::SAMPLING {
        ci::record(&format!("{op}/{ty}"), elapsed.as_secs_f64() * 1e9 / CALLS as f64);
    } else {
        println!("{op} {ty}, {CALLS} calls: {elapsed:?}");
    }
}

fn main() {
    if !std::env::args().any(|arg| arg == "--bench") {
        return;
    }
    let within = json!(["within", {"type": "Polygon", "coordinates": [ring(0., 10.)]}]);
    measure(&within, "Point", vec![vec![[4096., 4096.]]]);
    measure(&within, "LineString", vec![vec![[4096., 4096.], [4100., 4100.]]]);
    let distance = json!(["distance", {"type": "Point", "coordinates": [20., 10.]}]);
    measure(&distance, "Polygon", vec![ring(4096., 200.)]);
}
