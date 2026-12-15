//! MapLibre Style Spec expression conformance tests.
use ml_style_eval::{self as ex, create_property_expression};
use serde_json::{Value, json};

const ROOT_KEY: &str = "layers[0].paint.some-property";
/// Use the filter compiler for fixtures declaring a filter result.
const FILTER_ROOT_KEY: &str = "layers[0].filter";
const DECIMAL_SIGNIFICANT_FIGURES: i32 = 6;

#[test]
fn upstream_expressions() {
    let fixtures: Value = serde_json::from_str(include_str!("expressions.json")).unwrap();
    let mut failed = Vec::new();
    let cases = fixtures.as_object().unwrap();
    assert!(!cases.is_empty());
    for (id, fixture) in cases {
        let actual = evaluate_fixture(fixture);
        let expected = &fixture["expected"];
        if !deep_equal(&actual["compiled"], &expected["compiled"])
            || !deep_equal(&actual["outputs"], &expected["outputs"])
        {
            eprintln!("{id} expected {expected}, got {actual}");
            failed.push(id.as_str());
        }
    }
    let mut known: Vec<&str> = serde_json::from_str(include_str!("known-failures.json")).unwrap();
    failed.sort_unstable();
    known.sort_unstable();
    assert_eq!(failed, known);
}

fn evaluate_fixture(fixture: &Value) -> Value {
    let expression = &fixture["expression"];
    let state = fixture.get("globalState");
    let (compiled, root_key) = if fixture["propertySpec"]["type"] == "filter" {
        (ex::create_filter_expression(expression, state), FILTER_ROOT_KEY)
    } else {
        let mut spec = fixture["propertySpec"].as_object().cloned().unwrap_or_default();
        spec.entry("property-type").or_insert(json!("data-driven"));
        spec.entry("expression").or_insert(json!({"interpolated": true, "parameters": ["zoom", "feature"]}));
        (create_property_expression(expression, &Value::Object(spec), state), ROOT_KEY)
    };

    let expr = match compiled {
        Ok(expr) => expr,
        Err(errors) => {
            let errors: Vec<_> = errors.iter().map(|e| json!({"key": e.key, "error": e.message})).collect();
            return json!({"compiled": {"result": "error", "errors": errors}});
        }
    };
    let result_type = expr.type_name();
    let outputs: Vec<_> =
        items(&fixture["inputs"]).map(|input| evaluate_input(&expr, input, root_key, result_type == "color")).collect();
    json!({
        "compiled": {
            "result": "success",
            "isFeatureConstant": expr.is_feature_constant(),
            "isZoomConstant": expr.is_zoom_constant(),
            "type": result_type,
        },
        "outputs": outputs,
    })
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

// Each fixture input is a [globals, feature] pair. Preserve absent inputs
// such as a missing image list or an unspecified zoom (NaN).
fn evaluate_input(expr: &ex::Expression, input: &Value, root_key: &str, is_color: bool) -> Value {
    let (globals, data) = (&input[0], &input[1]);
    let canonical = globals["canonicalID"].as_object().map(|tile| ex::CanonicalTileId {
        z: tile["z"].as_u64().unwrap_or_default() as u8,
        x: tile["x"].as_u64().unwrap_or_default() as u32,
        y: tile["y"].as_u64().unwrap_or_default() as u32,
    });
    let feature = fixture_feature(data, canonical);
    let feature_state = fixture_object(&data["featureState"]);
    let images: Option<Vec<String>> = globals["availableImages"]
        .as_array()
        .map(|names| names.iter().filter_map(Value::as_str).map(String::from).collect());

    let mut ctx = ex::EvalCtx {
        globals: ex::Globals {
            pitch: globals["pitch"].as_f64().unwrap_or_default(),
            bearing: globals["bearing"].as_f64().unwrap_or_default(),
            zoom: globals["zoom"].as_f64().unwrap_or(f64::NAN),
            heatmap_density: globals["heatmapDensity"].as_f64(),
            elevation: globals["elevation"].as_f64(),
            line_progress: globals["lineProgress"].as_f64(),
            ..Default::default()
        },
        feature: Some(&feature),
        feature_state: feature_state.as_deref(),
        canonical,
        available_images: images.as_deref(),
        image_lookup: None,
    };
    match expr.evaluate_without_error_handling(&mut ctx) {
        // The fixture format uses RGBA tuples only for declared color results.
        Ok(ex::Value::Color(color)) if is_color => json!([color.r, color.g, color.b, color.a]),
        Ok(value) => value.to_json(),
        Err(error) => json!({"error": format!("{root_key}{}: {}", error.path, error.message)}),
    }
}

fn fixture_object(value: &Value) -> Option<std::sync::Arc<ex::Object>> {
    match ex::Value::from_json(value) {
        ex::Value::Object(object) => Some(object),
        _ => None,
    }
}

fn fixture_feature(data: &Value, canonical: Option<ex::CanonicalTileId>) -> ex::Feature {
    let mut feature = ex::Feature {
        id: data.get("id").map(ex::Value::from_json),
        properties: ex::Properties::Object(fixture_object(&data["properties"]).unwrap_or_default()),
        ..Default::default()
    };
    let geometry = &data["geometry"];
    let Some(kind) = geometry["type"].as_str() else { return feature };

    // Without a tile ID the harness keeps the original GeoJSON type, including
    // the Multi prefix. A tile feature instead stores a base type and parts.
    const TYPES: [&str; 6] = ["Point", "MultiPoint", "LineString", "MultiLineString", "Polygon", "MultiPolygon"];
    match canonical {
        None => feature.geom_type = Some(TYPES.into_iter().find(|&name| name == kind).unwrap_or("Unknown")),
        Some(tile) => {
            if let Some(coordinates) = geometry.get("coordinates") {
                let (base_type, parts) = tile_geometry(tile, kind, coordinates);
                feature.geom_type = Some(base_type);
                feature.geometry = Some(parts);
            }
        }
    }
    feature
}

fn tile_geometry(tile: ex::CanonicalTileId, kind: &str, coordinates: &Value) -> (&'static str, Vec<Vec<[f64; 2]>>) {
    let point = |coordinate: &Value| {
        let longitude = coordinate[0].as_f64().unwrap_or_default();
        let latitude = coordinate[1].as_f64().unwrap_or_default();
        tile_point(tile, longitude, latitude)
    };
    let line = |path: &Value| items(path).map(point).collect::<Vec<_>>();
    let lines = |paths: &Value| items(paths).map(line).collect::<Vec<_>>();
    match kind {
        "Point" => ("Point", vec![vec![point(coordinates)]]),
        "MultiPoint" => ("Point", items(coordinates).map(|p| vec![point(p)]).collect()),
        "LineString" => ("LineString", vec![line(coordinates)]),
        "MultiLineString" => ("LineString", lines(coordinates)),
        "Polygon" => ("Polygon", lines(coordinates)),
        "MultiPolygon" => ("Polygon", items(coordinates).flat_map(lines).collect()),
        _ => ("Unknown", Vec::new()),
    }
}

fn tile_point(tile: ex::CanonicalTileId, longitude: f64, latitude: f64) -> [f64; 2] {
    use std::f64::consts::PI;
    const EXTENT: f64 = 8192.0;

    // Reproduce the fixture harness independently of the evaluator. Round
    // world coordinates before subtracting the tile origin.
    let x = (180.0 + longitude) / 360.0;
    let y = (180.0 - (180.0 / PI) * (PI / 4.0 + latitude * PI / 360.0).tan().ln()) / 360.0;
    let tiles = 2f64.powi(i32::from(tile.z));
    let local = |fraction: f64, origin: u32| {
        let world = fraction * tiles * EXTENT;
        let lower = world.floor();
        let rounded = if world - lower >= 0.5 { lower + 1.0 } else { lower };
        rounded - f64::from(origin) * EXTENT
    };
    [local(x, tile.x), local(y, tile.y)]
}

/// Match the fixture runner's recursive comparison at six significant figures.
fn deep_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            strip_precision(x.as_f64().unwrap()) == strip_precision(y.as_f64().unwrap())
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| deep_equal(a, b)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| deep_equal(v, w)))
        }
        _ => a == b,
    }
}

fn strip_precision(x: f64) -> f64 {
    if x == 0.0 {
        return x;
    }
    // Use floating-point exponentiation to reproduce the fixture runner's Math.pow calculation.
    let m = 10f64.powf((DECIMAL_SIGNIFICANT_FIGURES - x.abs().log10().ceil() as i32).max(0) as f64);
    let first = (x * m).floor() / m;
    (first * m).floor() / m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precision() {
        assert!(deep_equal(&json!([1.0000001, {"a": 2}]), &json!([1.0000004, {"a": 2.0}])));
        assert!(!deep_equal(&json!(1.0001), &json!(1.0003)));
        assert!(!deep_equal(&json!({"a": 1}), &json!({"a": 1, "b": 2})));
    }

    #[test]
    fn string_ordering_uses_utf16_for_supplementary_characters() {
        let expression =
            ex::create_expression(&json!(["<", ["get", "a"], ["get", "b"]]), &json!({"type":"boolean"}), None).unwrap();
        for (a, b, expected) in
            [("street-10", "street-2", true), ("\u{10000}", "\u{E000}", true), ("x\u{E000}", "x\u{10000}", false)]
        {
            let ex::Value::Object(props) = ex::Value::from_json(&json!({"a":a,"b":b})) else { unreachable!() };
            let feature = ex::Feature { properties: ex::Properties::Object(props), ..Default::default() };
            let mut ctx = ex::EvalCtx { feature: Some(&feature), ..Default::default() };
            assert!(
                matches!(expression.evaluate_without_error_handling(&mut ctx), Ok(ex::Value::Bool(result)) if result == expected)
            );
        }
    }
}

#[test]
fn bundled_expression_names_are_registered() {
    let spec: Value = serde_json::from_str(include_str!("../reference/v8.json")).unwrap();
    let operators = spec["expression_name"]["values"].as_object().unwrap();
    assert!(!operators.is_empty());
    for name in operators.keys() {
        assert!(ex::is_expression(&json!([name])), "unregistered expression {name}");
    }
}
