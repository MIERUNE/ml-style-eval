//! Time successive edits and source-layer scans separately from JSON and MVT decoding.
#[path = "support/mvt.rs"]
mod mvt;
use ml_style_eval::{
    EvalCtx, Value,
    style::{Document, IncrementalCompiler, LayerPlan, LayerType, Paint, StyleCompiler},
};
use serde_json::{Value as J, json};
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort_unstable();
    times[times.len() / 2]
}

fn edits(style: &J) {
    let mut compiler = IncrementalCompiler::default();
    compiler.update(style.clone());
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
        let copy = next.clone();
        let start = Instant::now();
        let reference = Document::parse_with_diagnostics(copy);
        full.push(start.elapsed());
        let start = Instant::now();
        let result = compiler.update(next);
        reused.push(start.elapsed());
        assert_eq!(reference.1, result.1);
        assert_eq!(reference.0.layers.len(), result.0.layers.len());
    }
    println!(
        "single edit, validated full {:?}, incremental {:?}, reused {}/{} programs",
        median(full),
        median(reused),
        compiler.reused_expressions(),
        compiler.cached_expressions()
    );
}

fn scan(style: &J, tile: &mvt::Input) {
    use Paint::*;
    let compiler = StyleCompiler::new(style);
    let layers = compiler.compile_filtered();
    let mut matches = 0;
    let mut direct = Duration::ZERO;
    let mut planned = Duration::ZERO;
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
                    let l = item.layer();
                    l.ty == ty
                        && l.source.as_ref() == Some(&tile.source)
                        && l.source_layer.as_ref() == Some(source_layer)
                        && !l.needs_geometry
                        && !l.is_hidden(tile.zoom, compiler.global_state())
                })
                .collect();
            if group.is_empty() {
                continue;
            }
            let plan = LayerPlan::new(group.iter().copied(), keys.iter().copied(), tile.zoom).unwrap();
            let mut scan = plan.scan(tile.zoom);
            let mut ctx = EvalCtx::default();
            ctx.globals.zoom = tile.zoom;
            ctx.globals.global_state = Some(compiler.global_state().clone());
            let mut times = [vec![], vec![]];
            let mut reference = vec![];
            for round in 0..10 {
                for k in 0..2 {
                    let mode = (round + k) % 2;
                    let start = Instant::now();
                    let mut count = 0;
                    for f in features {
                        ctx.feature = Some(f);
                        let mut accept = |id: &str, values: &[Value]| {
                            black_box((id, values));
                            if round == 0 {
                                let row = (id.to_owned(), values.iter().map(Value::to_json).collect::<Vec<_>>());
                                if mode == 0 {
                                    reference.push(row)
                                } else {
                                    assert_eq!(reference[count], row, "{source_layer} {count}");
                                }
                            }
                            count += 1;
                        };
                        if mode == 1 {
                            scan.evaluate(&mut ctx, |layer, v| accept(&layer.id, v));
                        } else {
                            for entry in &group {
                                let layer = entry.layer();
                                if layer.filter.as_ref().is_some_and(|p| !p.evaluate(&mut ctx).truthy()) {
                                    continue;
                                }
                                let mut row = [const { Value::Null }; 6];
                                for (v, key) in row.iter_mut().zip(keys) {
                                    *v = layer.paint(*key).evaluate(&mut ctx);
                                }
                                accept(&layer.id, &row[..keys.len()]);
                            }
                        }
                    }
                    if round > 0 {
                        times[mode].push(start.elapsed());
                    }
                    assert_eq!(count, reference.len());
                }
            }
            matches += reference.len();
            let [a, b] = times;
            direct += median(a);
            planned += median(b);
        }
    }
    assert!(matches > 0, "no matching features");
    println!("{matches} matching rows, individual {direct:?}, planned {planned:?}");
}

fn main() {
    let mut args = std::env::args().skip(1);
    if !args.any(|a| a == "--bench") {
        return;
    }
    let mut args = std::env::args().skip(1).filter(|a| a != "--bench").peekable();
    let tile = if args.peek().is_some_and(|a| a == "--mvt") {
        args.next();
        let z = args.next().unwrap().parse().unwrap();
        let src = args.next().unwrap();
        Some(mvt::Input::decode(&std::fs::read(args.next().unwrap()).unwrap(), src, z))
    } else {
        None
    };
    for path in args {
        println!("{path}");
        let style = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        edits(&style);
        if let Some(input) = &tile {
            scan(&style, input);
        }
    }
}
