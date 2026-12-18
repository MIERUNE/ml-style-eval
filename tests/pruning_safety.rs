use ml_style_vm::style::{OptimizationOptions, Style, optimize_with_options, validate};
use serde_json::{Value, json};

fn line(filter: Value, paint: Value) -> Value {
    json!({"version":8,"sources":{"s":{"type":"geojson","data":"roads.json"}},"layers":[
        {"id":"roads","source":"s","type":"line","filter":filter,"paint":paint}
    ]})
}

fn assert_preserved(mut style: Value) {
    let before = style.clone();
    let options = OptimizationOptions::default().with_prune_by_filter(true);
    let report = optimize_with_options(&mut style, &options);
    assert_eq!(style, before);
    assert_eq!((report.changed, report.matches_pruned, report.constants_folded), (0, 0, 0));
}

#[test]
fn dropped_filters_cannot_restrict_paint_or_inherited_paint_inputs() {
    for input in ["pitch", "bearing", "distance-from-camera"] {
        let filter = json!(["all", ["==", ["get", "x"], "b"], [">", [input], 1]]);
        let paint = json!({"line-width":["match",["get","x"],"a",1,2]});
        let mut style = line(filter, paint.clone());
        style["layers"].as_array_mut().unwrap().push(json!({"id":"copy","ref":"roads","paint":paint}));
        let doc = Style::parse_lenient(style.clone());
        assert_eq!(doc.layers().len(), 2);
        assert!(doc.layers().iter().all(|layer| layer.filter().is_none()));
        assert_preserved(style);
    }
}

#[test]
fn specialization_cannot_turn_runtime_errors_into_compile_errors() {
    let style =
        line(json!(["==", ["get", "x"], "b"]), json!({"line-width":["to-number",["match",["get","x"],"a","1","bad"]]}));
    assert!(validate(&style).is_empty());
    assert_preserved(style);
}

#[test]
fn specialization_checks_literal_limits_after_folding_parents() {
    let style = line(
        json!(["==", ["get", "x"], "b"]),
        json!({
            "line-width":["match",["get","x"],"a",1,-1],
            "line-opacity":["+",1,["match",["get","x"],"a",0,1]]
        }),
    );
    assert!(validate(&style).is_empty());
    assert_preserved(style);
}
