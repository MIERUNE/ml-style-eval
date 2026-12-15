use ml_style_eval::{
    EvalCtx, Feature, LegacyFunction, Properties, Value, compile_filter, create_property_expression,
    style::{DiagnosticCode, Severity, migrate},
};
use serde_json::{Value as J, json};

fn feature(properties: J) -> Feature {
    let Value::Object(props) = Value::from_json(&properties) else { unreachable!() };
    Feature { properties: Properties::Object(props), ..Default::default() }
}

#[test]
fn functions_keep_zoom_values_and_missing_property_defaults() {
    let spec = json!({"type":"number","default":1,"property-type":"data-driven","expression":{"interpolated":true,"parameters":["zoom","feature"]}});
    for function in [
        json!({"base":1.5,"stops":[[1,0],[8,6],[14,12]]}),
        json!({"type":"interval","stops":[[2,7],[9,4]]}),
        json!({"type":"identity","property":"k"}),
        json!({"type":"categorical","property":"k","stops":[["road",4],["water",3]],"default":2}),
        json!({"type":"categorical","property":"k","stops":[[true,4],[false,3]]}),
        json!({"property":"k","stops":[[0,3],[5,7]]}),
    ] {
        let mut style =
            json!({"layers":[{"id":"child","ref":"base","paint":{"line-width":function}},{"id":"base","type":"line"}]});
        let report = migrate(&mut style);
        assert_eq!(report.converted_functions, 1, "{report:?}");
        let old = LegacyFunction::new(&function, &spec).unwrap();
        let new = create_property_expression(&style["layers"][0]["paint"]["line-width"], &spec, None).unwrap();
        for props in [json!({}), json!({"k":"road"}), json!({"k":2}), json!({"k":true}), json!({"k":null})] {
            let f = feature(props);
            let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
            for z in [0., 2., 5.5, 9., 16.] {
                ctx.globals.zoom = z;
                assert_eq!(old.evaluate(z, Some(&f)).to_json(), new.evaluate(&mut ctx).to_json(), "{style}");
            }
        }
        assert_eq!(migrate(&mut style), Default::default());
    }
}

#[test]
fn filter_groups_preserve_missing_mistyped_and_metadata_inputs() {
    for filter in [
        json!(["any", [">", "k", 1], ["==", "$type", "Point"]]),
        json!(["none", ["in", "k", "road", "water"], ["has", "$id"]]),
        json!(["all", ["!in", "k", 0, 2], ["!=", "$id", 7], ["!has", "x"]]),
        json!(["none", ["<", "k", "z"]]),
        json!(["==", "k", 2]),
    ] {
        let mut style = json!({"layers":[{"filter":filter}]});
        let report = migrate(&mut style);
        assert_eq!(report.converted_filters, 1, "{report:?}");
        assert!(!style.to_string().contains("filter-"));
        let old = compile_filter(&filter, None).unwrap();
        let new = compile_filter(&style["layers"][0]["filter"], None).unwrap();
        for props in
            [json!({}), json!({"k":2}), json!({"k":null}), json!({"k":"road"}), json!({"k":{}}), json!({"k":[]})]
        {
            let mut f = feature(props);
            for id in [None, Some(Value::Number(7.))] {
                f.geom_type = Some(if id.is_some() { "Point" } else { "Polygon" });
                f.id = id;
                let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
                assert_eq!(
                    old.evaluate(&mut ctx).to_json(),
                    new.evaluate_without_error_handling(&mut ctx).unwrap().to_json(),
                    "{style}"
                );
            }
        }
        assert_eq!(migrate(&mut style), Default::default());
    }
}

#[test]
fn only_symbol_templates_are_expanded() {
    let mut style = json!({"metadata":{"text-field":"{name}"},"layers":[{"type":"symbol","layout":{
        "text-field":"駅 {name}","icon-image":"{icon}","text-font":["{name}"]},"filter":["==",["get","kind"],"x"]}]});
    let report = migrate(&mut style);
    assert_eq!(report.converted_tokens, 2, "{report:?}");
    let layout = &style["layers"][0]["layout"];
    assert_eq!(layout["text-field"], json!(["concat", "駅 ", ["get", "name"]]));
    assert_eq!(layout["icon-image"], json!(["to-string", ["get", "icon"]]));
    assert_eq!(layout["text-font"], json!(["{name}"]));
    assert_eq!(style["metadata"]["text-field"], "{name}");
    assert_eq!(report.converted_filters, 0);
    assert_eq!(migrate(&mut style), Default::default());
}

#[test]
fn unsafe_declarations_are_reported_and_preserved() {
    for f in [
        json!({"stops":[[14,10],[14.0,12],[20,14]]}),
        json!({"stops":[[14,10],[12,4]]}),
        json!({"stops":[[1]]}),
        json!({"type":"categorical","property":"k","stops":[["a",1],["b",2],["a",3]]}),
        json!({"property":"k","base":2,"stops":[[{"zoom":3,"value":1},5]]}),
    ] {
        let mut style = json!({"layers":[{"type":"line","paint":{"line-width":f},"filter":["none",false]}]});
        let before = style.clone();
        let report = migrate(&mut style);
        assert_eq!(style, before);
        assert_eq!(report.skipped.len(), 2);
        assert_eq!(report.skipped[0].path, "layers[0].filter");
        assert_eq!(report.skipped[1].path, r#"layers[0].paint["line-width"]"#);
        assert!(report.skipped.iter().all(|d| d.severity == Severity::Warning
            && d.code == DiagnosticCode::MigrationSkipped
            && !d.message.is_empty()));
    }
}
