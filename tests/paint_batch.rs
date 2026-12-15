use ml_style_eval::{
    Feature, LineProgram, PropValue, Properties, TagTable, Value, create_expression,
    style::{Document, Paint},
};
use serde_json::{Value as Json, json};
use std::sync::Arc;

fn line(paint: Json) -> Document {
    Document::parse(json!({"version":8,"layers":[{"id":"a","type":"line","paint":paint}]}))
}

fn tagged(table: &Arc<TagTable>, start: u32, end: u32) -> Feature {
    Feature {
        properties: Properties::Tags(table.clone(), start, end),
        geom_type: Some("LineString"),
        ..Feature::default()
    }
}

#[test]
fn scans_handle_interleaved_dictionaries_missing_null_type_errors_and_duplicate_tags() {
    let doc = line(json!({
        "line-width": ["case", ["has","w"], ["number",["get","w"]], 9],
        "line-color": ["match", ["get","class"], "road", "red", "blue"],
        "line-opacity": ["interpolate", ["linear"], ["zoom"], 1, 0, 3, 1]
    }));
    let plan = LineProgram::build(&doc.layers[0]).unwrap();
    let table = |n| {
        Arc::new(TagTable {
            keys: vec!["w".into(), "class".into()],
            values: vec![Value::Number(n), Value::str("road"), Value::Null, Value::str("wrong"), Value::Number(-0.)],
            tags: vec![0, 0, 1, 1, 0, 2, 0, 3, 0, 0, 0, 4, 0, 0, 0, 9, 1, 1, 0, 0],
        })
    };
    let a = table(2.);
    let b = table(5.);
    let mut first = plan.batch(1.5);
    let mut second = plan.batch(2.5);
    for t in [&a, &a, &b, &a] {
        for (start, end) in [(0, 4), (2, 4), (4, 6), (6, 8), (8, 12), (12, 16), (16, 20), (0, 4)] {
            let f = tagged(t, start, end);
            for (scan, z) in [(&mut first, 1.5), (&mut second, 2.5)] {
                let actual = scan.eval(&f);
                let expected = plan.eval(&f, z);
                match (actual, expected) {
                    (None, None) => assert!(matches!(start, 4 | 6)),
                    (Some(v), Some(w)) => {
                        assert_eq!(v.width.to_bits(), w.width.to_bits());
                        assert_eq!(v.opacity, w.opacity);
                        assert!(std::ptr::eq(v.color, w.color));
                    }
                    _ => panic!("batch disagrees at {start}"),
                }
            }
        }
    }
    assert_eq!(Arc::strong_count(&a), 1);
    assert_eq!(Arc::strong_count(&b), 1);
}

#[test]
fn geometry_type_and_object_inputs_are_not_identified_by_tags() {
    let doc = line(json!({"line-width":["case",["==",["geometry-type"],"LineString"],2,5]}));
    let plan = LineProgram::build(&doc.layers[0]).unwrap();
    let table = Arc::new(TagTable::default());
    let mut f = tagged(&table, 0, 0);
    let mut batch = plan.batch(4.);
    assert_eq!(batch.eval(&f).unwrap().width, 2.);
    f.geom_type = Some("Polygon");
    assert_eq!(batch.eval(&f).unwrap().width, 5.);
    f.properties = Properties::default();
    assert_eq!(batch.eval(&f).unwrap().width, 5.);
}

#[test]
fn specialized_lines_keep_stops_remainders_and_zoom_guards() {
    let doc = line(json!({
        "line-width":["interpolate",["exponential",2],["zoom"],0,1,2,["number",["get","w"]],4,8],
        "line-opacity":["step",["zoom"],0,1,["case",["==",["%",["get","elevation"],50],0],1,0.5]]
    }));
    let layer = &doc.layers[0];
    assert!(LineProgram::build_at_zoom(layer, f64::NAN).is_none());
    let table = Arc::new(TagTable {
        keys: vec!["w".into(), "elevation".into()],
        values: vec![Value::Number(7.), Value::Number(-50.), Value::Number(1.5)],
        tags: vec![0, 0, 1, 1, 0, 0, 1, 2],
    });
    for z in [-0., 0., 1., 2., 2.25, 4., 7.] {
        let p = LineProgram::build_at_zoom(layer, z).unwrap();
        let mut batch = p.batch(z);
        for start in [0, 4, 0] {
            let f = tagged(&table, start, start + 4);
            assert!(p.eval(&f, z.next_up()).is_none());
            assert!(p.batch(z.next_up()).eval(&f).is_none());
            let actual = batch.eval(&f).unwrap();
            let reference = |k| layer.paint(k).eval(z, Some(&f), None, &doc.global_state).as_f64().unwrap();
            assert_eq!(actual.width.to_bits(), reference(Paint::LineWidth).to_bits());
            assert_eq!(actual.opacity, reference(Paint::LineOpacity));
        }
    }
}

fn object(v: Json) -> Arc<ml_style_eval::Object> {
    let Value::Object(o) = Value::from_json(&v) else { unreachable!() };
    o
}

#[test]
fn number_evaluator_preserves_defaults_zoom_signed_zero_and_other_inputs() {
    for input in [
        json!(["get", "v"]),
        json!(["interpolate", ["linear"], ["zoom"], 1, 0, 3, ["number", ["get", "v"]]]),
        json!(["step", ["zoom"], ["number", ["get", "v"]], 2, ["+", ["get", "other"], ["get", "v"]]]),
        json!(["*", ["get", "v"], ["number", ["global-state", "scale"]]]),
        json!(["+", ["get", "v"], ["get", "other"]]),
        json!(["+", ["get", "v"], ["number", ["id"]]]),
        json!(["/", 1, ["get", "v"]]),
        json!(["get","v",["literal",{"v":42}]]),
    ] {
        let e = create_expression(&input, &json!({"type":"number","default":13}), None).unwrap();
        let p = PropValue::Expr(Arc::new(e));
        let mut scan = p.number_evaluator();
        let mut fixed = p.number_evaluator_at_zoom(2.5);
        for (i, v) in
            [json!(0.), json!(-0.), json!(3), json!(3), json!("3"), json!(null), json!(3)].into_iter().enumerate()
        {
            let f = Feature {
                properties: Properties::Object(object(json!({"v":v,"other":i}))),
                id: Some(Value::Number(i as f64)),
                ..Default::default()
            };
            let state = object(json!({"scale":i}));
            for z in [1., 2.5, 4., 2.5] {
                let actual = scan.eval(z, &f, None, &state);
                let reference = p.eval(z, Some(&f), None, &state).as_f64();
                assert_eq!(actual.map(f64::to_bits), reference.map(f64::to_bits), "{input} {i} {z}");
                let specialized = fixed.eval(z, &f, None, &state);
                assert_eq!(specialized.map(f64::to_bits), reference.map(f64::to_bits), "{input} {i} {z}");
            }
        }
    }
}

#[test]
fn numeric_cache_survives_growth_evictions_and_revisited_zooms() {
    let expr =
        create_expression(&json!(["*", ["zoom"], ["number", ["get", "v"]]]), &json!({"type":"number"}), None).unwrap();
    let p = PropValue::Expr(Arc::new(expr));
    let mut scan = p.number_evaluator();
    let state = object(json!({}));
    for zoom in [14.5, 16.25, 14.5] {
        for n in (0..512).map(f64::from).chain([0., -0., 100., 0.]) {
            let f = Feature { properties: Properties::Object(object(json!({"v":n}))), ..Feature::default() };
            let actual = scan.eval(zoom, &f, None, &state).unwrap();
            assert_eq!(actual.to_bits(), (zoom * n).to_bits());
        }
    }
}

#[test]
fn numeric_zoom_intervals_preserve_bindings_boundaries_and_errors() {
    for input in [
        json!([
            "let",
            "a",
            ["match", ["get", "v"], 1, 7, 2, 11, 3],
            [
                "let",
                "b",
                ["*", 2, ["var", "a"]],
                [
                    "interpolate",
                    ["exponential", 1.3],
                    ["zoom"],
                    0,
                    ["var", "a"],
                    4,
                    ["var", "b"],
                    10,
                    ["-", 0, ["var", "a"]]
                ]
            ]
        ]),
        json!([
            "interpolate",
            ["linear"],
            ["zoom"],
            0,
            1,
            4,
            ["number", ["get", "v"]],
            10,
            ["number", ["get", "absent"]]
        ]),
        json!(["interpolate", ["linear"], ["zoom"], 0, ["/", 1, ["get", "v"]], 4, 0, 10, 1]),
    ] {
        let p =
            PropValue::Expr(Arc::new(create_expression(&input, &json!({"type":"number","default":13}), None).unwrap()));
        let mut scan = p.number_evaluator();
        let state = object(json!({}));
        for z in [0., 0.1, 1.5, 3.999, 4., 4.25, 9.9, 10., 11., 3., f64::NAN] {
            for v in [1., 2., 0., -0., 3., 4., 5., 6., 7., 8., 9., 1.] {
                let f = Feature { properties: Properties::Object(object(json!({"v":v}))), ..Feature::default() };
                let expected = p.eval(z, Some(&f), None, &state).as_f64();
                assert_eq!(
                    scan.eval(z, &f, None, &state).map(f64::to_bits),
                    expected.map(f64::to_bits),
                    "{input} at {z}, {v}"
                );
            }
        }
    }
}

#[test]
fn additional_zoom_reads_prevent_endpoint_reuse() {
    for input in [
        json!([
            "let",
            "z",
            ["zoom"],
            ["interpolate", ["linear"], ["zoom"], 0, ["var", "z"], 10, ["number", ["get", "v"]]]
        ]),
        json!(["interpolate", ["linear"], ["zoom"], 0, ["number", ["get", "v"]], 10, ["zoom"]]),
    ] {
        let p = PropValue::Expr(Arc::new(create_expression(&input, &json!({"type":"number"}), None).unwrap()));
        let mut scan = p.number_evaluator();
        let state = object(json!({}));
        let f = Feature { properties: Properties::Object(object(json!({"v":7}))), ..Default::default() };
        for z in [1., 2., 5., 2.] {
            let expected = p.eval(z, Some(&f), None, &state).as_f64().unwrap();
            assert_eq!(scan.eval(z, &f, None, &state).unwrap().to_bits(), expected.to_bits());
        }
    }
}
