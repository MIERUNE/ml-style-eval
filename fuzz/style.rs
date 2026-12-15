#![no_main]
//! Differential fuzzing of the paths that evaluate many features or rewrite styles.
//! The tree evaluator is the reference. Each JSON input is used as a filter, as
//! line paint values and as a property expression.

use ml_style_eval::{
    Dependencies, EvalCtx, Expression, Feature, FilterBatch, FilterPlan, FilterSet, Globals, LineProgram, PropValue,
    Properties, PropertyKeys, TagTable, Value, compile_filter, create_property_expression,
    style::{Document, optimize},
};
use serde_json::{Value as Json, json};
use std::sync::Arc;
use std::time::{Duration, Instant};


const SLOW: Duration = Duration::from_secs(1);
const ZOOMS: [f64; 5] = [0., 2., 7.999999999999999, 8., 14.5];

fn props() -> Json {
    json!({"x": 2, "y": -0.0, "class": "road", "name": "ab", "v": "1", "b": true, "n": null})
}

// Every property set appears as an object and as tags. A second table holds the
// same values in a different order, so equal indices mean different values.
fn features() -> Vec<Feature> {
    let props = props();
    let Value::Object(object) = Value::from_json(&props) else { unreachable!() };
    let entries: Vec<(&String, &Json)> = props.as_object().unwrap().iter().collect();
    let table = |rotate: usize| {
        let mut values: Vec<Value> = entries.iter().map(|(_, v)| Value::from_json(v)).collect();
        values.rotate_left(rotate);
        let n = values.len() as u32;
        let tags = (0..n).flat_map(|k| [k, (k + n - rotate as u32) % n]).collect();
        Arc::new(TagTable { keys: entries.iter().map(|(k, _)| Arc::from(k.as_str())).collect(), values, tags })
    };
    let tables = [table(0), table(3)];
    let mut out = Vec::new();
    for ty in ["Point", "LineString", "Polygon"] {
        out.push(Feature { geom_type: Some(ty), properties: Properties::Object(object.clone()), ..Default::default() });
        for t in &tables {
            let end = t.tags.len() as u32;
            out.push(Feature {
                geom_type: Some(ty),
                properties: Properties::Tags(t.clone(), 0, end),
                ..Default::default()
            });
            // Only the first two keys, then no properties at all.
            out.push(Feature {
                geom_type: Some(ty),
                properties: Properties::Tags(t.clone(), 0, 4),
                ..Default::default()
            });
            out.push(Feature {
                geom_type: Some(ty),
                properties: Properties::Tags(t.clone(), 0, 0),
                ..Default::default()
            });
        }
    }
    out
}

fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let r = f();
    assert!(start.elapsed() < SLOW, "{what} took {:?}", start.elapsed());
    r
}

fn bits(v: &Value) -> String {
    match v {
        Value::Number(n) => format!("n{:x}", n.to_bits()),
        other => format!("{other:?}"),
    }
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Boolean(bool),
    Other(String),
    Error,
}

fn outcome(e: &Expression, feature: &Feature, z: f64) -> Outcome {
    let ctx =
        EvalCtx { feature: Some(feature), globals: Globals { zoom: z, ..Default::default() }, ..Default::default() };
    match e.evaluate_tree(&ctx) {
        Ok(Value::Bool(b)) => Outcome::Boolean(b),
        Ok(v) => Outcome::Other(bits(&v)),
        Err(_) => Outcome::Error,
    }
}

// Features are built in blocks of the same length per geometry type, with the
// same properties at the same position in each block.
const PER_GEOMETRY: usize = 7;

// The static analyses must agree with what evaluation actually observes.
fn check_analysis(e: &Expression, features: &[Feature], filter: bool) {
    let results: Vec<Vec<Outcome>> =
        features.iter().map(|f| ZOOMS.iter().map(|&z| outcome(e, f, z)).collect()).collect();
    let deps = e.dependencies();
    for (zi, z) in ZOOMS.iter().enumerate() {
        let column: Vec<&Outcome> = results.iter().map(|r| &r[zi]).collect();
        if e.is_feature_constant() {
            assert!(column.iter().all(|r| *r == column[0]), "feature-constant varies at z={z}: {column:?}");
        }
        if !deps.intersects(Dependencies::FEATURE_PROPERTIES) {
            for block in column.chunks(PER_GEOMETRY) {
                assert!(block.iter().all(|r| *r == block[0]), "reads no properties but varies at z={z}: {block:?}");
            }
        }
        if !deps.intersects(Dependencies::GEOMETRY_TYPE) && !deps.intersects(Dependencies::GEOMETRY) {
            for i in 0..PER_GEOMETRY {
                let same: Vec<_> = column.iter().skip(i).step_by(PER_GEOMETRY).collect();
                assert!(same.iter().all(|r| *r == same[0]), "reads no geometry type but varies at z={z}: {same:?}");
            }
        }
    }
    if e.is_zoom_constant() || !deps.intersects(Dependencies::ZOOM) {
        for (f, r) in features.iter().zip(&results) {
            assert!(r.iter().all(|x| *x == r[0]), "zoom-constant varies: {r:?} {f:?}");
        }
    }
    if let PropertyKeys::Known(keys) = e.property_keys() {
        let all = props();
        let kept: serde_json::Map<String, Json> = all
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| keys.contains(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let Value::Object(kept) = Value::from_json(&Json::Object(kept)) else { unreachable!() };
        for (f, r) in features.iter().zip(&results).step_by(PER_GEOMETRY) {
            let reduced =
                Feature { geom_type: f.geom_type, properties: Properties::Object(kept.clone()), ..Default::default() };
            let got: Vec<Outcome> = ZOOMS.iter().map(|&z| outcome(e, &reduced, z)).collect();
            assert_eq!(&got, r, "unlisted properties change the result; keys={keys:?}");
        }
    }
    if filter {
        let constraints = e.filter_constraints(0.0..24.0);
        for (zi, &z) in ZOOMS.iter().enumerate() {
            let matched: Vec<&Feature> = features
                .iter()
                .zip(&results)
                .filter(|(_, r)| r[zi] == Outcome::Boolean(true))
                .map(|(f, _)| f)
                .collect();
            if matched.is_empty() {
                continue;
            }
            assert!(
                constraints.zoom_ranges().iter().any(|r| r.contains(&z)),
                "matched at z={z} outside {:?}",
                constraints.zoom_ranges()
            );
            for f in matched {
                for key in props().as_object().unwrap().keys().map(String::as_str).chain(["absent"]) {
                    let Some(allowed) = constraints.property_values(key) else { continue };
                    let actual = f.properties.get(key).cloned().unwrap_or(Value::Null);
                    assert!(
                        allowed.iter().any(|v| v.strict_eq(&actual)),
                        "{key}={actual:?} matched outside {allowed:?}"
                    );
                }
            }
        }
    }
}

fn check_filter(input: &Json, features: &[Feature]) {
    let Ok(filter) = timed("compiling a filter", || compile_filter(input, None)) else { return };
    let filter = Arc::new(filter);
    check_analysis(&filter, features, true);
    let fixed = [json!(["has", "x"]), json!(["==", ["get", "class"], "road"]), json!(["<", ["zoom"], 8])];
    let mut filters = vec![filter.clone()];
    filters.extend(fixed.iter().map(|f| Arc::new(compile_filter(f, None).unwrap())));
    let refs: Vec<&_> = filters.iter().map(Arc::as_ref).collect();
    let batches = FilterBatch::compile(&refs);
    for z in ZOOMS {
        let plan = FilterPlan::compile(&filters, z);
        let mut ctx = EvalCtx { globals: Globals { zoom: z, ..Default::default() }, ..Default::default() };
        let mut scan = plan.scan();
        let mut expression = filter.scan();
        let mut many = vec![true; features.len() * filters.len()];
        timed("evaluate_many", || plan.evaluate_many(&ctx, features, &mut many));
        for (feature, row) in features.iter().zip(many.chunks_exact(filters.len())) {
            ctx.feature = Some(feature);
            let expected: Vec<bool> =
                filters.iter().map(|f| matches!(f.evaluate_tree(&ctx), Ok(Value::Bool(true)))).collect();
            let public = matches!(timed("evaluating a filter", || filter.evaluate(&mut ctx)), Value::Bool(true));
            assert_eq!(public, expected[0], "evaluate z={z} {feature:?}");
            assert_eq!(row, &expected[..], "evaluate_many z={z} {feature:?}");
            let mut single = vec![false; filters.len()];
            plan.evaluate(&mut ctx, &mut single);
            assert_eq!(single, expected, "plan.evaluate z={z} {feature:?}");
            let mut local = vec![true; filters.len()];
            scan.evaluate(&mut ctx, &mut local);
            assert_eq!(local, expected, "plan scan z={z} {feature:?}");
            assert_eq!(matches!(expression.evaluate(&mut ctx), Value::Bool(true)), expected[0]);
            for (range, batch) in &batches {
                let result = batch.evaluate(z, feature.geom_type.unwrap(), &feature.properties);
                let mut all = FilterSet::default();
                for (i, slot) in range.clone().zip(batch.slots()) {
                    all.insert(slot);
                    if let Some(b) = result.get(slot) {
                        assert_eq!(b, expected[i], "batch slot {i} z={z} {feature:?}");
                    }
                }
                if let Some(indices) = result.matching_indices() {
                    let want: Vec<_> =
                        expected[range.clone()].iter().enumerate().filter_map(|(i, &b)| b.then_some(i)).collect();
                    assert_eq!(indices.collect::<Vec<_>>(), want, "matching_indices z={z}");
                    assert_eq!(result.may_match(&all), !want.is_empty(), "may_match z={z}");
                } else {
                    assert!(result.may_match(&all), "may_match without indices z={z}");
                }
            }
        }
    }
}

const PAINT: [&str; 6] = ["line-opacity", "line-width", "line-gap-width", "line-offset", "line-blur", "line-color"];

fn line_style(input: &Json) -> Json {
    // Use the input for every line paint property, and as a wrapped number and color.
    let paint = |value: &Json| {
        let mut p = serde_json::Map::new();
        for key in PAINT {
            p.insert(key.into(), value.clone());
        }
        Json::Object(p)
    };
    let as_number = json!(["number", input, 1]);
    let as_color = json!(["to-color", input, "red"]);
    let mut colored = paint(&as_number);
    colored["line-color"] = as_color;
    json!({"version": 8, "sources": {"s": {"type": "vector"}}, "layers": [
        {"id": "a", "type": "line", "source": "s", "source-layer": "l", "paint": paint(input)},
        {"id": "b", "type": "line", "source": "s", "source-layer": "l", "paint": colored},
    ]})
}

fn paint_values(doc: &Document, layer: usize, feature: &Feature, z: f64) -> Vec<String> {
    let layer = &doc.layers[layer];
    PAINT.iter().map(|&k| bits(&layer.paint(k).eval(z, Some(feature), None, &doc.global_state))).collect()
}

fn check_line(doc: &Document, features: &[Feature]) {
    for layer in &doc.layers {
        for key in PAINT {
            if let PropValue::Expr(e) = layer.paint(key) {
                check_analysis(e, features, false);
            }
        }
    }
    for (i, layer) in doc.layers.iter().enumerate() {
        let general = timed("building a line program", || LineProgram::build(layer));
        let width = layer.paint("line-width");
        let mut cached = width.number_evaluator();
        for z in ZOOMS {
            let specialized = if general.is_none() { LineProgram::build_at_zoom(layer, z) } else { None };
            let line = general.as_ref().or(specialized.as_ref());
            let mut scan = line.map(|program| program.batch(z));
            for feature in features {
                let number = cached.eval(z, feature, None, &doc.global_state).map(f64::to_bits);
                let plain = width.eval(z, Some(feature), None, &doc.global_state).as_f64().map(f64::to_bits);
                assert_eq!(number, plain, "number_evaluator z={z} {feature:?}");
                let (Some(line), Some(scan)) = (line, scan.as_mut()) else { continue };
                let want = paint_values(doc, i, feature, z);
                let individual = line.eval(feature, z);
                let grouped = scan.eval(feature);
                assert_eq!(individual.is_some(), grouped.is_some(), "line batch z={z}");
                for v in [individual, grouped].into_iter().flatten() {
                    let got: Vec<String> = [v.opacity, v.width, v.gap, v.offset, v.blur]
                        .iter()
                        .map(|&n| bits(&Value::Number(n)))
                        .chain([bits(v.color)])
                        .collect();
                    assert_eq!(got, want, "line program layer {i} z={z} {feature:?}");
                }
            }
        }
    }
}

fn check_optimizer(style: &Json, original: &Document, features: &[Feature]) {
    let mut optimized = style.clone();
    timed("optimizing", || optimize(&mut optimized));
    let mut again = optimized.clone();
    optimize(&mut again);
    assert_eq!(again, optimized, "optimize is not idempotent");
    let doc = timed("compiling an optimized style", || Document::parse(optimized));
    assert_eq!(doc.layers.len(), original.layers.len());
    for i in 0..doc.layers.len() {
        for feature in features {
            for z in ZOOMS {
                assert_eq!(
                    paint_values(&doc, i, feature, z),
                    paint_values(original, i, feature, z),
                    "optimized layer {i} z={z} {feature:?}"
                );
            }
        }
    }
}

fn check_properties(input: &Json) {
    for spec in [
        json!({"type": "number", "property-type": "data-driven", "expression": {"interpolated": true, "parameters": ["zoom", "feature"]}}),
        json!({"type": "color", "property-type": "data-driven", "expression": {"interpolated": true, "parameters": ["zoom", "feature"]}}),
        json!({"type": "formatted", "property-type": "data-driven", "tokens": true, "expression": {"interpolated": false, "parameters": ["zoom", "feature"]}}),
        json!({"type": "array", "value": "number", "property-type": "data-constant", "expression": {"interpolated": false, "parameters": ["zoom"]}}),
    ] {
        let _ = timed("compiling a property", || create_property_expression(input, &spec, None));
    }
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
    check_properties(&input);
    check_filter(&input, &features);
    let style = line_style(&input);
    let doc = timed("compiling a style", || Document::parse(style.clone()));
    check_line(&doc, &features);
    check_optimizer(&style, &doc, &features);
    0
}
