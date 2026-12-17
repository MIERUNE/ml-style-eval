//! Time successive edits and source-layer scans separately from JSON and MVT decoding.
#[path = "support/mvt.rs"]
mod mvt;
#[path = "support/style_runner.rs"]
mod style_runner;
#[path = "support/timing.rs"]
mod timing;
use ml_style_vm::{
    EvalContext, Value,
    plan::LayerPlan,
    style::{LayerType, Paint, Style, StyleCompiler},
};
use serde_json::{Value as J, json};
use std::{hint::black_box, time::Duration};
use timing::{now, report};

fn elapsed(start: f64) -> Duration {
    Duration::from_secs_f64((now() - start) / 1000.)
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort_unstable();
    times[times.len() / 2]
}

fn edits(style: &J) {
    let mut compiler = StyleCompiler::default();
    let _ = compiler.compile(style);
    let mut full = vec![];
    let mut reused = vec![];
    for i in 0..11 {
        let mut next = style.clone();
        let Some(layer) = next["layers"].as_array_mut().and_then(|ls| ls.iter_mut().find(|l| l["type"] == "line"))
        else {
            return;
        };
        if layer["paint"].is_null() {
            layer["paint"] = json!({});
        }
        layer["paint"]["line-width"] = json!(["+", i, ["number", ["get", "width"], 1]]);

        let start = now();
        let reference = Style::parse(&next);
        full.push(elapsed(start));
        let start = now();
        let result = compiler.compile(&next).into_parts();
        reused.push(elapsed(start));
        match reference {
            Ok(style) => {
                assert!(result.1.iter().all(|d| d.severity != ml_style_vm::style::Severity::Error));
                assert_eq!(style.layers().len(), result.0.layers().len());
            }
            Err(errors) => assert_eq!(errors.as_ref(), result.1),
        }
    }
    report(&format!(
        "single edit, validated full {:?}, incremental {:?}, reused {}/{} programs",
        median(full),
        median(reused),
        compiler.reused_expressions(),
        compiler.cached_expressions()
    ));
}

fn scan(style: &J, tile: &mvt::Input) {
    use Paint::*;
    let compiler = Style::parse_lenient(style.clone());
    let layers = compiler.layers();
    let mut matches = 0;
    let mut direct = Duration::ZERO;
    let mut planned = Duration::ZERO;
    let mut bulk = Duration::ZERO;
    for (source_layer, features) in &tile.layers {
        for (ty, keys) in [
            (LayerType::Line, &[LineWidth, LineOpacity, LineColor, LineGapWidth, LineOffset, LineBlur][..]),
            (LayerType::Fill, &[FillColor, FillOpacity]),
            (LayerType::Circle, &[CircleRadius, CircleColor, CircleOpacity]),
            (LayerType::Symbol, &[TextColor, TextOpacity, IconOpacity]),
        ] {
            let group: Vec<_> = layers
                .iter()
                .filter(|item| {
                    let l = item;
                    l.layer_type() == &ty
                        && l.source() == Some(&tile.source)
                        && l.source_layer() == Some(source_layer)
                        && !l.needs_geometry()
                        && !l.is_hidden(&EvalContext::at_zoom(tile.zoom))
                })
                .collect();
            if group.is_empty() {
                continue;
            }
            let plan = LayerPlan::new(group.iter().copied(), keys.iter().copied()).unwrap();

            let mut ctx = EvalContext::default();
            ctx.set_zoom(tile.zoom);
            ctx = ctx.with_global_state(compiler.global_state().clone());
            let mut scan = plan.scan(ctx.environment());
            let mut times = [vec![], vec![], vec![]];
            let mut reference = vec![];
            for round in 0..10 {
                for k in 0..3 {
                    let mode = (round + k) % 3;
                    let start = now();
                    let mut count = 0;
                    let mut accept = |feature: usize, layer: usize, values: &[Value]| {
                        black_box((feature, layer, values));
                        if round == 0 {
                            let row = (feature, layer, values.iter().map(Value::to_json).collect::<Vec<_>>());
                            if mode == 0 {
                                reference.push(row)
                            } else {
                                assert_eq!(reference[count], row, "{source_layer} {count}");
                            }
                        }
                        count += 1;
                    };
                    if mode == 2 {
                        scan.evaluate_many(features, accept).unwrap();
                    } else {
                        for (i, f) in features.iter().enumerate() {
                            ctx.set_feature(f);
                            if mode == 1 {
                                scan.evaluate(f, |index, v| accept(i, index, v)).unwrap();
                                continue;
                            }
                            for (index, entry) in group.iter().enumerate() {
                                let layer = entry;
                                if layer.filter().is_some_and(|p| !p.evaluate(&ctx).is_truthy()) {
                                    continue;
                                }
                                let mut row = [const { Value::Null }; 6];
                                for (v, key) in row.iter_mut().zip(keys) {
                                    *v = layer.paint(*key).evaluate(&ctx);
                                }
                                accept(i, index, &row[..keys.len()]);
                            }
                        }
                    }
                    if round > 0 {
                        times[mode].push(elapsed(start));
                    }
                    assert_eq!(count, reference.len());
                }
            }
            matches += reference.len();
            let [a, b, c] = times;
            bulk += median(c);
            direct += median(a);
            planned += median(b);
        }
    }
    assert!(matches > 0, "no matching features");
    report(&format!("{matches} matching rows, individual {direct:?}, planned {planned:?}, bulk {bulk:?}"));
}

fn measure(input: &[u8], tile: Option<&mvt::Input>) {
    let style = serde_json::from_slice(input).unwrap();
    edits(&style);
    if let Some(input) = tile {
        scan(&style, input);
    }
}

fn main() {
    style_runner::run();
}
