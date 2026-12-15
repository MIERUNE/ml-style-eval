//! The native and wasm32 runners use the same expressions, features and timing loop.
use ml_style_eval::{EvalCtx, Expression, Feature, Globals, Properties, TagTable, Value, create_expression};
use serde_json::{Value as Json, json};
use std::{hint::black_box, sync::Arc};

#[path = "support/ci.rs"]
mod ci;

const CALLS: usize = 384 * 1024;
const ROUNDS: usize = if ci::SAMPLING { 1 } else { 9 };

fn cases() -> Vec<(&'static str, &'static str, Json)> {
    vec![
        ("step", "number", json!(["step", ["number", ["get", "rank"]], 0, 2, 1, 5, 2, 10, 3, 15, 4])),
        (
            "feature_curve",
            "number",
            json!([
                "interpolate",
                ["linear"],
                ["+", 1, ["*", 0.5, ["number", ["get", "rank"]]]],
                0,
                1,
                3,
                2,
                6,
                5,
                10,
                12,
                14,
                20
            ]),
        ),
        (
            "reuse",
            "number",
            json!([
                "let",
                "r",
                ["+", 1, ["*", 0.5, ["number", ["get", "rank"]]]],
                ["/", ["var", "r"], ["+", 2, ["var", "r"]]]
            ]),
        ),
        ("equality", "boolean", json!(["==", ["get", "class"], "primary"])),
        (
            "road_width",
            "number",
            json!([
                "let",
                "w",
                ["sqrt", ["abs", ["number", ["get", "rank"]]]],
                [
                    "interpolate",
                    ["exponential", 1.4],
                    ["zoom"],
                    8,
                    ["max", 0.5, ["*", 0.25, ["var", "w"]]],
                    12,
                    ["case", ["==", ["get", "class"], "primary"], ["+", 1, ["var", "w"]], ["var", "w"]],
                    16,
                    ["min", 18, ["*", ["var", "w"], ["+", 2, ["var", "w"]]]]
                ]
            ]),
        ),
        (
            "predicate",
            "boolean",
            json!([
                "all",
                ["has", "rank"],
                ["any", ["==", ["get", "class"], "primary"], [">", ["number", ["get", "rank"]], 4]]
            ]),
        ),
        (
            "choice",
            "color",
            json!(["match", ["get", "class"], ["primary", "secondary"], "#fc0", "street", "#888", "#113355"]),
        ),
        (
            "arithmetic",
            "number",
            json!([
                "let",
                "r",
                ["number", ["get", "rank"]],
                [
                    "case",
                    ["==", ["get", "class"], "primary"],
                    ["+", 3, ["*", 0.4, ["var", "r"]]],
                    ["+", 1, ["*", 0.25, ["var", "r"]]]
                ]
            ]),
        ),
        (
            "curve",
            "number",
            json!([
                "interpolate",
                ["linear"],
                ["zoom"],
                8,
                ["+", 1, ["*", 0.12, ["number", ["get", "rank"]]]],
                16,
                [
                    "let",
                    "r",
                    ["number", ["get", "rank"]],
                    [
                        "case",
                        ["==", ["get", "class"], "primary"],
                        ["+", 3, ["*", 0.4, ["var", "r"]]],
                        ["+", 1, ["*", 0.25, ["var", "r"]]]
                    ]
                ]
            ]),
        ),
    ]
}

#[path = "support/timing.rs"]
mod timing;
use timing::{now, report};

fn features(tags: bool) -> Vec<Feature> {
    (0..8192)
        .map(|i| {
            let Value::Object(o) = Value::from_json(&json!({
                "rank": i as f64 / 402.,
                "class": (["primary", "secondary", "street", "other"][i % 4])
            })) else {
                unreachable!()
            };
            let properties = if tags {
                // A new dictionary for every feature, so each evaluation binds the program's
                // strings again.
                let (keys, values) = o.iter().map(|(k, v)| (k.clone(), v.clone())).unzip();
                let table = Arc::new(TagTable { keys, values, tags: vec![0, 0, 1, 1] });
                Properties::Tags(table, 0, 4)
            } else {
                Properties::Object(o)
            };
            Feature { properties, ..Default::default() }
        })
        .collect()
}

// One layer dictionary with two inputs and six other attributes per
// feature. Vary their order so the lookup cannot assume fixed positions.
fn shared_features() -> Vec<Feature> {
    let keys = ["rank", "class", "layer", "level", "lanes", "maxspeed", "width", "height"];
    let values = (0..32)
        .map(|n| Value::Number(n as f64 * 0.67))
        .chain(["primary", "street", "path", "other"].map(Value::str))
        .collect();
    let mut tags = Vec::new();
    for i in 0..4096 {
        for j in 0..keys.len() as u32 {
            let key = (i + j) % keys.len() as u32;
            let value = match key {
                0 => i % 32,
                1 => 32 + (i / 3) % 4,
                _ => (i + key) % 32,
            };
            tags.extend([key, value]);
        }
    }
    let table = Arc::new(TagTable { keys: keys.into_iter().map(Into::into).collect(), values, tags });
    let stride = 2 * keys.len() as u32;
    (0..4096)
        .map(|i| Feature {
            properties: Properties::Tags(table.clone(), i * stride, (i + 1) * stride),
            ..Default::default()
        })
        .collect()
}

fn string_match() -> (Json, Vec<Feature>) {
    let names: Vec<_> = (0..24).map(|i| format!("road-class-{i}")).collect();
    let mut args = vec![json!("match"), json!(["get", "class"])];
    for (i, name) in names.iter().enumerate() {
        args.extend([json!(name), json!(i)]);
    }
    args.push(json!(-1));
    let table = Arc::new(TagTable {
        keys: vec!["class".into()],
        values: names.iter().map(|s| Value::str(s)).collect(),
        tags: (0..384).flat_map(|i| [0, i % 24]).collect(),
    });
    let data = (0..384)
        .map(|i| Feature { properties: Properties::Tags(table.clone(), 2 * i, 2 * i + 2), ..Default::default() })
        .collect();
    (Json::Array(args), data)
}

#[derive(Clone, Copy)]
enum Backend {
    #[cfg(feature = "internal-testing")]
    Ast,
    #[cfg(feature = "internal-testing")]
    Ir,
    Vm(u8),
}

impl Backend {
    fn name(self) -> &'static str {
        match self {
            #[cfg(feature = "internal-testing")]
            Self::Ast => "AST",
            #[cfg(feature = "internal-testing")]
            Self::Ir => "IR",
            Self::Vm(0) => "unbound",
            Self::Vm(1) => "keys",
            Self::Vm(2) => "strings",
            Self::Vm(_) => "VM",
        }
    }

    fn select(self) {
        #[cfg(feature = "internal-testing")]
        {
            use ml_style_eval::internal_testing::{MODE, STRATEGY, VM_ENABLED};
            MODE.set(u8::from(!matches!(self, Self::Ast)));
            VM_ENABLED.set(matches!(self, Self::Vm(_)));
            STRATEGY.set(if let Self::Vm(n) = self { n } else { 3 });
        }
    }
}

fn context(data: &[Feature], i: usize) -> EvalCtx<'_> {
    EvalCtx {
        feature: Some(&data[i % data.len()]),
        globals: Globals { zoom: 8. + (i % 645) as f64 / 80., ..Default::default() },
        ..Default::default()
    }
}

fn check(e: &Expression, data: &[Feature], dictionary: bool) {
    for i in 0..data.len() {
        let mut ctx = context(data, i);
        let actual = e.evaluate_without_error_handling(&mut ctx).unwrap();
        if dictionary {
            assert_eq!(actual.as_f64(), Some((i % 24) as f64));
        }
        #[cfg(feature = "internal-testing")]
        {
            let expected = e.evaluate_tree(&ctx).unwrap();
            assert!(
                match (&actual, &expected) {
                    (Value::Number(x), Value::Number(y)) => x.to_bits() == y.to_bits(),
                    (Value::Color(x), Value::Color(y)) => x == y,
                    _ => actual.strict_eq(&expected),
                },
                "feature {i}: {actual:?} vs {expected:?}"
            );
        }
    }
}

fn median(mut samples: [f64; ROUNDS]) -> f64 {
    samples.sort_unstable_by(f64::total_cmp);
    samples[ROUNDS / 2]
}

fn measure(input: &str, name: &str, ty: &str, expr: &Json, data: &[Feature], dictionary: bool, state: Option<&Json>) {
    use Backend::*;
    #[cfg(feature = "internal-testing")]
    let modes: &[Backend] = if dictionary { &[Ast, Vm(0), Vm(1), Vm(2), Vm(3)] } else { &[Ast, Ir, Vm(3)] };
    #[cfg(not(feature = "internal-testing"))]
    let modes = &[Vm(3)];
    let spec = json!({"type": ty});
    let mut samples = vec![([0.; ROUNDS], [0.; ROUNDS]); modes.len()];
    for round in 0..=ROUNDS {
        for j in 0..modes.len() {
            let i = (j + round) % modes.len();
            modes[i].select();
            let start = now();
            let e = create_expression(expr, &spec, state).unwrap();
            let init = now() - start;
            #[cfg(feature = "internal-testing")]
            ml_style_eval::internal_testing::counts();
            let start = now();
            for k in 0..CALLS {
                black_box(e.evaluate(black_box(&mut context(data, k))));
            }
            let elapsed = now() - start;
            #[cfg(feature = "internal-testing")]
            assert_eq!(ml_style_eval::internal_testing::counts()[3], if matches!(modes[i], Ast) { 0 } else { CALLS });
            if round == 0 {
                check(&e, data, dictionary);
            } else {
                samples[i].0[round - 1] = init;
                samples[i].1[round - 1] = elapsed;
            }
        }
    }
    for (mode, (init, run)) in modes.iter().zip(samples) {
        let elapsed = median(run);
        if ci::SAMPLING {
            ci::record(&format!("{input}/{name}/compile"), median(init) * 1e6);
            ci::record(&format!("{input}/{name}/eval"), elapsed * 1e6 / CALLS as f64);
            continue;
        }
        report(&format!(
            "{input:<10} {name:<15} {:<8} {:>10.2} {:>10.3} {:>10.2}",
            mode.name(),
            median(init) * 1000.,
            elapsed,
            elapsed * 1e6 / CALLS as f64
        ));
    }
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn run_benchmarks() {
    if !ci::SAMPLING {
        report("input      expression      backend  compile_us    eval_ms    ns/call");
    }
    let cases = cases();
    let state = json!({"class": "primary", "scale": 1.5, "enabled": true, "limit": 5});
    for tags in [false, true] {
        let data = features(tags);
        let input = if tags { "tags" } else { "object" };
        for (name, ty, expr) in &cases {
            measure(input, name, ty, expr, &data, false, None);
        }
        let filter = json!(["==", ["get", "class"], ["global-state", "class"]]);
        let scale = json!(["*", ["number", ["get", "rank"]], ["global-state", "scale"]]);
        let predicate =
            json!(["all", ["global-state", "enabled"], [">", ["number", ["get", "rank"]], ["global-state", "limit"]]]);
        measure(input, "global_eq", "boolean", &filter, &data, false, Some(&state));
        measure(input, "global_scale", "number", &scale, &data, false, Some(&state));
        measure(input, "global_filter", "boolean", &predicate, &data, false, Some(&state));
    }
    let data = shared_features();
    for (name, ty, expr) in &cases {
        if matches!(*name, "step" | "curve" | "road_width") {
            measure("shared", name, ty, expr, &data, false, None);
        }
        if *name == "step" {
            let bound = json!(["*", ["global-state", "scale"], expr]);
            measure("shared", "bound_step", ty, &bound, &data, false, Some(&state));
        }
    }
    let (expr, data) = string_match();
    measure("dictionary", "match_24", "number", &expr, &data, true, None);
}

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args().any(|arg| arg == "--bench") {
        run_benchmarks();
    }
}
