//! Literal filters and label expressions evaluated against varying properties.
use ml_style_vm::{EvalContext, Expression, Feature, Properties, Value, compile_expression, compile_filter};
use serde_json::{Value as Json, json};
use std::hint::black_box;

#[path = "support/ci.rs"]
mod ci;
#[path = "support/timing.rs"]
mod timing;

fn feature(value: Json) -> Feature {
    let Value::Object(props) = Value::from_json(&json!({"v":value})) else { unreachable!() };
    Feature::new(Properties::Object(props))
}

fn measure(name: &str, expr: &Expression, features: &[Feature], repeats: usize) {
    let run = || {
        for _ in 0..repeats {
            for feature in black_box(features) {
                let ctx = EvalContext::default().with_feature(feature);
                black_box(expr.try_evaluate(&ctx).unwrap());
            }
        }
    };
    run();
    const ROUNDS: usize = if ci::SAMPLING { 1 } else { 9 };
    let mut times = std::array::from_fn::<_, ROUNDS, _>(|_| {
        let start = timing::now();
        run();
        timing::now() - start
    });
    times.sort_unstable_by(f64::total_cmp);
    let ns = times[ROUNDS / 2] * 1e6 / (features.len() * repeats) as f64;
    if ci::SAMPLING {
        ci::record(name, ns);
    } else {
        timing::report(&format!("{name:26} {ns:9.1} ns/call"));
    }
}

fn main() {
    if !std::env::args().any(|s| s == "--bench") {
        return;
    }
    for n in [8usize, 128, 1024] {
        for ty in ["string", "number"] {
            let label = |i: usize| if ty == "string" { json!(format!("road-{i:04}")) } else { json!(i) };
            // Half misses and half hits across the whole list, with unsorted input.
            let items: Vec<_> = (0..n).map(|i| label((i * 31) % n)).collect();
            let features: Vec<_> = (0..2 * n).map(|i| feature(label((i * 73) % (2 * n)))).collect();
            let repeats = (32768 / features.len()).max(4);
            let index_of = json!(["index-of", ["get", "v"], ["literal", items]]);
            let expr = compile_expression(&index_of, &Json::Null, None).unwrap();
            for (i, feature) in features.iter().enumerate() {
                let value = label((i * 73) % (2 * n));
                let expected = items.iter().position(|item| *item == value).map_or(-1., |pos| pos as f64);
                let ctx = EvalContext::default().with_feature(feature);
                assert_eq!(expr.evaluate(&ctx).as_f64(), Some(expected));
            }
            measure(&format!("index-of/{ty}/{n}"), &expr, &features, repeats);
            let modern = json!(["in", ["get", "v"], ["literal", items]]);
            let mut legacy = vec![json!("in"), json!("v")];
            legacy.extend(items);
            for (op, filter) in [("in", modern), ("legacy", Json::Array(legacy))] {
                let expr = compile_filter(&filter, None).unwrap();
                let count = features
                    .iter()
                    .filter(|f| expr.evaluate(&EvalContext::default().with_feature(f)).is_truthy())
                    .count();
                assert_eq!(count, n);
                measure(&format!("{op}/{ty}/{n}"), &expr, &features, repeats);
            }
        }
    }

    let strings = ["", "2", "3.5", "-0", "12", "東京🚊", "x", "2"].map(|v| feature(json!(v)));
    let numbers = [0, 2, 3, -1, 12, 8, 40, 2].map(|v| feature(json!(v)).with_id(Value::Number(v as f64)));
    for (name, input, features) in [
        ("length/string", json!(["length", ["get", "v"]]), &strings),
        ("to-boolean/string", json!(["to-boolean", ["get", "v"]]), &strings),
        ("to-number/string", json!(["to-number", ["get", "v"], -1]), &strings),
        ("to-number/number", json!(["to-number", ["get", "v"], -1]), &numbers),
        ("match/string", json!(["match", ["string", ["get", "v"]], "2", 10, "3", 20, 0]), &strings),
        ("match/to-string", json!(["match", ["to-string", ["get", "v"]], "2", 10, "3", 20, 0]), &numbers),
        ("id/number", json!(["==", ["id"], 2]), &numbers),
    ] {
        let expr = compile_expression(&input, &Json::Null, None).unwrap();
        measure(name, &expr, features, 4096);
    }

    let labels = [
        json!({"name":"東京", "latin":"Tokyo"}),
        json!({"name":"Köln", "english":"Cologne"}),
        json!({"name":"Dublin"}),
        json!({}),
    ]
    .map(|data| {
        let Value::Object(props) = Value::from_json(&data) else { unreachable!() };
        Feature::new(Properties::Object(props))
    });
    let input = json!([
        "case",
        ["has", "latin"],
        ["concat", ["get", "latin"], "\n", ["get", "name"]],
        ["coalesce", ["get", "english"], ["get", "name"]]
    ]);
    let label = compile_expression(&input, &json!({"type":"formatted"}), None).unwrap();
    for (feature, expected) in labels.iter().zip(["Tokyo\n東京", "Cologne", "Dublin", ""]) {
        let ctx = EvalContext::default().with_feature(feature);
        assert_eq!(label.try_evaluate(&ctx).unwrap().to_js_string(), expected);
    }
    measure("label/multilingual", &label, &labels, 8192);

    let numbers: Vec<_> = (0..512).map(|i| feature(json!((i - 200) as f64 * 123.45678))).collect();
    for (label, options) in [("decimal", json!({})), ("currency", json!({"currency":"USD"}))] {
        let input = json!(["number-format", ["get", "v"], options]);
        let expr = compile_expression(&input, &Json::Null, None).unwrap();
        measure(label, &expr, &numbers, 64);
    }
    for (name, inputs) in [
        ("ascii", ["Main Street", "MAIN STREET", "Market", "First Avenue"]),
        ("unicode", ["Mäin Street", "MÁIN STREET", "市役所", "東京駅"]),
    ] {
        let labels = inputs.map(|s| feature(json!(s)));
        let input = json!(["==", ["get","v"], "main street", ["collator", {"diacritic-sensitive":false}]]);
        let expr = compile_filter(&input, None).unwrap();
        measure(&format!("collator/{name}"), &expr, &labels, 8192);
    }
}
