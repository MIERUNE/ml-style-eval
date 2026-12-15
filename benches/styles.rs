//! Exercise filters and paint independently on synthetic features or an MVT.
#[path = "support/gsi.rs"]
mod gsi;
#[path = "support/mvt.rs"]
mod mvt;
#[path = "support/timing.rs"]
mod timing;

use ml_style_eval::{
    EvalCtx, Expression, Feature, FilterBatch, FilterPlan, Globals, LineProgram, Properties, Value,
    style::{Document, LayerType, Paint},
};
use serde_json::json;
use std::{collections::BTreeMap, hint::black_box};
use timing::{now, report};

fn features() -> Vec<Feature> {
    ["primary", "motorway", "secondary", "service", "path", "rail", "waterway", "residential"]
        .into_iter()
        .enumerate()
        .map(|(i, class)| {
            let Value::Object(props) = Value::from_json(&json!({
                "class": class, "subclass": class, "rank": i, "layer": i % 3,
                "vt_code": ([5321, 5322, 5301, 5302, 2701, 2801, 8103, 2703][i]),
                "vt_width": i+1, "ele": i*25, "name": "Example"
            })) else {
                unreachable!()
            };
            Feature { geom_type: Some("LineString"), properties: Properties::Object(props), ..Default::default() }
        })
        .collect()
}

fn predicate(e: &Expression, ctx: &mut EvalCtx) -> bool {
    matches!(e.evaluate(ctx), Value::Bool(true))
}

// Preserve the same output order for comparison, including unsupported inputs.
fn compare<T: PartialEq + std::fmt::Debug, const N: usize>(
    label: &str,
    names: [&str; N],
    mut run: impl FnMut(usize, &mut Vec<T>) -> usize,
) {
    let mut reference = Vec::new();
    run(0, &mut reference);
    if reference.is_empty() {
        report(&format!("  {label}: no cases"));
        return;
    }
    let mut output = Vec::with_capacity(reference.len());
    let mut hits = [0; N];
    for mode in 1..N {
        output.clear();
        hits[mode] = run(mode, &mut output);
        assert_eq!(reference.len(), output.len());
        for (i, (a, b)) in reference.iter().zip(&output).enumerate() {
            assert_eq!(a, b, "{label} {} at index {i}", names[mode]);
        }
    }
    let repeats = 16384usize.div_ceil(reference.len());
    let mut rounds = [[0.; N]; 9];
    for (round, times) in rounds.iter_mut().enumerate() {
        for j in 0..N {
            let mode = (round + j) % N;
            let start = now();
            for _ in 0..repeats {
                output.clear();
                black_box(run(mode, &mut output));
                black_box(&output);
            }
            times[mode] = now() - start;
        }
    }
    let ns: [f64; N] = std::array::from_fn(|mode| {
        let mut t = rounds.map(|times| times[mode]);
        t.sort_unstable_by(f64::total_cmp);
        t[4] * 1e6 / (repeats * reference.len()) as f64
    });
    for mode in 1..N {
        report(&format!(
            "  {label}: {:.1} ns single, {:.1} ns {}, {}/{} results via this path",
            ns[0],
            ns[mode],
            names[mode],
            hits[mode],
            reference.len()
        ));
    }
}

fn compare_filters<'a>(
    label: &str,
    doc: &Document,
    sources: impl Iterator<Item = (Vec<(f64, &'a Feature)>, Vec<std::sync::Arc<Expression>>)>,
) {
    let groups: Vec<_> = sources
        .map(|(inputs, mut filters)| {
            filters.sort_by_key(|f| !FilterBatch::supports(f));
            let eligible = filters.partition_point(|f| FilterBatch::supports(f));
            let refs: Vec<_> = filters[..eligible].iter().map(|f| f.as_ref()).collect();
            let batches = FilterBatch::compile(&refs);
            let mut plans: Vec<FilterPlan> = Vec::new();
            let inputs = inputs
                .into_iter()
                .map(|(zoom, f)| {
                    let index = plans.iter().position(|p| p.zoom_range().contains(&zoom)).unwrap_or_else(|| {
                        plans.push(FilterPlan::compile(&filters, zoom));
                        plans.len() - 1
                    });
                    (zoom, f, index)
                })
                .collect::<Vec<_>>();
            (inputs, filters, batches, plans)
        })
        .collect();
    compare(label, ["single", "grouped", "planned"], |mode, out| {
        let mut hits = 0;
        for (inputs, filters, batches, plans) in &groups {
            for &(zoom, feature, plan) in inputs {
                let mut ctx = EvalCtx {
                    globals: Globals { zoom, global_state: Some(doc.global_state.clone()), ..Default::default() },
                    feature: Some(feature),
                    ..Default::default()
                };
                if mode == 2 {
                    let start = out.len();
                    out.resize(start + filters.len(), false);
                    hits += plans[plan].evaluate(&mut ctx, &mut out[start..]);
                    continue;
                }
                let mut next = 0;
                if mode == 1 {
                    for (range, batch) in batches {
                        out.extend(filters[next..range.start].iter().map(|f| predicate(f, &mut ctx)));
                        let result = batch.evaluate(zoom, feature.geom_type.unwrap(), &feature.properties);
                        for (slot, f) in batch.slots().zip(&filters[range.clone()]) {
                            let b = result.get(slot);
                            hits += usize::from(b.is_some());
                            out.push(b.unwrap_or_else(|| predicate(f, &mut ctx)));
                        }
                        next = range.end;
                    }
                }
                out.extend(filters[next..].iter().map(|f| predicate(f, &mut ctx)));
            }
        }
        hits
    });
}

fn measure(input: &[u8], tile: Option<&mvt::Input>) {
    let style: serde_json::Value = serde_json::from_slice(input).unwrap();
    assert!(style["layers"].as_array().is_some_and(|v| !v.is_empty()));
    drop(Document::parse(style.clone()));
    let mut times = [0.; 9];
    for t in &mut times {
        let input = style.clone();
        let start = now();
        let parsed = Document::parse(input);
        *t = now() - start;
        black_box(parsed);
    }
    let doc = Document::parse(style);
    times.sort_unstable_by(f64::total_cmp);
    report(&format!("  {} layers, Document::parse {:.1} us", doc.layers.len(), times[4] * 1000.));
    let data = features();
    let contexts = |name: Option<&str>| -> Vec<_> {
        if let Some(t) = tile {
            name.and_then(|n| t.layers.get(n)).into_iter().flatten().map(|feature| (t.zoom, feature)).collect()
        } else {
            [6., 10., 14., 16.].into_iter().flat_map(|zoom| data.iter().map(move |feature| (zoom, feature))).collect()
        }
    };
    let selected = |l: &ml_style_eval::style::Layer| {
        tile.is_none_or(|t| {
            l.source.as_deref() == Some(t.source.as_str())
                && l.minzoom <= t.zoom
                && t.zoom < l.maxzoom
                && l.source_layer.as_ref().is_some_and(|k| t.layers.contains_key(k))
        })
    };
    if let Some(t) = tile {
        assert!(doc.layers.iter().any(selected), "No matching style layers for the tile source and zoom");
        report(&format!(
            "  MVT {} at zoom {}, {} features",
            t.source,
            t.zoom,
            t.layers.values().map(Vec::len).sum::<usize>()
        ));
    }
    let mut sources = BTreeMap::new();
    for l in doc.layers.iter().filter(|l| selected(l)) {
        if let Some(f) = l.filter.as_ref()
            && (tile.is_none() || !f.needs_geometry())
        {
            sources.entry((&l.source, &l.source_layer)).or_insert_with(Vec::new).push(f.clone());
        }
    }
    if let Some(tile) = tile {
        for ((_, name), filters) in &sources {
            let Some(name) = name.as_deref() else { continue };
            let features = &tile.layers[name];
            let plan = FilterPlan::compile(filters, tile.zoom);
            let width = filters.len();
            let mut ctx = EvalCtx {
                globals: Globals {
                    zoom: tile.zoom,
                    global_state: Some(doc.global_state.clone()),
                    ..Default::default()
                },
                ..Default::default()
            };
            compare(&format!("filter plan {name}"), ["single", "many"], |mode, out| {
                out.resize(features.len() * width, false);
                if mode == 1 {
                    return plan.evaluate_many(&ctx, features, out) * width;
                }
                for (feature, row) in features.iter().zip(out.chunks_exact_mut(width)) {
                    ctx.feature = Some(feature);
                    plan.evaluate(&mut ctx, row);
                }
                0
            });
        }
    }
    let groups = sources.into_iter().map(|((_, name), filters)| (contexts(name.as_deref()), filters));
    compare_filters("filter", &doc, groups);
    if tile.is_none() {
        gsi::measure(&doc);
    }
    use Paint::*;
    let mut by_layer = BTreeMap::new();
    for l in doc.layers.iter().filter(|l| l.ty == LayerType::Line && selected(l) && !LineProgram::is_shared(l)) {
        let props = [LineOpacity, LineWidth, LineGapWidth, LineOffset, LineBlur].map(|k| l.paint(k));
        if tile.is_some() && (props.iter().any(|p| p.needs_geometry()) || l.paint(LineColor).needs_geometry()) {
            continue;
        }
        let full = LineProgram::build(l);
        let partial = if full.is_none() { LineProgram::build_partial(l) } else { None };
        let name = tile.and(l.source_layer.as_deref());
        by_layer.entry(name).or_insert_with(Vec::new).push((props, l.paint(LineColor), full, partial));
    }
    let mut lines: Vec<_> = by_layer
        .into_iter()
        .map(|(name, programs)| {
            let mut inputs = contexts(name);
            inputs.retain(|(_, f)| f.geom_type == Some("LineString"));
            (inputs, programs)
        })
        .collect();
    let zoom = tile.map_or(15.5, |t| t.zoom);
    let widths: Vec<_> = lines
        .iter()
        .flat_map(|(inputs, programs)| {
            programs.iter().filter_map(move |(props, _, _, _)| {
                let ml_style_eval::PropValue::Expr(e) = props[1] else { return None };
                if e.kind != ml_style_eval::Kind::Composite || inputs.is_empty() {
                    return None;
                }
                Some((inputs, e))
            })
        })
        .collect();
    if !widths.is_empty() {
        let prepare = || widths.iter().map(|(_, e)| e.prepare_zoom(zoom)).collect::<Vec<_>>();
        let mut setup = [0.; 9];
        for t in &mut setup {
            let start = now();
            let plans = prepare();
            *t = now() - start;
            black_box(plans);
        }
        setup.sort_unstable_by(f64::total_cmp);
        report(&format!("  line-width z{zoom}: {:.2} us setup per expression", setup[4] * 1000. / widths.len() as f64));
        // CI also builds this WASM harness against revisions predating Document::prepare_zoom.
        #[cfg(not(target_arch = "wasm32"))]
        let plans = {
            let shared = || {
                let prepared = doc.prepare_zoom(zoom);
                let plans = widths.iter().map(|(_, e)| prepared.expression(e)).collect::<Vec<_>>();
                (prepared, plans)
            };
            let mut times = [0.; 9];
            for t in &mut times {
                let start = now();
                let result = shared();
                *t = now() - start;
                black_box(result);
            }
            times.sort_unstable_by(f64::total_cmp);
            report(&format!(
                "  z{zoom} setup: {:.1} us for {} widths separately, {:.1} us for document and width handles",
                setup[4] * 1000.,
                widths.len(),
                times[4] * 1000.
            ));
            shared().1
        };
        #[cfg(target_arch = "wasm32")]
        let plans = prepare();
        compare("line-width", ["single", "prepared"], |mode, out| {
            let mut ctx = EvalCtx {
                globals: Globals { zoom, global_state: Some(doc.global_state.clone()), ..Default::default() },
                ..Default::default()
            };
            for ((inputs, expr), plan) in widths.iter().zip(&plans) {
                for &(_, feature) in inputs.iter() {
                    ctx.feature = Some(feature);
                    let v = if mode == 0 { expr.evaluate(&mut ctx) } else { plan.evaluate(&mut ctx) };
                    out.push(v.as_f64().unwrap().to_bits());
                }
            }
            out.len()
        });
    }
    let rgb = |v: &Value| match v {
        Value::Color(c) => c.rgb(),
        _ => panic!("expected color"),
    };
    // Keep the per-layer scan order of a renderer. Build plans and select
    // the features once, but start every timed scan with a cold dictionary.
    if let Some(tile) = tile {
        let mut scans = Vec::new();
        for layer in doc.layers.iter().filter(|l| l.ty == LayerType::Line && selected(l)) {
            if layer.filter.as_ref().is_some_and(|f| f.needs_geometry()) {
                continue;
            }
            let (Some(full), Some(fixed)) = (LineProgram::build(layer), LineProgram::build_at_zoom(layer, zoom)) else {
                continue;
            };
            let features = tile.layers[layer.source_layer.as_ref().unwrap()]
                .iter()
                .filter(|f| {
                    let mut ctx = EvalCtx {
                        feature: Some(f),
                        globals: Globals { zoom, global_state: Some(doc.global_state.clone()), ..Default::default() },
                        ..Default::default()
                    };
                    layer.filter.as_ref().is_none_or(|e| predicate(e, &mut ctx))
                })
                .collect::<Vec<_>>();
            scans.push((features, full, fixed));
        }
        compare("line scan", ["single", "batch", "fixed zoom batch"], |mode, out| {
            let mut hits = 0;
            for (features, full, fixed) in &scans {
                let mut batch = if mode == 2 { fixed } else { full }.batch(zoom);
                for f in features {
                    let result = if mode == 0 { full.eval(f, zoom) } else { batch.eval(f) };
                    out.push(result.map(|v| {
                        hits += 1;
                        ([v.opacity, v.width, v.gap, v.offset, v.blur].map(f64::to_bits), rgb(v.color))
                    }));
                }
            }
            hits
        });
    }
    compare("six line properties", ["single", "full", "allow partial"], |mode, out| {
        let mut hits = 0;
        for (inputs, programs) in &mut lines {
            for &(zoom, feature) in inputs.iter() {
                for (props, color, program, partial) in programs.iter_mut() {
                    let result = match (mode, program, partial) {
                        (0, _, _) => None,
                        (_, Some(p), _) => p.eval(feature, zoom),
                        (2, None, Some(p)) => p.eval(feature, zoom, &doc.global_state),
                        _ => None,
                    };
                    if let Some(v) = result {
                        out.push(([v.opacity, v.width, v.gap, v.offset, v.blur], rgb(v.color)));
                        hits += 1;
                    } else {
                        let eval = |p: &ml_style_eval::PropValue| p.eval(zoom, Some(feature), None, &doc.global_state);
                        out.push((props.map(|p| eval(p).as_f64().unwrap()), rgb(&eval(color))));
                    }
                }
            }
        }
        hits
    });
}

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn run_benchmarks(len: usize, tile_len: usize, source_len: usize, zoom: f64) {
    #[link(wasm_import_module = "bench")]
    unsafe extern "C" {
        safe fn read_style(ptr: *mut u8, len: usize);
    }
    let mut input = vec![0; len + tile_len + source_len];
    read_style(input.as_mut_ptr(), input.len());
    let (style, rest) = input.split_at(len);
    let (bytes, source) = rest.split_at(tile_len);
    let tile = (source_len > 0).then(|| mvt::Input::decode(bytes, String::from_utf8(source.to_vec()).unwrap(), zoom));
    measure(style, tile.as_ref());
}

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args().any(|arg| arg == "--bench") {
        let mut args = std::env::args().skip(1).filter(|s| s != "--bench").peekable();
        let tile = if args.next_if(|s| s == "--mvt").is_some() {
            let zoom = args.next().expect("Expected zoom").parse().unwrap();
            let source = args.next().expect("Expected source id");
            let bytes = std::fs::read(args.next().expect("Expected MVT path")).unwrap();
            assert!(args.peek().is_some(), "Expected style JSON path");
            Some(mvt::Input::decode(&bytes, source, zoom))
        } else {
            None
        };
        for path in args {
            report(&path);
            measure(&std::fs::read(path).unwrap(), tile.as_ref());
        }
    }
}
