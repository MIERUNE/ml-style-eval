//! Cost of reading global state in layer scans. Each case compares state bound at
//! compilation with state read during evaluation, with and without overrides.
#[path = "support/timing.rs"]
mod timing;

use ml_style_vm::{
    EvalContext, Feature, GlobalState, Properties, TagTable, Value,
    plan::{LayerPlan, LayerScan},
    style::{CompiledLayers, Paint, StyleCompiler},
};
use serde_json::{Value as J, json};
use std::{collections::BTreeSet, hint::black_box, sync::Arc};
use timing::{now, report};

const ZOOM: f64 = 14.;
const FEATURES: u32 = 4096;
const CLASSES: u32 = 10;
const BRUNNELS: [&str; 3] = ["bridge", "tunnel", "road"];

type Rows = Vec<(usize, usize, Vec<J>)>;

fn median(mut times: [f64; 9]) -> f64 {
    times.sort_by(f64::total_cmp);
    times[4]
}

// Each feature has one of ten classes and one of three brunnel values from a shared
// dictionary. The order decides how many combinations a scan sees before a repeat.
fn features(order: &str) -> (Vec<Feature>, usize) {
    let mut ids: Vec<u32> = (0..FEATURES).collect();
    match order {
        "contiguous" => ids.sort_by_key(|i| (i % CLASSES, i / CLASSES % 3)),
        "shuffled" => {
            let mut seed = 0x9E37_79B9_7F4A_7C15u64;
            for i in (1..ids.len()).rev() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                ids.swap(i, (seed % (i as u64 + 1)) as usize);
            }
        }
        // Every combination appears once before any of them repeats.
        _ => {}
    }
    let values = (0..CLASSES).map(|i| Value::from(format!("c{i}").as_str())).chain(BRUNNELS.map(Value::from)).collect();
    let tags = ids.iter().flat_map(|i| [0, i % CLASSES, 1, CLASSES + i / CLASSES % 3]).collect();
    let table = Arc::new(TagTable::new(vec!["class".into(), "brunnel".into()], values, tags));
    let distinct = ids[..32].iter().map(|i| i % (CLASSES * 3)).collect::<BTreeSet<_>>().len();
    ((0..FEATURES).map(|i| Feature::new(Properties::tags(table.clone(), i * 4..i * 4 + 4))).collect(), distinct)
}

// `reads` names the part that uses global state: the filter, a color that depends on
// state alone, a number that also reads the feature, all of them or none.
fn style(kind: &str, count: u32, reads: &str) -> J {
    let on = |part: &str| reads == "all" || reads == part;
    let hide = if on("filter") { json!(["global-state", "hide"]) } else { json!("tunnel") };
    let scale = if on("number") { json!(["global-state", "scale"]) } else { json!(2) };
    let color = if on("color") { json!(["case", ["global-state", "dark"], "#fff", "#000"]) } else { json!("#000") };
    let number = |bridge: f64, other: f64| json!(["*", ["match", ["get", "brunnel"], "bridge", bridge, other], scale]);
    let layers: Vec<J> = (0..count)
        .map(|i| {
            let paint = if kind == "line" {
                let opacity = json!(["match", ["get", "class"], "c0", 1, 0.5]);
                json!({"line-width": number(3., 2.), "line-color": color, "line-opacity": opacity})
            } else {
                json!({"fill-opacity": number(0.5, 0.25), "fill-color": color})
            };
            json!({
                "id": format!("l{i}"), "type": kind, "source": "s", "source-layer": "a",
                "filter": ["all", ["==", ["get", "class"], format!("c{i}")], ["!=", ["get", "brunnel"], hide]],
                "paint": paint
            })
        })
        .collect();
    let state = json!({"hide": {"default": "tunnel"}, "scale": {"default": 2}, "dark": {"default": false}});
    json!({"version": 8, "layers": layers, "state": state})
}

fn context<'a>(state: Option<&GlobalState>) -> EvalContext<'a> {
    let mut globals = ml_style_vm::Globals::at_zoom(ZOOM);
    globals.global_state = state.cloned();
    EvalContext::with_globals(globals)
}

fn row(values: &[Value]) -> Vec<J> {
    values.iter().map(Value::to_json).collect()
}

fn individual(layers: &CompiledLayers, keys: &[Paint], state: Option<&GlobalState>, features: &[Feature]) -> Rows {
    let mut ctx = context(state);
    let mut rows = vec![];
    for (i, feature) in features.iter().enumerate() {
        ctx.set_feature(feature);
        for (index, layer) in layers.iter().enumerate() {
            if layer.filter().is_none_or(|filter| filter.evaluate(&ctx).is_truthy()) {
                rows.push((i, index, keys.iter().map(|key| layer.paint(*key).evaluate(&ctx).to_json()).collect()));
            }
        }
    }
    rows
}

fn bulk(scan: &mut LayerScan, features: &[Feature]) -> Rows {
    let mut rows = vec![];
    scan.evaluate_many(features, |feature, layer, values| rows.push((feature, layer, row(values)))).unwrap();
    rows
}

fn each(scan: &mut LayerScan, features: &[Feature]) -> Rows {
    let mut rows = vec![];
    for (i, feature) in features.iter().enumerate() {
        scan.evaluate(feature, |layer, values| rows.push((i, layer, row(values)))).unwrap();
    }
    rows
}

fn case(kind: &str, count: u32, reads: &str, features: &[Feature]) {
    use Paint::*;
    let keys: &[Paint] = if kind == "line" { &[LineWidth, LineColor, LineOpacity] } else { &[FillOpacity, FillColor] };
    let style = style(kind, count, reads);
    let bound = StyleCompiler::new(&style).compile();
    let dynamic = StyleCompiler::new(&style).with_dynamic_global_state().compile();
    let defaults = GlobalState::from_values(&json!({"hide": "tunnel", "scale": 2, "dark": false})).unwrap();
    let changed = GlobalState::from_values(&json!({"hide": "bridge", "scale": 3, "dark": true})).unwrap();
    let modes = [(&bound, None), (&dynamic, None), (&dynamic, Some(&defaults))];
    let plans = modes.map(|(layers, _)| LayerPlan::from_layers(layers.iter(), keys.iter().copied()).unwrap());
    let mut scans = [0, 1, 2].map(|i| plans[i].scan(context(modes[i].1).environment()));

    // All paths must agree before timing. The overrides repeat the declared defaults.
    let expected = individual(&bound, keys, None, features);
    assert!(!expected.is_empty());
    for (scan, (layers, state)) in scans.iter_mut().zip(modes) {
        assert_eq!(individual(layers, keys, state, features), expected, "{kind} {reads} individual");
        assert_eq!(bulk(scan, features), expected, "{kind} {reads} bulk");
        assert_eq!(each(scan, features), expected, "{kind} {reads} per feature");
    }
    // A different state needs its own scan. The existing scans retain their snapshots.
    let other = individual(&dynamic, keys, Some(&changed), features);
    assert_eq!(other != expected, reads != "none");
    for i in 1..3 {
        let mut changed_scan = plans[i].scan(context(Some(&changed)).environment());
        assert_eq!(bulk(&mut changed_scan, features), other);
        assert_eq!(each(&mut changed_scan, features), other);
        assert_eq!(bulk(&mut scans[i], features), expected);
        assert_eq!(each(&mut scans[i], features), expected);
    }

    // Paths 0 to 2 pass all features at once. Paths 3 and 4 set one feature at a time.
    let mut run = |path: usize| {
        let (mode, passes) = if path < 3 { (path, 8) } else { (path - 3, 2) };

        let start = now();
        for _ in 0..passes {
            if path < 3 {
                scans[mode]
                    .evaluate_many(features, |feature, layer, values| {
                        black_box((feature, layer, values));
                    })
                    .unwrap();
                continue;
            }
            for feature in features {
                scans[mode]
                    .evaluate(feature, |layer, values| {
                        black_box((layer, values));
                    })
                    .unwrap();
            }
        }
        (now() - start) * 1e6 / (passes * features.len()) as f64
    };
    // A WebAssembly engine can still be optimizing a path when it first becomes hot.
    let warm = now();
    while cfg!(target_arch = "wasm32") && now() - warm < 200. {
        for path in 0..5 {
            black_box(run(path));
        }
    }
    let mut times = [[0.; 5]; 9];
    for (round, slot) in times.iter_mut().enumerate() {
        for k in 0..5 {
            let path = (round + k) % 5;
            slot[path] = run(path);
        }
    }
    let [a, b, c, d, e] = std::array::from_fn(|path| median(times.map(|round| round[path])));
    report(&format!(
        "  {count} {kind} layers, state in {reads}: bulk {a:.1} / {b:.1} / {c:.1} ns, per feature {d:.1} / {e:.1} ns"
    ));
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn run_benchmarks() {
    report("ns per feature. bulk: bound / dynamic / dynamic with overrides. per feature: bound / dynamic");
    for order in ["contiguous", "shuffled", "cycled"] {
        let (features, distinct) = features(order);
        report(&format!("{order}: {distinct} attribute combinations among the first 32 of {FEATURES} features"));
        for reads in ["none", "filter", "color", "number", "all"] {
            case("line", 10, reads, &features);
        }
        // Fewer layers and other paint keys take different paths through a scan.
        for (kind, count) in [("line", 4), ("fill", 10)] {
            for reads in ["none", "all"] {
                case(kind, count, reads, &features);
            }
        }
    }
}

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args().any(|arg| arg == "--bench") {
        run_benchmarks();
    }
}
