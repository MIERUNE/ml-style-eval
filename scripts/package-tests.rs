use ml_style_eval::{
    EvalCtx, Value, compile_expression,
    style::{DiagnosticCode, Document, Severity, validate},
};
use serde_json::{Value as Json, json};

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
    assert!(Document::parse(style).is_err());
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
    Document::parse(style).unwrap();
    let input = json!(["match", ["zoom"], 2, 1, 0]);
    let expr = compile_expression(&input, &json!({"type":"number"}), None).unwrap();
    assert!(matches!(expr.evaluate(&EvalCtx::at_zoom(2.)), Value::Number(1.)));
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
    use ml_style_eval::style::Paint;
    for (raw, suffix) in [("1e400", ""), (r#"["literal",1e400]"#, "[1]"), (r#"["+",1e400,0]"#, "[1]")] {
        let mut style = json!({"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{}}]});
        style["layers"][0]["paint"]["background-opacity"] = serde_json::from_str(raw).unwrap();
        let path = format!(r#"layers[0].paint["background-opacity"]{suffix}"#);
        let (doc, diagnostics) = Document::parse_with_diagnostics(style.clone());
        let opacity = doc.layers()[0].paint(Paint::BackgroundOpacity).evaluate(&EvalCtx::default());
        assert!(
            diagnostics.iter().any(|d| d.path == path && d.severity == Severity::Error && d.message.contains("finite")),
            "{raw}: {opacity:?}, {diagnostics:?}"
        );
        assert_eq!(opacity.as_f64(), Some(1.0));
        assert!(Document::parse(style).is_err());
    }
}

#[test]
fn invalid_root_and_state_numbers_fall_back_without_affecting_valid_siblings() {
    use ml_style_eval::GlobalState;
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
    assert!(Document::parse(style.clone()).is_err());
    let (doc, diagnostics) = Document::parse_with_diagnostics(style);
    for path in ["light.intensity", r#"state["bad"].default"#] {
        assert!(diagnostics.iter().any(|d| d.path == path && d.severity == Severity::Error), "{diagnostics:?}");
    }
    assert_eq!(doc.light().unwrap().evaluate("intensity", 0.).unwrap().as_f64(), Some(0.5));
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
        Document::parse(style.clone()).unwrap();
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
        assert!(Document::parse(style.clone()).is_err());
        let (doc, issues) = Document::parse_with_diagnostics(style);
        assert_eq!(issues, diagnostics);
        assert_eq!(doc.sources().len(), 1);
    }
}
