use ml_style_eval::{
    Properties, Value,
    analysis::PropertyKeys,
    compile_expression, compile_filter,
    style::{Document, StyleCompiler, resolve_tokens},
};
use serde_json::{Value as J, json};

fn known(names: &[&str]) -> PropertyKeys {
    PropertyKeys::Known(names.iter().map(|s| s.to_string()).collect())
}

fn keys(input: J) -> PropertyKeys {
    compile_expression(&input, &J::Null, None).unwrap().property_keys()
}

#[test]
fn feature_reads_include_all_branches_and_bindings() {
    let input = json!([
        "let",
        "label",
        ["get", "name"],
        "unused",
        ["get", "alt"],
        ["case", ["has", "name"], ["var", "label"], ["get", "fallback"]]
    ]);
    assert_eq!(keys(input), known(&["name", "alt", "fallback"]));
    assert_eq!(keys(json!(["literal", ["get", "ignored"]])), known(&[]));
    assert_eq!(keys(json!(["feature-state", "selected"])), known(&[]));
    assert_eq!(keys(json!(["global-state", "language"])), known(&[]));
    assert_eq!(keys(json!(["get", ""])), known(&[""]));
    assert_eq!(keys(json!(["get", "$id"])), known(&["$id"]));
}

#[test]
fn explicit_objects_only_contribute_their_own_feature_reads() {
    for op in ["get", "has"] {
        assert_eq!(keys(json!([op, "x", ["literal", {"x":1}]])), known(&[]));
        assert_eq!(keys(json!([op, "x", ["object", ["get", "data"]]])), known(&["data"]));
        assert_eq!(
            keys(json!([op, ["string", ["get", "field"]], ["object", ["global-state", "labels"]]])),
            known(&["field"])
        );
        assert_eq!(keys(json!([op, ["string", ["get", "field"]]])), PropertyKeys::All);
        assert_eq!(keys(json!([op, "x", ["properties"]])), PropertyKeys::All);
    }
    assert_eq!(keys(json!(["properties"])), PropertyKeys::All);
    assert!(PropertyKeys::All.contains("anything"));
}

#[test]
fn legacy_filters_distinguish_metadata_from_properties() {
    let filter = json!([
        "all",
        ["==", "$type", "LineString"],
        ["!in", "$id", 2, 5],
        [">=", "rank", 2],
        ["in", "class", "path", "track"],
        ["!has", "hidden"]
    ]);
    let expr = compile_filter(&filter, None).unwrap();
    assert_eq!(expr.property_keys(), known(&["class", "rank", "hidden"]));
    let mut large = vec![json!("in"), json!("number")];
    large.extend((0..201).map(J::from));
    assert_eq!(compile_filter(&J::Array(large), None).unwrap().property_keys(), known(&["number"]));
}

#[test]
fn layer_keys_include_filter_properties_legacy_functions_and_tokens() {
    let style = json!({"layers": [{
        "id":"label", "type":"symbol", "source":"v", "source-layer":"poi",
        "filter":["==", "class", "city"],
        "layout":{
            "text-field":"{name} / {{名称}} {} {unfinished",
            "icon-image":"poi-{icon}",
            "text-size":{"property":"population","stops":[[{"zoom":5,"value":1},12],[{"zoom":10,"value":5},18]]}
        },
        "paint":{"text-color":["get", "color"], "text-opacity":{"type":"identity","property":"opacity"}}
    }, {"id":"copy","ref":"label","paint":{"text-halo-width":["get","halo"]}}]});
    let (layers, errors) = StyleCompiler::new(&style).compile_with_diagnostics();
    assert!(errors.is_empty(), "{errors:?}");
    let layer = &layers[0];
    assert_eq!(layer.layout("text-field").property_keys(), known(&[]));
    assert_eq!(layer.layout("text-size").property_keys(), known(&["population"]));
    assert_eq!(layer.paint("text-opacity").property_keys(), known(&["opacity"]));
    let keys = layer.property_keys();
    assert_eq!(keys, known(&["name", "名称", "icon", "class", "color", "population", "opacity"]));
    assert_eq!(layers[1].property_keys(), known(&["name", "名称", "icon", "class", "population", "halo"]));

    let mut object = json!({"name":"Tokyo", "名称":"東京", "unrelated":1});
    object.as_object_mut().unwrap().retain(|key, _| keys.contains(key));
    let Value::Object(props) = Value::from_json(&object) else { unreachable!() };
    assert_eq!(
        resolve_tokens(&Properties::Object(props), "{name} / {{名称}} {} {unfinished"),
        "Tokyo / {東京} {} {unfinished"
    );
}

#[test]
fn substitution_follows_the_declaration_and_all_camera_stops() {
    let doc = Document::parse_lenient(json!({"layers":[
        {"type":"symbol","layout":{"text-field":["literal","{not_a_key}"],
            "icon-image":{"type":"categorical","property":"kind","stops":[["a","{also_ignored}"]]}}},
        {"type":"symbol","layout":{"text-field":{"stops":[[0,"{short}"],[8,"{long}"]],"default":"{fallback}"}}},
        {"type":"symbol","layout":{"text-field":["format",["get","label"],{},"{literal}",{}]}}
    ]}));
    assert_eq!(doc.layers()[0].property_keys(), known(&["kind"]));
    assert_eq!(doc.layers()[1].property_keys(), known(&["short", "long", "fallback"]));
    assert_eq!(doc.layers()[2].property_keys(), known(&["label"]));
}

#[test]
fn aggregate_exact_sources_and_intersect_half_open_zoom_ranges() {
    let doc = Document::parse_lenient(json!({"layers":[
        {"type":"line","source":"v","source-layer":"roads","maxzoom":8.5,"filter":["has","low"]},
        {"type":"line","source":"v","source-layer":"roads","minzoom":8.5,"maxzoom":15,"filter":["has","high"]},
        {"type":"line","source":"v","source-layer":"roads","minzoom":15,"filter":["has",["string",["get","dynamic"]]]},
        {"type":"line","source":"other","source-layer":"roads","filter":["has","elsewhere"]},
        {"type":"line","source":"v","source-layer":"water","filter":["has","lake"]},
        {"type":"line","source":"geo","filter":["has","route"]}
    ]}));
    let roads = |zooms| doc.property_keys("v", Some("roads"), zooms);
    assert_eq!(roads(0.0..8.5), known(&["low"]));
    assert_eq!(roads(8.5..15.0), known(&["high"]));
    assert_eq!(roads(8.0..9.0), known(&["low", "high"]));
    assert_eq!(roads(9.0..9.0), known(&[]));
    assert_eq!(roads(14.0..16.0), PropertyKeys::All);
    assert_eq!(doc.property_keys("geo", None, 0.0..20.0), known(&["route"]));
    assert_eq!(PropertyKeys::for_layers(doc.layers()), PropertyKeys::All);
}

#[test]
fn incomplete_compilation_never_produces_a_partial_allowlist() {
    let style = json!({"layers":[
        {"type":"line","paint":{"unknown":["get","more"]}},
        {"type":"line","filter":["==",["get","x"]]},
        {"type":"unknown","layout":{"label":"{key}"}},
        {"type":"line","paint":{"line-width":["get","width"]}}
    ]});
    let doc = Document::parse_lenient(style.clone());
    assert!(doc.layers()[..3].iter().all(|l| l.property_keys() == PropertyKeys::All));
    let spec = json!({"paint_line":{"unknown":{"type":"number","property-type":"data-driven",
        "expression":{"parameters":["zoom","feature"]}}}});
    let layers = StyleCompiler::with_spec(&style, &spec).compile();
    assert_eq!(layers[0].property_keys(), known(&["more"]));
    assert_eq!(layers[2].property_keys(), PropertyKeys::All);
    assert_eq!(layers[3].property_keys(), PropertyKeys::All);
}
