use ml_style_eval::{CanonicalTileId, EvalCtx, Feature, Globals, Value, create_expression};
use serde_json::json;
use std::sync::Arc;

const WORLD: CanonicalTileId = CanonicalTileId { z: 0, x: 0, y: 0 };

#[test]
fn ordinary_and_prepared_properties_use_the_same_runtime_inputs() {
    use ml_style_eval::style::{Document, Paint};
    let doc = Document::parse(json!({"layers":[{"type":"line","paint":{
        "line-width":["case",["boolean",["feature-state","active"],false],8,2],
        "line-gap-width":{"stops":[[0,0],[10,4]]},
        "line-offset":1
    }}]}));
    let prepared = doc.prepare_zoom(10.);
    let feature = Feature::default();
    let state = [("active".into(), Value::Bool(true))].into_iter().collect();
    let mut ctx = EvalCtx { feature: Some(&feature), ..Default::default() };
    ctx.globals.zoom = 10.;
    for (key, active, inactive) in
        [(Paint::LineWidth, 8., 2.), (Paint::LineGapWidth, 4., 4.), (Paint::LineOffset, 1., 1.)]
    {
        let p = doc.layers[0].paint(key);
        assert_eq!(p.is_zoom_constant(), key != Paint::LineGapWidth);
        assert_eq!(p.is_input_independent(), key == Paint::LineOffset);
        for (input, expected) in [(Some(&state), active), (None, inactive)] {
            ctx.feature_state = input;
            assert_eq!(p.evaluate(&mut ctx).as_f64(), Some(expected));
            assert_eq!(prepared.property(p).evaluate(&mut ctx).as_f64(), Some(expected));
        }
    }
}

#[test]
fn property_image_lookup_follows_sprite_changes() {
    use ml_style_eval::style::{Document, Layout};
    use std::collections::HashSet;

    let doc = Document::parse(json!({"layers":[{"type":"symbol","layout":{
        "icon-image":["coalesce",["image","special"],["image","default"]]
    }}]}));
    let icon = doc.layers[0].layout(Layout::IconImage);
    assert!(icon.is_constant() && icon.is_zoom_constant());
    assert!(!icon.is_input_independent());
    let mut names = HashSet::from(["default"]);
    for (special, expected) in [(false, "default"), (true, "special"), (false, "default")] {
        if special {
            names.insert("special");
        } else {
            names.remove("special");
        }
        let value = icon.eval_with_images(12., None, None, &doc.global_state, Some(&|name| names.contains(name)));
        let mut ctx = EvalCtx { image_lookup: Some(&|name| names.contains(name)), ..Default::default() };
        assert_eq!(icon.evaluate(&mut ctx).to_js_string(), expected);
        let Value::ResolvedImage(image) = value else { panic!() };
        assert_eq!(image.name, expected);
        assert!(image.available);
    }
    assert_eq!(icon.eval(12., None, None, &doc.global_state).as_str(), Some("special"));
}

#[test]
fn image_fallback_preserves_order_across_direct_and_conditional_candidates() {
    let conditional = json!(["case", ["has", "alternate"], ["image", "alt"], ["image", "pin"]]);
    let direct = json!(["image", ["concat", "mark-", ["to-string", ["zoom"]]]]);
    for (a, b, first) in [(conditional.clone(), direct.clone(), "pin"), (direct, conditional, "mark-0")] {
        let e = create_expression(&json!(["coalesce", a, b]), &json!(null), None).unwrap();
        let mut ctx = EvalCtx::default();
        assert_eq!(e.evaluate_without_error_handling(&mut ctx).unwrap().as_str(), Some(first));
        for name in ["pin", "mark-0"] {
            let names = [name.to_owned()];
            let mut ctx = EvalCtx { available_images: Some(&names), ..Default::default() };
            let Value::ResolvedImage(image) = e.evaluate_without_error_handling(&mut ctx).unwrap() else { panic!() };
            assert!(image.available);
            assert_eq!(image.name, name);
        }
    }
}

#[test]
fn interpolation_errors_identify_the_stop_outputs_and_expression_path() {
    let input = json!([
        "case",
        [">", ["zoom"], 0],
        ["interpolate", ["linear"], ["zoom"], 0, ["get", "lower"], 10, ["get", "upper"]],
        ["get", "lower"]
    ]);
    for (ty, lower, upper, detail) in [
        ("colorArray", json!(["red"]), json!(["red", "blue"]), "Found 1 at the lower stop and 2 at the upper stop"),
        (
            "variableAnchorOffsetCollection",
            json!(["top", [0, 0]]),
            json!(["bottom", [1, 1]]),
            "lower stop has 'top' and the upper stop has 'bottom'",
        ),
    ] {
        let expr = create_expression(&input, &json!({"type":ty}), None).unwrap();
        let Value::Object(properties) = Value::from_json(&json!({"lower": lower, "upper": upper})) else {
            unreachable!()
        };
        let feature = Feature { properties: ml_style_eval::Properties::Object(properties), ..Default::default() };
        let mut ctx = EvalCtx {
            globals: Globals { zoom: 5., ..Default::default() },
            feature: Some(&feature),
            ..Default::default()
        };
        let error = expr.evaluate_without_error_handling(&mut ctx).unwrap_err();
        assert_eq!(error.path, "[2]");
        assert!(error.message.contains(detail), "{error:?}");
    }
}

#[test]
fn within_tracks_the_canonical_zoom_and_tile_across_calls() {
    let expr = create_expression(
        &json!(["within", {"type":"Polygon", "coordinates":[[[-5,-5],[5,-5],[5,5],[-5,5],[-5,-5]]]}]),
        &json!({"type":"boolean"}),
        None,
    )
    .unwrap();
    let contains = |tile, point| {
        let feature = Feature { geom_type: Some("Point"), geometry: Some(vec![vec![point]]), ..Default::default() };
        expr.evaluate(&mut EvalCtx { feature: Some(&feature), canonical: Some(tile), ..Default::default() }).truthy()
    };
    let tile = CanonicalTileId { z: 1, x: 1, y: 1 };
    assert!(contains(WORLD, [4096., 4096.]));
    assert!(contains(tile, [0., 0.]));
    assert!(!contains(CanonicalTileId { x: 0, ..tile }, [0., 0.]));
    assert!(contains(CanonicalTileId { x: 0, ..tile }, [8191., 0.]));
    assert!(contains(WORLD, [4096., 4096.]));
}

#[test]
fn within_wraps_short_lines_and_rejects_lines_crossing_a_hole() {
    let expr = create_expression(
        &json!(["within", {"type":"Polygon", "coordinates":[
            [[170,-5],[190,-5],[190,5],[170,5],[170,-5]],
            [[179,-1],[179,1],[181,1],[181,-1],[179,-1]]
        ]}]),
        &json!({"type":"boolean"}),
        None,
    )
    .unwrap();
    let contains = |a, b| {
        let feature = Feature {
            geom_type: Some("LineString"),
            geometry: Some(vec![vec![[a, 4096.], [b, 4096.]]]),
            ..Default::default()
        };
        expr.evaluate(&mut EvalCtx { feature: Some(&feature), canonical: Some(WORLD), ..Default::default() }).truthy()
    };
    assert!(contains(40., 80.));
    assert!(!contains(-40., 40.));
    assert!(!contains(40., 8152.));
}

fn distance_to(target: serde_json::Value) -> ml_style_eval::Expression {
    create_expression(&json!(["distance", target]), &json!({"type":"number", "default":-1}), None).unwrap()
}

fn origin() -> Feature {
    Feature { geom_type: Some("Point"), geometry: Some(vec![vec![[4096., 4096.]]]), ..Default::default() }
}

#[test]
fn distance_to_no_geometries_keeps_the_initial_infinity() {
    let feature = origin();
    let mut ctx = EvalCtx { feature: Some(&feature), canonical: Some(WORLD), ..Default::default() };
    for target in [
        json!({"type":"FeatureCollection", "features":[]}),
        json!({"type":"MultiLineString", "coordinates":[]}),
        json!({"type":"MultiPolygon", "coordinates":[]}),
    ] {
        let expr = distance_to(target);
        assert_eq!(expr.evaluate_without_error_handling(&mut ctx).unwrap().as_f64(), Some(f64::INFINITY));
        assert_eq!(expr.evaluate(&mut ctx).as_f64(), Some(f64::INFINITY));
    }
}

#[test]
fn distance_to_an_empty_component_fails_when_reached() {
    let feature = origin();
    let mut ctx = EvalCtx { feature: Some(&feature), canonical: Some(WORLD), ..Default::default() };
    for target in [
        json!({"type":"LineString", "coordinates":[]}),
        json!({"type":"Polygon", "coordinates":[]}),
        json!({"type":"Polygon", "coordinates":[[]]}),
        json!({"type":"MultiLineString", "coordinates":[[], [[10,10],[20,20]]]}),
        json!({"type":"MultiLineString", "coordinates":[[[10,10],[20,20]], []]}),
        json!({"type":"FeatureCollection", "features":[
            {"type":"Feature", "geometry":{"type":"LineString", "coordinates":[]}},
            {"type":"Feature", "geometry":{"type":"Point", "coordinates":[0,0]}}
        ]}),
    ] {
        let expr = distance_to(target.clone());
        assert!(expr.evaluate_without_error_handling(&mut ctx).is_err(), "{target}");
        assert_eq!(expr.evaluate(&mut ctx).as_f64(), Some(-1.), "{target}");
    }
}

#[test]
fn distance_zero_short_circuits_before_a_later_empty_component() {
    let feature = origin();
    let mut ctx = EvalCtx { feature: Some(&feature), canonical: Some(WORLD), ..Default::default() };
    for target in [
        json!({"type":"MultiLineString", "coordinates":[[[0,0],[10,10]], []]}),
        json!({"type":"FeatureCollection", "features":[
            {"type":"Feature", "geometry":{"type":"Point", "coordinates":[0,0]}},
            {"type":"Feature", "geometry":{"type":"Polygon", "coordinates":[[]]}}
        ]}),
    ] {
        assert_eq!(distance_to(target).evaluate_without_error_handling(&mut ctx).unwrap().as_f64(), Some(0.));
    }
}

#[test]
fn distance_to_polygon_does_not_index_an_empty_interior_ring() {
    let feature = origin();
    let mut ctx = EvalCtx { feature: Some(&feature), canonical: Some(WORLD), ..Default::default() };
    let expr = distance_to(json!({"type":"Polygon", "coordinates":[[[10,10],[20,10],[20,20],[10,10]], []]}));
    assert!(expr.evaluate_without_error_handling(&mut ctx).unwrap().as_f64().unwrap().is_nan());
    assert_eq!(expr.evaluate(&mut ctx).as_f64(), Some(-1.));
}

#[test]
fn distance_from_polygon_to_empty_line_is_an_error() {
    let feature = Feature {
        geom_type: Some("Polygon"),
        geometry: Some(vec![vec![[0., 0.], [10., 0.], [10., 10.], [0., 0.]]]),
        ..Default::default()
    };
    let mut ctx = EvalCtx { feature: Some(&feature), canonical: Some(WORLD), ..Default::default() };
    let expr = distance_to(json!({"type":"LineString", "coordinates":[]}));
    assert!(expr.evaluate_without_error_handling(&mut ctx).is_err());
    assert_eq!(expr.evaluate(&mut ctx).as_f64(), Some(-1.));
}

#[test]
fn nested_assertion_keeps_its_runtime_error_path() {
    let expr = create_expression(&json!(["+", 1, ["number", ["get", "missing"]]]), &json!({}), None).unwrap();
    let error = expr.evaluate_without_error_handling(&mut EvalCtx::default()).unwrap_err();
    assert_eq!(error.path, "[2]");
}

#[test]
fn distance_with_only_zero_area_rings_uses_the_property_fallback() {
    let expr = distance_to(json!({"type": "Point", "coordinates": [0, 0]}));
    let ring = vec![[0., 0.], [1., 0.], [2., 0.], [0., 0.]];
    let feature =
        Feature { geom_type: Some("Polygon"), geometry: Some(vec![ring.clone(), ring]), ..Default::default() };
    let mut ctx = EvalCtx { feature: Some(&feature), canonical: Some(WORLD), ..Default::default() };
    assert!(expr.evaluate_without_error_handling(&mut ctx).is_err());
    assert_eq!(expr.evaluate(&mut ctx).as_f64(), Some(-1.));
}

#[test]
fn bound_state_does_not_leak_to_the_next_expression() {
    let input = json!(["global-state", "n"]);
    let spec = json!({"type": "number"});
    let bound = create_expression(&input, &spec, Some(&json!({"n": 42}))).unwrap();
    let runtime = create_expression(&input, &spec, None).unwrap();
    let Value::Object(state) = Value::from_json(&json!({"n": 7})) else { unreachable!() };
    let mut ctx =
        EvalCtx { globals: Globals { global_state: Some(state.clone()), ..Default::default() }, ..Default::default() };
    assert_eq!(bound.evaluate(&mut ctx).as_f64(), Some(42.));
    assert_eq!(runtime.evaluate(&mut ctx).as_f64(), Some(7.));
    assert!(Arc::ptr_eq(ctx.globals.global_state.as_ref().unwrap(), &state));
}

#[test]
fn failing_expression_leaves_absent_state_absent() {
    let expr = create_expression(
        &json!(["error", ["to-string", ["global-state", "message"]]]),
        &json!({"type": "number", "default": -1}),
        Some(&json!({"message": "bound"})),
    )
    .unwrap();
    let mut ctx = EvalCtx::default();
    assert_eq!(expr.evaluate_without_error_handling(&mut ctx).unwrap_err().message, "bound");
    assert!(ctx.globals.global_state.is_none());
    assert_eq!(expr.evaluate(&mut ctx).as_f64(), Some(-1.));
    assert!(ctx.globals.global_state.is_none());
}

#[test]
fn nested_distance_reports_the_failing_expression_path() {
    let expr = create_expression(
        &json!(["+", 1, ["distance", {"type":"LineString", "coordinates":[]}]]),
        &json!({"type":"number", "default":-1}),
        None,
    )
    .unwrap();
    let feature = origin();
    let mut ctx = EvalCtx { feature: Some(&feature), canonical: Some(WORLD), ..Default::default() };
    let error = expr.evaluate_without_error_handling(&mut ctx).unwrap_err();
    assert_eq!(error.path, "[2]");
    assert_eq!(expr.evaluate(&mut ctx).as_f64(), Some(-1.));
}

#[test]
fn array_conversion_identifies_the_first_invalid_item() {
    for (ty, items, expected) in [
        ("colorArray", json!(["red", "bad color", 42]), "CSS color string"),
        ("numberArray", json!([0, "bad number", true]), "number"),
    ] {
        let expr = create_expression(&json!(["get", "values"]), &json!({"type":ty}), None).unwrap();
        let Value::Object(props) = Value::from_json(&json!({"values":items})) else { unreachable!() };
        let feature = Feature { properties: ml_style_eval::Properties::Object(props), ..Default::default() };
        let mut ctx = EvalCtx { feature: Some(&feature), ..Default::default() };
        let error = expr.evaluate_without_error_handling(&mut ctx).unwrap_err();
        assert!(error.message.contains("index 1") && error.message.contains(expected), "{error:?}");
    }
}
