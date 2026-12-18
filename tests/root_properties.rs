use ml_style_vm::{
    Feature, Properties, Value,
    style::{
        DiagnosticCode as Code, LayerType, Layout, Light, Paint, Projection, RootKey, RootProperties, Sky, Style,
        Terrain, lint, validate,
    },
};
use serde_json::json;

#[test]
fn extrusion_uses_the_same_feature_and_zoom_inputs_as_other_layers() {
    let style = json!({"version":8,"sources":{"buildings":{"type":"vector","url":"tiles.json"}},
        "layers":[{"id":"buildings","type":"fill-extrusion","source":"buildings","source-layer":"buildings",
            "layout":{"fill-extrusion-rounded-corner-distance":2},
            "paint":{"fill-extrusion-height":["number",["get","height"]],
                "fill-extrusion-base":1,"fill-extrusion-opacity":["interpolate",["linear"],["zoom"],8,0,12,1]}}]});
    assert_eq!(validate(&style), vec![]);
    let doc = Style::parse_lenient(style);
    let layer = &doc.layers()[0];
    assert_eq!(layer.layer_type(), &LayerType::FillExtrusion);
    assert!(!layer.has_uncompiled_inputs());
    assert_eq!(layer.property_keys(), ml_style_vm::analysis::PropertyKeys::Known(["height".into()].into()));
    let Value::Object(props) = Value::from_json(&json!({"height":35})) else { unreachable!() };
    let feature = Feature::new(Properties::Object(props));
    let paint = |key| layer.paint(key).evaluate(&ml_style_vm::EvalContext::at_zoom(10.).with_feature(&feature));
    assert_eq!(paint(Paint::FillExtrusionHeight).as_f64(), Some(35.));
    assert_eq!(paint(Paint::FillExtrusionOpacity).as_f64(), Some(0.5));
    assert!(matches!(paint(Paint::FillExtrusionVerticalGradient), Value::Bool(true)));
    assert_eq!(
        layer
            .layout(Layout::FillExtrusionRoundedCornerDistance)
            .evaluate(&ml_style_vm::EvalContext::at_zoom(10.))
            .as_f64(),
        Some(2.)
    );
}

#[test]
fn extrusion_properties_use_the_style_rewriters() {
    let mut style = json!({"layers":[{"type":"fill-extrusion","paint":{
        "fill-extrusion-height":{"stops":[[10,4],[14,16]]},
        "fill-extrusion-opacity":["*",0.5,0.5]
    }}]});
    assert_eq!(ml_style_vm::style::migrate(&mut style).converted_functions, 1);
    assert_eq!(ml_style_vm::style::optimize(&mut style), 1);
    let doc = Style::parse_lenient(style);
    let paint = |key| doc.layers()[0].paint(key).evaluate(&ml_style_vm::EvalContext::at_zoom(12.));
    assert_eq!(paint(Paint::FillExtrusionHeight).as_f64(), Some(10.));
    assert_eq!(paint(Paint::FillExtrusionOpacity).as_f64(), Some(0.25));
}

#[test]
fn every_root_property_in_the_bundled_examples_can_be_evaluated() {
    let reference: serde_json::Value = serde_json::from_str(include_str!("../reference/v8.json")).unwrap();
    let mut style =
        json!({"version":8,"layers":[],"sources":{"raster-dem-source":{"type":"raster-dem","url":"dem.json"}}});
    for name in ["light", "sky", "terrain", "projection"] {
        style[name] = reference["$root"][name]["example"].clone();
    }
    assert_eq!(validate(&style), vec![]);
    let doc = Style::parse_lenient(style);
    fn check<K: RootKey>(section: &RootProperties<K>, keys: &[K], reference: &serde_json::Value) {
        let fields = reference.as_object().unwrap();
        assert_eq!(keys.len(), fields.len());
        for (name, &key) in fields.keys().zip(keys) {
            assert_eq!(key.name(), name);
            assert_eq!(K::from_name(name), Some(key));
            if matches!(name.as_str(), "ambient-color" | "ambient-intensity") {
                assert!(section.get(key).is_none() && section.get(name).is_none());
            } else {
                assert!(std::ptr::eq(section.get(key).unwrap(), section.get(name).unwrap()));
            }
            let result = section.evaluate(key, 11.).unwrap();
            assert!(!result.is_null(), "{name}");
            assert_eq!(result.to_json(), section.evaluate(name.as_str(), 11.).unwrap().to_json());
        }
        assert!(section.get("unknown").is_none());
    }
    check(doc.light().unwrap(), &Light::ALL, &reference["light"]);
    check(doc.sky().unwrap(), &Sky::ALL, &reference["sky"]);
    check(doc.terrain().unwrap(), &Terrain::ALL, &reference["terrain"]);
    check(doc.projection().unwrap(), &Projection::ALL, &reference["projection"]);
}

#[test]
fn missing_required_field_keeps_the_other_slots_in_place() {
    let doc = Style::parse_lenient(json!({"terrain":{"exaggeration":2}}));
    let terrain = doc.terrain().unwrap();
    assert!(terrain.get(Terrain::Source).is_none());
    assert!(terrain.evaluate("source", 0.).is_none());
    assert_eq!(terrain.evaluate(Terrain::Exaggeration, 0.).unwrap().as_f64(), Some(2.));
}

#[test]
fn root_sections_evaluate_camera_expressions_and_defaults() {
    let empty = Style::parse_lenient(json!({}));
    assert!(
        empty.light().is_none() && empty.sky().is_none() && empty.terrain().is_none() && empty.projection().is_none()
    );
    let style = json!({"version":8,"sources":{"dem":{"type":"raster-dem","url":"dem.json"}},"layers":[],
        "light":{"intensity":["interpolate",["linear"],["zoom"],0,0,10,1],
            "position":["interpolate",["linear"],["zoom"],0,["literal",[1,10,20]],10,["literal",[3,20,40]]],
            "color-transition":{"duration":100}},
        "sky":{"atmosphere-blend":["step",["zoom"],0.2,5,0.7]},
        "terrain":{"source":"dem"},
        "projection":{"type":["interpolate",["linear"],["zoom"],10,"vertical-perspective",12,"mercator"]}});
    assert_eq!(lint(&style), vec![]);
    let doc = Style::parse_lenient(style);
    let light = doc.light().unwrap();
    assert_eq!(light.evaluate("intensity", 2.5).unwrap().as_f64(), Some(0.25));
    assert_eq!(light.evaluate("position", 5.).unwrap().to_json(), json!([2., 15., 30.]));
    assert_eq!(light.evaluate("anchor", 0.).unwrap().as_str(), Some("viewport"));
    let sky = doc.sky().unwrap();
    assert!(matches!(sky.evaluate("sky-color", 0.), Some(Value::Color(_))));
    assert_eq!(sky.evaluate("atmosphere-blend", 5.).unwrap().as_f64(), Some(0.7));
    let terrain = doc.terrain().unwrap();
    assert_eq!(terrain.evaluate("source", 0.).unwrap().as_str(), Some("dem"));
    assert_eq!(terrain.evaluate("exaggeration", 0.).unwrap().as_f64(), Some(1.));
    assert_eq!(
        doc.projection().unwrap().evaluate("type", 11.).unwrap().to_json(),
        json!({"from":"vertical-perspective","to":"mercator","transition":0.5})
    );
}

#[test]
fn invalid_root_values_report_paths_and_fall_back_individually() {
    let style = json!({"version":8,"sources":{},"layers":[],
        "light":{"anchor":"bad","position":[1,2],"intensity":1.1,"color":"invalid","extra":true},
        "sky":{"fog-color":["get","fog"],"sky-color-transition":{"delay":-1},"horizon-fog-blend":0.3},
        "terrain":{"source":"missing","exaggeration":["zoom"]},
        "projection":{"type":42}});
    let diagnostics = validate(&style);
    for (path, code) in [
        ("light.anchor", Code::PropertyType),
        ("light.position", Code::PropertyType),
        ("light.intensity", Code::PropertyRange),
        ("light.extra", Code::Structure),
        ("light.color", Code::PropertyType),
        ("sky.fog-color", Code::Compilation),
        ("sky.sky-color-transition.delay", Code::PropertyRange),
        ("terrain.exaggeration", Code::PropertyType),
        ("projection.type", Code::PropertyType),
    ] {
        assert!(diagnostics.iter().any(|d| d.path == path && d.code == code), "{path} {diagnostics:?}");
    }
    let doc = Style::parse_lenient(style);
    assert_eq!(doc.light().unwrap().evaluate("intensity", 0.).unwrap().as_f64(), Some(0.5));
    assert_eq!(doc.sky().unwrap().evaluate("horizon-fog-blend", 0.).unwrap().as_f64(), Some(0.3));
    assert_eq!(doc.projection().unwrap().evaluate("type", 0.).unwrap().as_str(), Some("mercator"));
}

#[test]
fn projection_preserves_literal_transition_states() {
    for state in [
        json!(["vertical-perspective", "mercator", 0.25]),
        json!({"from":"vertical-perspective","to":"mercator","transition":0.25}),
    ] {
        let style = json!({"version":8,"sources":{},"layers":[],"projection":{"type":state}});
        assert_eq!(validate(&style), vec![]);
        assert_eq!(Style::parse_lenient(style).projection().unwrap().evaluate("type", 4.).unwrap().to_json(), state);
    }
}

#[test]
fn terrain_requires_an_object_and_a_nonnegative_scale() {
    for (terrain, path, code) in [
        (json!({"source":42}), "terrain.source", Code::PropertyType),
        (json!(false), "terrain", Code::Structure),
        (json!({"source":"tiles","exaggeration":-1}), "terrain.exaggeration", Code::PropertyRange),
    ] {
        let style =
            json!({"version":8,"layers":[],"sources":{"tiles":{"type":"vector","url":"tiles.json"}},"terrain":terrain});
        assert!(validate(&style).iter().any(|d| d.path == path && d.code == code));
    }
}

#[test]
fn root_properties_bind_declared_state_and_evaluate_zoom_functions() {
    let style = json!({"version":8,"sources":{},"layers":[],
        "state":{"anchor":{"default":"map"},"blend":{"default":0.75},"projection":{"default":"mercator"}},
        "light":{"anchor":["global-state","anchor"], "intensity":{"stops":[[0,0],[10,1]]},
                 "position":{"stops":[[0,[1,10,20]],[10,[3,20,40]]]}},
        "sky":{"atmosphere-blend":["global-state","blend"]},
        "projection":{"type":["global-state","projection"]}});
    for doc in [Style::parse(style.clone()).unwrap(), Style::parse_lenient(style)] {
        let light = doc.light().unwrap();
        assert_eq!(light.evaluate("anchor", 0.).unwrap().as_str(), Some("map"));
        assert_eq!(light.evaluate("intensity", 5.).unwrap().as_f64(), Some(0.5));
        assert_eq!(light.evaluate("position", 5.).unwrap().to_json(), json!([2., 15., 30.]));
        assert_eq!(doc.sky().unwrap().evaluate("atmosphere-blend", 0.).unwrap().as_f64(), Some(0.75));
        assert_eq!(doc.projection().unwrap().evaluate("type", 0.).unwrap().as_str(), Some("mercator"));
    }
}

#[test]
fn root_zoom_functions_reject_invalid_stops_and_feature_inputs() {
    for intensity in [
        json!({"stops":[]}),
        json!({"stops":[[0]]}),
        json!({"stops":[[1,0],[0,1]]}),
        json!({"stops":[[0,2]]}),
        json!({"stops":[[0,"bad"]]}),
        json!({"property":"x","stops":[[0,0],[1,1]]}),
        json!(["get", "x"]),
    ] {
        let style = json!({"version":8,"sources":{},"layers":[],"light":{"intensity":intensity}});
        assert!(Style::parse(style).is_err(), "{intensity}");
    }
}

#[test]
fn legacy_zoom_stops_follow_the_same_ordering_at_root_and_layer_level() {
    for (stops, valid) in [
        (json!([[0, 0.1], [0, 0.9], [5, 1]]), true),
        (json!([[0, 1], [5, 0.5], [5, 0.75], [10, 1]]), true),
        (json!([[1, 1], [0, 0]]), false),
        (json!([]), false),
    ] {
        let root = json!({"version":8,"sources":{},"layers":[],"light":{"intensity":{"stops":stops}}});
        let layer = json!({"version":8,"sources":{},"layers":[{"id":"bg","type":"background",
            "paint":{"background-opacity":{"stops":stops}}}]});
        for style in [root, layer] {
            assert_eq!(Style::parse(style.clone()).is_ok(), valid, "{style}");
        }
    }
}

#[test]
fn ambient_defaults_follow_the_light_at_each_zoom() {
    let style = Style::parse_lenient(json!({"light":{
        "color":["step", ["zoom"], "red", 5, "blue"],
        "intensity":["step", ["zoom"], 0.25, 5, 0.75]
    }}));
    let light = style.light().unwrap();
    for (zoom, expected) in [(4., 0.75), (5., 0.25)] {
        assert_eq!(light.evaluate(Light::AmbientIntensity, zoom).unwrap().as_f64(), Some(expected));
        assert_eq!(
            light.evaluate(Light::AmbientColor, zoom).unwrap().to_json(),
            light.evaluate(Light::Color, zoom).unwrap().to_json()
        );
    }
    let style = Style::parse_lenient(json!({"light":{"ambient-intensity":0, "ambient-color":"red"}}));
    let light = style.light().unwrap();
    assert_eq!(light.evaluate("ambient-intensity", 0.).unwrap().as_f64(), Some(0.));
    assert_ne!(light.evaluate("ambient-color", 0.).unwrap().to_json(), light.evaluate("color", 0.).unwrap().to_json());
}

#[test]
fn unusable_terrain_sources_are_lint_warnings() {
    for (terrain, code) in [
        (json!({}), Code::Structure),
        (json!({"source":"missing"}), Code::UnknownSource),
        (json!({"source":"tiles"}), Code::SourceType),
    ] {
        let style =
            json!({"version":8,"layers":[],"sources":{"tiles":{"type":"vector","url":"tiles.json"}},"terrain":terrain});
        assert!(validate(&style).is_empty());
        assert!(Style::parse(style.clone()).is_ok());
        assert!(lint(&style).iter().any(|d| d.path == "terrain.source"
            && d.code == code
            && d.severity == ml_style_vm::style::Severity::Warning));
    }
}
