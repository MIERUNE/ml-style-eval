use ml_style_vm::{
    EvalContext, Feature, GeometryType, GlobalState, Value, compile_expression, compile_filter,
    plan::FilterPlan,
    style::{DiagnosticCode, Style, Severity, validate},
};
use serde_json::{Value as Json, json};

#[test]
fn string_conversions_preserve_text_and_js_truthiness() {
    use ml_style_vm::value::Formatted;

    for text in ["", "0", "道路"] {
        let borrowed = Value::from(text);
        let owned: Value = text.to_owned().into();
        assert_eq!(borrowed.as_str(), Some(text));
        assert!(borrowed.strict_eq(&owned));
        assert_eq!(owned.is_truthy(), !text.is_empty());
        let label = Formatted::from(text.to_owned());
        assert_eq!(label.sections.len(), 1);
        assert_eq!(label.sections[0].text, text);
    }
}

#[test]
fn prepared_scan_uses_the_callers_zoom_and_preserves_errors() {
    use ml_style_vm::analysis::ExpressionInfo;

    let expr = compile_expression(
        &json!(["step", ["zoom"], 2, 10, ["number", ["get", "width"]]]),
        &json!({"type":"number","default":1}),
        None,
    )
    .unwrap();
    let info: ExpressionInfo = expr.explain();
    assert_eq!(info.result_type, "number");
    let mut scan = expr.scan();
    let missing = Feature::default();
    for zoom in [12., 9., 12.] {
        let ctx = EvalContext::at_zoom(zoom).with_feature(&missing);
        let result = expr.try_evaluate(&ctx).map(|v| v.as_f64());
        assert_eq!(result.is_err(), zoom >= 10.);
        assert_eq!(scan.try_evaluate(&ctx).map(|v| v.as_f64()), result);
        assert_eq!(scan.evaluate(&ctx).as_f64(), Some(if zoom >= 10. { 1. } else { 2. }));
    }
}

#[test]
fn legacy_conversion_checks_numeric_labels_before_building_the_expression() {
    use ml_style_vm::{ParseErrors, convert_function};
    let spec = json!({"type":"number","expression":{"interpolated":true}});
    let input: Json = serde_json::from_str(r#"{"stops":[[0,2],[-0.0,2],[1,4],[1e0,4]]}"#).unwrap();
    let converted: Result<Json, ParseErrors> = convert_function(&input, &spec);
    assert_eq!(converted.unwrap(), json!(["interpolate", ["linear"], ["zoom"], 0, 2, 1, 4]));

    let conflict: Json = serde_json::from_str(r#"{"stops":[[1,2],[1.0,3]]}"#).unwrap();
    assert_eq!(convert_function(&conflict, &spec).unwrap_err()[0].path, "stops[1][0]");
    let overflow: Json = serde_json::from_str(r#"{"stops":[[1e400,2]]}"#).unwrap();
    assert!(convert_function(&overflow, &spec).is_err());
}

#[test]
fn document_state_can_be_bound_or_supplied_at_evaluation_time() {
    let doc = Style::parse(json!({
        "version":8, "sources":{}, "layers":[], "state":{"visible":{"default":true}}
    }))
    .unwrap();
    let input = json!(["==", ["global-state", "visible"], true]);
    let bound = compile_filter(&input, Some(doc.global_state())).unwrap();
    let dynamic = compile_filter(&input, None).unwrap();
    let defaults = EvalContext::default().with_global_state(doc.global_state().clone());
    let hidden = EvalContext::default().with_global_state(GlobalState::from_values(&json!({"visible":false})).unwrap());
    assert!(dynamic.try_evaluate(&defaults).unwrap().is_truthy());
    assert!(!dynamic.try_evaluate(&hidden).unwrap().is_truthy());
    assert!(bound.try_evaluate(&hidden).unwrap().is_truthy());
}

#[test]
fn typed_geometry_filters_agree_across_individual_and_batch_evaluation() {
    let unknown = compile_filter(&json!(["==", ["geometry-type"], "Unknown"]), None).unwrap();
    let line = compile_filter(&json!(["==", "$type", "LineString"]), None).unwrap();
    let filters = [std::sync::Arc::new(unknown),std::sync::Arc::new(line)];
    let plan = FilterPlan::new(&filters);
    let mut scan = plan.scan(&ml_style_vm::Environment::at_zoom(0.));
    let mut matches = [false; 2];
    let missing = Feature::default();
    assert!(!filters[0].try_evaluate(&EvalContext::new(&missing)).unwrap().is_truthy());
    for code in 0..=3 {
        let ty = GeometryType::from_mvt(code).unwrap();
        let feature = Feature::default().with_geometry_type(ty);
        scan.evaluate(&feature,&mut matches);
        for ((hit, filter), expected) in matches.into_iter().zip(&filters).zip([code == 0, code == 2]) {
            assert_eq!(filter.try_evaluate(&EvalContext::new(&feature)).unwrap().is_truthy(), expected);
            assert_eq!(hit, expected);
        }
    }
}

#[test]
fn out_of_range_document_numbers_have_paths() {
    let style: Json =
        serde_json::from_str(r#"{"version":8,"sources":{},"layers":[],"zoom":1e400,"center":[0,-1e400]}"#).unwrap();
    let diagnostics = validate(&style);
    for path in ["zoom", "center[1]"] {
        assert!(
            diagnostics
                .iter()
                .any(|d| d.path == path && d.code == DiagnosticCode::PropertyRange && d.severity == Severity::Error),
            "{diagnostics:?}"
        );
    }
    assert!(Style::parse(style).is_err());
}

#[test]
fn out_of_range_match_labels_keep_the_safe_integer_diagnostic() {
    for label in ["1e400", "[-1e400,1]", "9007199254740992"] {
        let expression: Json = serde_json::from_str(&format!(r#"["match",["get","x"],{label},1,0]"#)).unwrap();
        let errors = compile_expression(&expression, &json!({"type":"number"}), None).err().unwrap();
        assert_eq!(errors[0].path, "[2]");
        assert!(errors[0].message.contains("9007199254740991"));
    }
}

#[test]
fn packaged_crate_evaluates_valid_numbers() {
    let style = json!({"version":8,"sources":{},"layers":[],"zoom":0.25,"center":[0,0]});
    Style::parse(style).unwrap();
    let input = json!(["match", ["zoom"], 2, 1, 0]);
    let expr = compile_expression(&input, &json!({"type":"number"}), None).unwrap();
    assert!(matches!(expr.evaluate(&EvalContext::at_zoom(2.)), Value::Number(1.)));
}

#[test]
fn numeric_expressions_reject_overflow_at_the_literal() {
    let spec = json!({"type":"number"});
    for (raw, key) in [
        ("1e400", ""),
        (r#"["literal",-1e400]"#, "[1]"),
        (r#"["+",1e400,0]"#, "[1]"),
        (r#"["+",0,["literal",1e400]]"#, "[2][1]"),
        (r#"["length",["literal",[0,1e400]]]"#, "[1][1][1]"),
    ] {
        let input: Json = serde_json::from_str(raw).unwrap();
        let errors = compile_expression(&input, &spec, None).err().unwrap_or_else(|| panic!("accepted {raw}"));
        assert_eq!(errors[0].path, key, "{raw}");
        assert!(errors[0].message.contains("finite"), "{errors:?}");
    }
}

#[test]
fn invalid_opacity_uses_the_default_only_in_lenient_documents() {
    use ml_style_vm::style::Paint;
    for (raw, suffix) in [("1e400", ""), (r#"["literal",1e400]"#, "[1]"), (r#"["+",1e400,0]"#, "[1]")] {
        let mut style = json!({"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{}}]});
        style["layers"][0]["paint"]["background-opacity"] = serde_json::from_str(raw).unwrap();
        let path = format!(r#"layers[0].paint["background-opacity"]{suffix}"#);
        let (doc, diagnostics) = ml_style_vm::style::StyleCompiler::new().compile(&style).into_parts();
        let opacity = doc.layers()[0].paint(Paint::BackgroundOpacity).evaluate(&EvalContext::default());
        assert!(
            diagnostics.iter().any(|d| d.path == path && d.severity == Severity::Error && d.message.contains("finite")),
            "{raw}: {opacity:?}, {diagnostics:?}"
        );
        assert_eq!(opacity.as_f64(), Some(1.0));
        assert!(Style::parse(style).is_err());
    }
}

#[test]
fn invalid_root_and_state_numbers_fall_back_without_affecting_valid_siblings() {
    use ml_style_vm::GlobalState;
    let style: Json = serde_json::from_str(
        r#"{
        "version":8,"sources":{},"layers":[],
        "light":{"intensity":-1e400},
        "state":{"bad":{"default":1e400},"good":{"default":3}}
    }"#,
    )
    .unwrap();
    assert!(GlobalState::from_declarations(&style["state"]).is_err());
    assert!(GlobalState::from_values(&style["state"]["bad"]).is_err());
    assert!(Style::parse(style.clone()).is_err());
    let (doc, diagnostics) = ml_style_vm::style::StyleCompiler::new().compile(&style).into_parts();
    for path in ["light.intensity", r#"state["bad"].default"#] {
        assert!(diagnostics.iter().any(|d| d.path == path && d.severity == Severity::Error), "{diagnostics:?}");
    }
    assert_eq!(doc.light().unwrap().evaluate("intensity", &ml_style_vm::Environment::at_zoom(0.)).unwrap().as_f64(), Some(0.5));
    assert!(matches!(doc.global_state().values().get("bad"), Some(Value::Null)));
    assert_eq!(doc.global_state().values()["good"].as_f64(), Some(3.));
}

#[test]
fn source_zooms_and_coordinates_require_finite_numbers() {
    for (kind, mut source) in [
        ("vector", json!({"url":"local://tiles"})),
        ("raster", json!({"url":"local://tiles"})),
        ("raster-dem", json!({"url":"local://tiles"})),
        ("geojson", json!({"data":"local://points"})),
        ("image", json!({"url":"local://image","coordinates":[[0,1],[1,1],[1,0],[0,0]]})),
        ("video", json!({"urls":["local://video"],"coordinates":[[0,1],[1,1],[1,0],[0,0]]})),
    ] {
        source["type"] = json!(kind);
        let mut style = json!({"version":8,"layers":[],"sources":{"s":source}});
        Style::parse(style.clone()).unwrap();
        let src = &mut style["sources"]["s"];
        let paths = if matches!(kind, "image" | "video") {
            src["coordinates"][0][1] = serde_json::from_str("1e400").unwrap();
            src["coordinates"][3][0] = serde_json::from_str("-1e400").unwrap();
            ["coordinates[0][1]", "coordinates[3][0]"]
        } else {
            src["minzoom"] = serde_json::from_str("-1e400").unwrap();
            src["maxzoom"] = serde_json::from_str("1e400").unwrap();
            ["minzoom", "maxzoom"]
        };
        let diagnostics = validate(&style);
        for suffix in paths {
            let path = format!(r#"sources["s"].{suffix}"#);
            assert!(
                diagnostics.iter().any(|d| d.code == DiagnosticCode::PropertyRange
                    && d.severity == Severity::Error
                    && d.path == path),
                "{kind}: {diagnostics:?}"
            );
        }
        assert!(Style::parse(style.clone()).is_err());
        let (doc, issues) = ml_style_vm::style::StyleCompiler::new().compile(&style).into_parts();
        assert_eq!(issues, diagnostics);
        assert_eq!(doc.sources().len(), 1);
    }
}

#[test]
fn numeric_defaults_must_fit_a_finite_double() {
    let spec: Json =
        serde_json::from_str(r#"{"type":"number","default":1e400,"property-type":"data-driven"}"#).unwrap();
    for compile in [compile_expression, ml_style_vm::compile_property_expression] {
        let errors = compile(&json!(["get", "n"]), &spec, None).err().unwrap();
        assert_eq!(errors[0].path, "default");
        assert!(errors[0].message.contains("finite"));
    }
}

#[cfg(not(feature = "std"))]
#[test]
fn mixed_dependencies_keep_libm_for_folded_and_dynamic_math() {
    let x = 0.247_f64;
    for input in [json!(x), json!(["zoom"])] {
        let expr = compile_expression(&json!(["sin", input]), &json!({"type":"number"}), None).unwrap();
        let actual = expr.try_evaluate(&EvalContext::at_zoom(x)).unwrap().as_f64().unwrap();
        assert_eq!(actual.to_bits(), libm::sin(x).to_bits());
    }
}

#[cfg(feature = "archive")]
#[test]
fn archived_geojson_preserves_depth_and_reserved_property_names() {
    use ml_style_vm::{archive::Archive, source::Source};

    let mut nested = json!(123);
    for _ in 0..126 {
        nested = Json::Array(vec![nested]);
    }
    let mut reserved = Json::Object(Default::default());
    reserved["$serde_json::private::Number"] = json!("123");
    for properties in [json!({"nested": nested}), reserved] {
        let mut style = json!({"version":8,"sources":{"s":{"type":"geojson",
            "data":{"type":"Feature","geometry":null}}},"layers":[]});
        style["sources"]["s"]["data"]["properties"] = properties.clone();
        let doc = Style::parse(style).unwrap();
        let bytes = doc.to_archive().unwrap().to_bytes().unwrap();
        let restored = Style::from_archive(Archive::from_bytes(&bytes).unwrap()).unwrap();
        let Source::GeoJson(source) = &restored.sources()[0].1 else { panic!("expected GeoJSON") };
        assert_eq!(source.data["properties"], properties);
    }
}
