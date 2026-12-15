use ml_style_eval::style::{
    Diagnostic, DiagnosticCode,
    DiagnosticCode::*,
    Document,
    Severity::{self, Error, Warning},
    validate,
};
use serde_json::{Value, json};

fn expect(items: &[Diagnostic], level: Severity, code: DiagnosticCode, path: &str) {
    assert!(
        items.iter().any(|d| d.severity == level && d.code == code && d.path == path && !d.message.is_empty()),
        "missing {level:?} {code:?} at {path}: {items:#?}"
    );
}

fn line(paint: Value) -> Value {
    json!({"version":8,"sources":{"roads":{"type":"vector","url":"local://tilejson"}},
 "layers":[{"id":"road","type":"line","source":"roads","source-layer":"ways","paint":paint}]})
}

#[test]
fn checked_loading_preserves_diagnostics_and_distinguishes_errors_from_warnings() {
    let mut style = line(json!({"line-width":{"stops":[[0,1],[10,5]]}}));
    style["light"] = json!({"intensity":0.25});
    style["layers"].as_array_mut().unwrap().push(json!({"id":"edge","ref":"road"}));
    let warnings = validate(&style);
    assert!(!warnings.is_empty() && warnings.iter().all(|d| d.severity == Warning));
    let doc = Document::parse(style.clone()).unwrap();
    assert_eq!(doc.layers().len(), 2);
    assert_eq!(doc.sources()[0].0, "roads");
    assert_eq!(doc.light().unwrap().evaluate("intensity", 0.).unwrap().as_f64(), Some(0.25));
    assert_eq!(Document::parse_with_diagnostics(style.clone()).1, warnings);

    style["layers"][0]["filter"] = json!(["=="]);
    let errors = validate(&style);
    expect(&errors, Error, Compilation, "layers[0].filter");
    assert_eq!(Document::parse(style.clone()).unwrap_err().as_ref(), errors);
    assert!(Document::parse_lenient(style.clone()).layers()[0].filter().is_none());
    let (doc, diagnostics) = Document::parse_with_diagnostics(style);
    assert_eq!(diagnostics, errors);
    assert_eq!(doc.layers().len(), 2);
    assert!(doc.layers().iter().all(|l| l.filter().is_none()));
}

#[test]
fn checked_loading_handles_missing_layers_and_invalid_roots() {
    for style in [Value::Null, json!([]), json!({}), json!({"version":8,"sources":{},"sky":42,"layers":false})] {
        let expected = validate(&style);
        assert_eq!(Document::parse(style.clone()).unwrap_err().as_ref(), expected);
        let (doc, diagnostics) = Document::parse_with_diagnostics(style);
        assert_eq!(diagnostics, expected);
        assert!(doc.layers().is_empty());
    }
}

#[test]
fn reports_required_fields_without_mutation() {
    expect(&validate(&Value::Null), Error, Structure, "$");
    let items = validate(&json!({}));
    expect(&items, Error, Version, "version");
    expect(&items, Error, Structure, "sources");
    expect(&items, Error, Structure, "layers");
    let s =
        json!({"version":7,"sources":{},"layers":[{},{"type":"background","id":"x"},{"type":"background","id":"x"}]});
    let before = s.clone();
    let items = validate(&s);
    assert_eq!(before, s);
    assert_eq!(items, validate(&s));
    expect(&items, Error, Structure, "layers[0].id");
    expect(&items, Error, Compilation, "layers[0].type");
    expect(&items, Error, DuplicateLayer, "layers[2].id");
}

#[test]
fn validates_source_declarations_and_compatibility() {
    let s = json!({"version":8,"sources":{
       "bad.name":{"type":"vector","tiles":[3],"minzoom":10,"maxzoom":9},
       "dem":{"type":"raster-dem","url":"local://terrain"},
       "places":{"type":"geojson"},
       "roads":{"type":"vector","tiles":["local://tile"]}
    },"layers":[
       {"id":"a","type":"fill","source":"missing"},
       {"id":"b","type":"line","source":"dem"},
       {"id":"c","type":"hillshade","source":"dem"},
       {"id":"d","type":"line","source":"roads"},
       {"id":"e","type":"line","source":"places","source-layer":"a"},
       {"id":"f","type":"circle","source":"places","minzoom":8,"maxzoom":8}
    ]});
    let d = validate(&s);
    expect(&d, Error, Structure, r#"sources["bad.name"].tiles"#);
    expect(&d, Error, ZoomRange, r#"sources["bad.name"].maxzoom"#);
    expect(&d, Error, Structure, r#"sources["places"].data"#);
    expect(&d, Error, UnknownSource, "layers[0].source");
    expect(&d, Error, SourceType, "layers[1].source");
    assert!(!d.iter().any(|d| d.path.starts_with("layers[2]")));
    expect(&d, Error, Structure, "layers[3].source-layer");
    expect(&d, Error, SourceType, "layers[4].source-layer");
    expect(&d, Error, ZoomRange, "layers[5].maxzoom");
}

#[test]
fn checks_type_enum_array_elements_and_expression_paths() {
    let mut s = line(json!({"line-width":"wide","line-translate":[1,false],"line-opacity":["literal",2],
    "line-dasharray":["literal",[2,-1]],"line-blur":["+",1,"x"],"nonexistent":0}));
    s["layers"][0]["layout"] = json!({"line-cap":"fake"});
    let d = validate(&s);
    expect(&d, Error, PropertyType, r#"layers[0].paint["line-width"]"#);
    expect(&d, Error, PropertyType, r#"layers[0].layout["line-cap"]"#);
    expect(&d, Error, PropertyType, r#"layers[0].paint["line-translate"][1]"#);
    expect(&d, Error, PropertyRange, r#"layers[0].paint["line-opacity"][1]"#);
    expect(&d, Error, PropertyRange, r#"layers[0].paint["line-dasharray"][1][1]"#);
    expect(&d, Error, Compilation, r#"layers[0].paint["line-blur"][2]"#);
    expect(&d, Error, Compilation, r#"layers[0].paint["nonexistent"]"#);
}

#[test]
fn valid_forward_ref_and_invalid_ref_fields() {
    let mut s = line(json!({}));
    s["layers"].as_array_mut().unwrap().insert(0, json!({"id":"outline","ref":"road","paint":{"line-width":2}}));
    assert_eq!(validate(&s), []);
    s["layers"][0]["layout"] = json!({});
    s["layers"].as_array_mut().unwrap().push(json!({"id":"next","ref":"outline"}));
    let d = validate(&s);
    expect(&d, Error, InvalidReference, "layers[0].layout");
    expect(&d, Error, InvalidReference, "layers[2].ref");
}

#[test]
fn warns_on_legacy_and_proven_dependencies_only() {
    let mut s = line(json!({"line-width":{"stops":[[0,1],[10,5]]}}));
    s["layers"][0]["layout"] = json!({"line-round-limit":1.5});
    let d = validate(&s);
    expect(&d, Warning, LegacyFunction, r#"layers[0].paint["line-width"]"#);
    expect(&d, Warning, Requires, r#"layers[0].layout["line-round-limit"]"#);
    assert!(d.iter().all(|x| x.severity == Warning));
    s["layers"][0]["layout"]["line-join"] = json!(["match", ["get", "class"], "road", "round", "miter"]);
    assert!(!validate(&s).iter().any(|x| x.code == Requires));
}

#[test]
fn valid_styles_and_runtime_values_are_not_rejected() {
    let s = line(json!({"line-opacity":["number",["get","opacity"]],"line-color":"red","line-translate":[1,2]}));
    assert_eq!(validate(&s), []);
    let d = validate(&line(json!({"line-translate":[1]})));
    expect(&d, Error, PropertyType, r#"layers[0].paint["line-translate"]"#);
}

#[test]
fn document_fields_match_upstream_diagnostics() {
    let fixture: Value = serde_json::from_str(include_str!("compatibility/validation.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let mut style = json!({"version":8,"sources":{},"layers":[]});
        style.as_object_mut().unwrap().extend(case["fields"].as_object().unwrap().clone());
        let errors: Vec<_> = validate(&style)
            .into_iter()
            .filter(|d| d.severity == Error)
            .map(|d| format!("{}: {}", d.path.replace("sources[\"map\"]", "sources.map"), d.message))
            .collect();
        assert_eq!(json!(errors), case["errors"], "{style}");
    }
}

#[test]
fn paint_transitions_require_an_eligible_property_and_valid_timing() {
    let valid = line(json!({"line-width-transition":{"duration":100,"delay":0}}));
    assert!(Document::parse(valid.clone()).is_ok());
    assert!(ml_style_eval::style::StyleCompiler::new(&valid).layer_diagnostics().is_empty());
    for paint in [
        json!({"line-width-transition":null}),
        json!({"line-width-transition":{"duration":-1}}),
        json!({"line-width-transition":{"delay":"fast"}}),
        json!({"line-width-transition":{"unknown":1}}),
        json!({"line-unknown-transition":{}}),
        json!({"line-gradient-transition":{}}),
    ] {
        assert!(Document::parse(line(paint.clone())).is_err(), "{paint}");
    }
}

#[test]
fn host_sources_skip_schema_checks_but_layer_validation_still_runs() {
    let mut style = json!({"version":8,"sources":{"screen":{"type":"canvas"}},
        "layers":[{"id":"screen","type":"raster","source":"screen"}]});
    assert!(Document::parse(style.clone()).is_ok());
    style["layers"][0]["paint"] = json!({"raster-opacity":2});
    assert!(Document::parse(style.clone()).is_err());
    style["layers"][0]["paint"] = json!({});
    style["sources"]["screen"] = json!({"type":"geojson","data":{}});
    assert!(Document::parse(style).is_err());
}
