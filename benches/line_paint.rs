//! Six line paint properties per feature, comparing the line programs with the
//! general property and layer scans. Preparation, new scans and reused scans are timed apart.
#[path = "support/timing.rs"]
mod timing;

use ml_style_vm::{
    Environment, EvalContext, Feature, Properties, TagTable, Value,
    plan::{
        LayerPlan, LayerScan, LineBatch, LineProgram, LineValues, PartialLinePlan, PartialLineProgram, PropertyPlan,
        PropertyScan,
    },
    style::{CompiledLayers, Layer, Paint, StyleCompiler},
};
use serde_json::{Value as J, json};
use std::{hint::black_box, sync::Arc};
use timing::{now, report};

const ZOOM: f64 = 14.5;
const LAYERS: u32 = 10;
const KEYS: [Paint; 6] = {
    use Paint::*;
    [LineOpacity, LineWidth, LineGapWidth, LineOffset, LineBlur, LineColor]
};
const METHODS: [(&str, bool); 9] = [
    ("individual", false),
    ("line program", false),
    ("fixed-zoom line batch", true),
    ("partial line scan", true),
    ("property scan", true),
    ("filters, individual", false),
    ("filters, fixed-zoom line batch", true),
    ("filters, layer scan per feature", true),
    ("filters, layer scan in bulk", true),
];

type Row = (usize, [u64; 5], J);
type Sink<'s> = &'s mut dyn FnMut(usize, [f64; 5], &Value);

fn median(mut times: [f64; 9]) -> f64 {
    times.sort_by(f64::total_cmp);
    times[4]
}

// Every feature belongs to one layer by class. Three more attributes vary its paint.
fn features(count: u32, order: &str) -> (Vec<Feature>, Vec<u32>) {
    let mut ids: Vec<u32> = (0..count).collect();
    if order == "shuffled" {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for i in (1..ids.len()).rev() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ids.swap(i, (seed % (i as u64 + 1)) as usize);
        }
    }
    let values = (0..LAYERS)
        .map(|i| Value::from(format!("c{i}").as_str()))
        .chain(["bridge", "tunnel", "road"].map(Value::from))
        .chain([0., 1.].map(Value::Number))
        .collect();
    let tags =
        ids.iter().flat_map(|i| [0, i % LAYERS, 1, LAYERS + i / LAYERS % 3, 2, LAYERS + 3 + i / 30 % 2]).collect();
    let table = Arc::new(TagTable::new(vec!["class".into(), "brunnel".into(), "ramp".into()], values, tags));
    let features = (0..count).map(|i| Feature::new(Properties::tags(table.clone(), i * 6..i * 6 + 6))).collect();
    (features, ids.iter().map(|i| i % LAYERS).collect())
}

fn style() -> J {
    let layers: Vec<J> = (0..LAYERS)
        .map(|i| {
            // The width reads two attributes, so a cache for one attribute cannot hold it.
            let ramp = json!(["case", ["==", ["get", "ramp"], 1], 0.75, 1]);
            let width = json!(["*", ["match", ["get", "brunnel"], "bridge", 1.5, 1.], ramp]);
            json!({
                "id": format!("l{i}"), "type": "line", "source": "s", "source-layer": "a",
                "filter": ["==", ["get", "class"], format!("c{i}")],
                "paint": {
                    "line-width": ["interpolate", ["exponential", 1.2], ["zoom"], 10, ["*", width, i + 1], 18, ["*", width, 8 * (i + 1)]],
                    "line-gap-width": ["match", ["get", "brunnel"], "bridge", 2, 0],
                    "line-opacity": ["case", ["==", ["get", "ramp"], 1], 0.5, 1],
                    "line-color": ["match", ["get", "brunnel"], "tunnel", "#888", "#fff"],
                    "line-blur": 0.5
                }
            })
        })
        .collect();
    json!({"version": 8, "layers": layers})
}

struct Setup<'a> {
    layers: &'a CompiledLayers,
    features: &'a [Feature],
    buckets: &'a [Vec<usize>],
    programs: &'a [Option<LineProgram>],
    fixed: &'a [Option<LineProgram>],
    partial: &'a [Option<PartialLinePlan>],
    properties: &'a [PropertyPlan],
    plan: &'a LayerPlan,
}

// Scans kept between passes, one set per method that has any.
struct Scans<'a> {
    batches: [Vec<Option<LineBatch<'a>>>; 2],
    partial: Vec<Option<PartialLineProgram<'a>>>,
    properties: Vec<PropertyScan<'a>>,
    layers: [LayerScan<'a>; 2],
}

impl<'a> Scans<'a> {
    fn new(s: &Setup<'a>) -> Self {
        let batches = || s.fixed.iter().map(|p| p.as_ref().map(|p| p.batch(ZOOM))).collect();
        Self {
            batches: [batches(), batches()],
            partial: s.partial.iter().map(|p| p.as_ref().map(PartialLinePlan::scan)).collect(),
            properties: s.properties.iter().map(|p| p.scan(&ml_style_vm::Environment::at_zoom(ZOOM))).collect(),
            layers: std::array::from_fn(|_| s.plan.scan(&Environment::at_zoom(ZOOM))),
        }
    }
}

fn row(values: &[Value]) -> ([f64; 5], &Value) {
    (std::array::from_fn(|i| values[i].as_f64().unwrap()), &values[5])
}

fn individual(layer: &Layer, ctx: &EvalContext, feature: usize, sink: Sink) {
    let values = KEYS.map(|key| layer.paint(key).evaluate(ctx));
    let (numbers, color) = row(&values);
    sink(feature, numbers, color);
}

// A line program declines some inputs. The caller then evaluates each property, as a renderer would.
fn line(values: Option<LineValues>, layer: &Layer, ctx: &EvalContext, feature: usize, sink: Sink) -> usize {
    let Some(v) = values else {
        individual(layer, ctx, feature, sink);
        return 0;
    };
    sink(feature, [v.opacity, v.width, v.gap, v.offset, v.blur], v.color);
    1
}

// Run one method over every feature. Methods 0 to 4 start from the features each
// filter accepted. The others also decide which layer a feature belongs to.
// Returns the number of rows that a line program produced.
fn run<'a>(method: usize, fresh: bool, s: &Setup<'a>, kept: &mut Scans<'a>, sink: Sink) -> usize {
    let mut ctx = EvalContext::at_zoom(ZOOM);
    let mut fast = 0;
    if method < 5 {
        for (index, (layer, bucket)) in s.layers.iter().zip(s.buckets).enumerate() {
            let mut batch = s.fixed[index].as_ref().filter(|_| fresh && method == 2).map(|p| p.batch(ZOOM));
            let mut partial = s.partial[index].as_ref().filter(|_| fresh && method == 3).map(PartialLinePlan::scan);
            let mut properties =
                (fresh && method == 4).then(|| s.properties[index].scan(&ml_style_vm::Environment::at_zoom(ZOOM)));
            for &i in bucket {
                ctx.set_feature(&s.features[i]);
                match method {
                    0 => individual(layer, &ctx, i, sink),
                    1 => fast += line(s.programs[index].as_ref().and_then(|p| p.evaluate(&ctx)), layer, &ctx, i, sink),
                    2 => {
                        let batch = if fresh { &mut batch } else { &mut kept.batches[0][index] };
                        fast += line(batch.as_mut().and_then(|b| b.evaluate(&ctx)), layer, &ctx, i, sink);
                    }
                    3 => {
                        let scan = if fresh { &mut partial } else { &mut kept.partial[index] };
                        fast += line(scan.as_mut().and_then(|p| p.evaluate(&ctx)), layer, &ctx, i, sink);
                    }
                    _ => {
                        let scan = if fresh { properties.as_mut().unwrap() } else { &mut kept.properties[index] };
                        let (numbers, color) = row(scan.evaluate(&s.features[i]));
                        sink(i, numbers, color);
                    }
                }
            }
        }
        return fast;
    }
    if method >= 7 {
        let mut new = fresh.then(|| s.plan.scan(ctx.environment()));
        let scan = new.as_mut().unwrap_or(&mut kept.layers[method - 7]);
        if method == 8 {
            scan.evaluate_many(s.features, |i, _, values| {
                let (numbers, color) = row(values);
                sink(i, numbers, color);
            })
            .unwrap();
            return 0;
        }
        for (i, feature) in s.features.iter().enumerate() {
            scan.evaluate(feature, |_, values| {
                let (numbers, color) = row(values);
                sink(i, numbers, color);
            })
            .unwrap();
        }
        return 0;
    }
    let mut new: Vec<_> = if fresh && method == 6 {
        s.fixed.iter().map(|p| p.as_ref().map(|p| p.batch(ZOOM))).collect()
    } else {
        Vec::new()
    };
    for (i, feature) in s.features.iter().enumerate() {
        ctx.set_feature(feature);
        for (index, layer) in s.layers.iter().enumerate() {
            if layer.filter().is_some_and(|filter| !filter.evaluate(&ctx).is_truthy()) {
                continue;
            }
            if method == 5 {
                individual(layer, &ctx, i, sink);
                continue;
            }
            let batch = if fresh { &mut new[index] } else { &mut kept.batches[1][index] };
            fast += line(batch.as_mut().and_then(|b| b.evaluate(&ctx)), layer, &ctx, i, sink);
        }
    }
    fast
}

fn section(count: u32, order: &str) {
    let (features, classes) = features(count, order);
    let style = style();
    let layers = StyleCompiler::new(&style).compile();
    let buckets: Vec<Vec<usize>> =
        (0..LAYERS).map(|layer| (0..features.len()).filter(|&i| classes[i] == layer).collect()).collect();

    // Build what each method needs for all layers. Expressions keep their
    // programs for a zoom interval, so repeated builds exclude that first cost.
    let build = [
        |layers: &CompiledLayers| drop(black_box(layers.iter().map(LineProgram::build).collect::<Vec<_>>())),
        |layers: &CompiledLayers| {
            drop(black_box(layers.iter().map(|l| LineProgram::build_at_zoom(l, ZOOM)).collect::<Vec<_>>()))
        },
        |layers: &CompiledLayers| drop(black_box(layers.iter().map(PartialLinePlan::build).collect::<Vec<_>>())),
        |layers: &CompiledLayers| {
            drop(black_box(layers.iter().map(|l| l.prepare_properties(KEYS).unwrap()).collect::<Vec<_>>()))
        },
        |layers: &CompiledLayers| {
            // The first scan now builds the filter program for this interval.
            let plan = LayerPlan::from_layers(layers.iter(), KEYS).unwrap();
            drop(black_box(plan.scan(&Environment::at_zoom(ZOOM))));
        },
    ];
    let mut times = [[0.; 5]; 9];
    for (round, slot) in times.iter_mut().enumerate() {
        for k in 0..5 {
            let which = (round + k) % 5;
            let start = now();
            for _ in 0..16 {
                build[which](&layers);
            }
            slot[which] = (now() - start) * 1e3 / 16.;
        }
    }
    let [a, b, c, d, e] = std::array::from_fn(|which| median(times.map(|round| round[which])));
    report(&format!("{count} features, {order}"));
    report(&format!(
        "  preparation of {LAYERS} layers: line program {a:.1} us, fixed zoom {b:.1} us, partial {c:.1} us, \
         property plans {d:.1} us, layer plan + first scan {e:.1} us"
    ));

    let programs: Vec<_> = layers.iter().map(LineProgram::build).collect();
    let fixed: Vec<_> = layers.iter().map(|l| LineProgram::build_at_zoom(l, ZOOM)).collect();
    let partial: Vec<_> = layers.iter().map(PartialLinePlan::build).collect();
    let properties: Vec<_> = layers.iter().map(|l| l.prepare_properties(KEYS).unwrap()).collect();
    let plan = LayerPlan::from_layers(layers.iter(), KEYS).unwrap();
    let setup = Setup {
        layers: &layers,
        features: &features,
        buckets: &buckets,
        programs: &programs,
        fixed: &fixed,
        partial: &partial,
        properties: &properties,
        plan: &plan,
    };
    let mut kept = Scans::new(&setup);

    // Every method and both kinds of scan must return the same six values for each feature.
    let mut collect = |method, fresh| {
        let mut rows: Vec<Row> = Vec::new();
        let fast = run(method, fresh, &setup, &mut kept, &mut |i, numbers, color| {
            rows.push((i, numbers.map(f64::to_bits), color.to_json()))
        });
        rows.sort_by_key(|row| row.0);
        (rows, fast)
    };
    let (expected, _) = collect(0, false);
    assert_eq!(expected.len(), features.len());
    let mut fast = [0; METHODS.len()];
    for (method, (name, scans)) in METHODS.iter().enumerate() {
        for fresh in [false, true, false] {
            let (rows, hits) = collect(method, fresh);
            assert!(rows == expected, "{name} differs from individual evaluation");
            fast[method] = hits;
            if !scans {
                break;
            }
        }
    }

    let passes = (16384 / features.len()).max(1);
    let mut time = |method: usize, fresh: bool| {
        let start = now();
        for _ in 0..passes {
            run(method, fresh, &setup, &mut kept, &mut |i, numbers, color| {
                black_box((i, numbers, color));
            });
        }
        (now() - start) * 1e6 / (passes * features.len()) as f64
    };
    // A WebAssembly engine can still be optimizing a path when it first becomes hot.
    let warm = now();
    while cfg!(target_arch = "wasm32") && now() - warm < 400. {
        for method in 0..METHODS.len() {
            black_box((time(method, false), time(method, true)));
        }
    }
    let mut times = [[[0.; 2]; METHODS.len()]; 9];
    for (round, slot) in times.iter_mut().enumerate() {
        for k in 0..METHODS.len() * 2 {
            let path = (round + k) % (METHODS.len() * 2);
            let (method, fresh) = (path / 2, path % 2 == 1);
            if fresh && !METHODS[method].1 {
                continue;
            }
            slot[method][fresh as usize] = time(method, fresh);
        }
    }
    for (method, (name, scans)) in METHODS.iter().enumerate() {
        let [reused, new] = std::array::from_fn(|kind| median(times.map(|round| round[method][kind])));
        let programs = if matches!(method, 1 | 2 | 3 | 6) {
            format!(", {} of {} rows from a line program", fast[method], features.len())
        } else {
            String::new()
        };
        if *scans {
            report(&format!("  {name}: new scan {new:.1} ns, reused scan {reused:.1} ns{programs}"));
        } else {
            report(&format!("  {name}: {reused:.1} ns{programs}"));
        }
    }
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn run_benchmarks() {
    report("ns per feature for six line paint properties. Rows named `filters` also select the layer");
    for count in [16, 4096] {
        for order in ["shuffled", "cycled"] {
            section(count, order);
        }
    }
}

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args().any(|arg| arg == "--bench") {
        run_benchmarks();
    }
}
