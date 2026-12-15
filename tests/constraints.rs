use ml_style_eval::{
    EvalCtx, Feature, FilterConstraints, Properties, PropertyKeys, Value, compile_filter, style::Document,
};
use serde_json::{Value as J, json};

fn analyze(filter: J) -> FilterConstraints {
    compile_filter(&filter, None).unwrap().filter_constraints(0.0..24.0)
}

fn allowed(c: &FilterConstraints, key: &str) -> Option<Vec<J>> {
    c.property_values(key).map(|v| v.iter().map(Value::to_json).collect())
}

#[test]
fn zoom_boundaries_and_disjoint_ranges() {
    let c = analyze(json!([
        "any",
        ["<", ["zoom"], 4],
        ["all", ["<=", 8, ["zoom"]], ["<=", ["zoom"], 10]],
        ["==", ["zoom"], 15]
    ]));
    assert_eq!(c.zoom_ranges(), &[0.0..4.0, 8.0..10f64.next_up(), 15.0..15f64.next_up()]);
    let c = analyze(json!(["!", ["any", ["<", ["zoom"], 4], ["==", ["zoom"], 5], [">=", ["zoom"], 10]]]));
    assert_eq!(c.zoom_ranges(), &[4.0..5.0, 5f64.next_up()..10.0]);
    assert!(analyze(json!(["all", [">", ["zoom"], 10], ["<=", ["zoom"], 10]])).is_impossible());
}

#[test]
fn values_and_contradictions() {
    let c = analyze(json!([
        "all",
        ["in", ["get", "class"], ["literal", ["a", "b", "a"]]],
        ["any", ["==", "b", ["get", "class"]], ["==", ["get", "class"], "c"]]
    ]));
    assert_eq!(allowed(&c, "class"), Some(vec![json!("b")]));
    let legacy = analyze(json!(["all", ["in", "x", 1, 2, 3], ["==", "x", 2]]));
    assert_eq!(allowed(&legacy, "x"), Some(vec![json!(2.0)]));
    assert!(analyze(json!(["all", ["==", "x", 1], ["==", "x", "1"]])).is_impossible());
    assert!(analyze(json!(["all", ["==", ["get", "x"], true], ["==", ["get", "x"], false]])).is_impossible());
    assert_eq!(allowed(&analyze(json!(["==", ["get", "x"], null])), "x"), Some(vec![J::Null]));
}

#[test]
fn unknown_branches_do_not_exclude_matches() {
    for other in [
        json!(["has", "y"]),
        json!(["==", ["get", ["string", ["get", "key"]]], "v"]),
        json!(["==", ["get", "x"], "v", ["collator", {}]]),
        json!(["==", ["get", "x", ["object", ["get", "object"]]], "v"]),
        json!(["!", ["==", ["get", "x"], "v"]]),
    ] {
        let either = analyze(json!(["any", ["==", ["get", "x"], "a"], other]));
        assert!(either.property_values("x").is_none());
        let both = analyze(json!(["all", ["==", ["get", "x"], "a"], other]));
        assert_eq!(allowed(&both, "x"), Some(vec![json!("a")]));
    }
}

#[test]
fn same_zoom_and_overzoom_have_different_domains() {
    let doc = Document::parse(json!({"layers":[
        {"type":"line","source":"s","minzoom":10,"maxzoom":16,"filter":["all",["<",["zoom"],12],["==",["get","kind"],"road"]]},
        {"type":"line","source":"s","filter":["has","always"]},
        {"type":"line","source":"s","minzoom":18,"filter":[">",["zoom"],30],"paint":{"unknown":1}}
    ]}));
    let layer = &doc.layers[0];
    assert!(layer.filter_constraints(12.0..16.0).is_impossible());
    assert!(!layer.filter.as_ref().unwrap().filter_constraints(9.0..10.0).is_impossible());
    assert!(doc.property_keys("s", None, 12.0..16.0).contains("kind"));
    let keys =
        PropertyKeys::for_layers(doc.layers.iter().filter(|l| !l.filter_constraints(12.0..16.0).is_impossible()));
    assert_eq!(keys, PropertyKeys::Known(["always".to_owned()].into()));
    assert!(!doc.layers[2].filter_constraints(18.0..20.0).is_impossible());
}

#[test]
fn limits_widen_instead_of_truncating() {
    let mut many = vec![json!("any")];
    many.extend((0..100).map(|i| json!(["==", ["zoom"], i as f64 / 10.])));
    let c = analyze(J::Array(many));
    for i in 0..100 {
        assert!(c.zoom_ranges().iter().any(|r| r.contains(&(i as f64 / 10.))));
    }
    let values = (0..500).collect::<Vec<_>>();
    assert!(analyze(json!(["in", ["get", "x"], ["literal", values]])).property_values("x").is_none());
}

#[test]
fn every_successful_evaluation_is_included() {
    let mut atoms = vec![
        json!(["==", ["get", "x"], 1]),
        json!(["==", ["get", "x"], null]),
        json!(["has", "x"]),
        json!(["in", ["get", "x"], ["literal", [1, 2]]]),
        json!(["==", ["get", "x"], "1"]),
    ];
    for op in ["<", ">", "==", "!=", "<=", ">="] {
        atoms.push(json!([op, ["zoom"], 8]));
        atoms.push(json!([op, 8, ["zoom"]]));
    }
    for a in &atoms {
        for b in &atoms {
            for op in ["all", "any"] {
                let pair = json!([op, a, b]);
                for input in [&pair, &json!(["!", pair])] {
                    let filter = compile_filter(input, None).unwrap();
                    let c = filter.filter_constraints(0.0..24.0);
                    for props in [
                        json!({}),
                        json!({"x":null}),
                        json!({"x":1}),
                        json!({"x":"1"}),
                        json!({"x":2}),
                        json!({"x":false}),
                    ] {
                        let Value::Object(obj) = Value::from_json(&props) else { unreachable!() };
                        let feature = Feature { properties: Properties::Object(obj), ..Default::default() };
                        let mut ctx = EvalCtx { feature: Some(&feature), ..Default::default() };
                        for z in [0., 8f64.next_down(), 8., 8f64.next_up(), 23.] {
                            ctx.globals.zoom = z;
                            if matches!(filter.evaluate(&mut ctx), Value::Bool(true)) {
                                assert!(c.zoom_ranges().iter().any(|r| r.contains(&z)), "{input} at {z}");
                                if let Some(values) = c.property_values("x") {
                                    let v = feature.properties.get("x").unwrap_or(&Value::Null);
                                    assert!(values.iter().any(|x| x.strict_eq(v)), "{input} on {props}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
