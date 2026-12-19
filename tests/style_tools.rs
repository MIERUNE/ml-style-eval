use ml_style_vm::{
    analysis::ExecutionPath,
    analysis::PropertyKeys,
    compile_expression,
    style::{self, DiagnosticCode as C, OptimizationOptions, Severity, Style},
};
use serde_json::{Value as J, json};
fn document(layers: J) -> J {
    json!({"version":8,"sources":{"map":{"type":"vector","url":"tiles.json"}},"layers":layers})
}

#[test]
fn structure_and_compiler_errors_point_to_original_layers() {
    let input = document(json!([
        {"id":"a"},
        {"id":"a","type":"line","source":"missing","minzoom":12,"maxzoom":25,
         "paint":{"line-width":["+",1,"bad"],"line-opacity":1.1}},
        {"id":"b","type":"raster","source":"map","source-layer":"water"},
        {"id":"c","ref":"missing"}
    ]));
    let issues = style::validate(&input);
    for (code, path) in [
        (C::Compilation, "layers[0].type"),
        (C::DuplicateLayer, "layers[1].id"),
        (C::UnknownSource, "layers[1].source"),
        (C::ZoomRange, "layers[1].maxzoom"),
        (C::Compilation, "layers[1].paint[\"line-width\"][2]"),
        (C::PropertyRange, "layers[1].paint[\"line-opacity\"]"),
        (C::SourceType, "layers[2].source"),
        (C::InvalidReference, "layers[3].ref"),
    ] {
        assert!(
            issues.iter().any(|d| d.code == code && d.path == path && d.severity == Severity::Error),
            "{path} {issues:?}"
        );
    }
}

#[test]
fn malformed_documents_and_declarations_are_diagnosed() {
    for input in [
        json!(null),
        json!({}),
        json!({"version":7,"sources":[],"layers":false}),
        document(json!([17])),
        document(json!([{"type":"line","id":"x","source":"map","paint":4}])),
        json!({"version":8,"sources":{"x":{"type":"image","url":"a"}},"layers":[]}),
    ] {
        assert!(style::validate(&input).iter().any(|d| d.severity == Severity::Error), "{input}");
    }
}

#[test]
fn image_sources_may_omit_the_url_but_not_mistype_it() {
    let errors = |source: serde_json::Value| {
        let input = json!({"version": 8, "sources": {"x": source}, "layers": []});
        style::validate(&input).iter().filter(|d| d.severity == Severity::Error).count()
    };
    let corners = json!([[0, 1], [1, 1], [1, 0], [0, 0]]);
    assert_eq!(errors(json!({"type": "image", "coordinates": corners})), 0);
    assert_eq!(errors(json!({"type": "image", "url": "a.png", "coordinates": corners})), 0);
    assert_eq!(errors(json!({"type": "image", "url": 7, "coordinates": corners})), 1);
    assert_eq!(errors(json!({"type": "image", "url": null, "coordinates": corners})), 1);
}

#[test]
fn valid_references_and_terrain_are_not_unused() {
    let mut input = document(json!([
        {"id":"ref","ref":"a","paint":{"line-width":0}},
        {"id":"a","type":"line","source":"map","source-layer":"roads"}
    ]));
    input["sources"]["dem"] = json!({"type":"raster-dem","tiles":["test"]});
    input["terrain"] = json!({"source":"dem"});
    assert_eq!(style::lint(&input), vec![]);
}

#[test]
fn lint_distinguishes_warnings_and_compilation_errors() {
    let mut input = document(json!([
        {"id":"a","type":"line","source":"map","source-layer":"roads",
         "filter":["all",["==","field","x"],["!has","field"]],
         "paint":{"line-color":"red","line-pattern":"image","line-width":{"stops":[[0,1],[1,2]]}}},
        {"id":"b","type":"line","source":"map","source-layer":"roads","filter":["==",["literal",1],1]}
    ]));
    input["sources"]["unused"] = json!({"type":"geojson","data":"map.geojson"});
    let issues = style::lint(&input);
    for code in [C::ImpossibleFilter, C::UnusedSource, C::Requires, C::LegacyFunction, C::RedundantFilter] {
        assert!(issues.iter().any(|d| d.code == code && d.severity == Severity::Warning), "{code:?} {issues:?}");
    }
    assert!(!style::validate(&input).iter().any(|d| d.code == C::ImpossibleFilter));
}

#[test]
fn requirements_union_filters_and_widen_unbounded_inputs() {
    let input = document(json!([
        {"id":"x","type":"line","source":"map","source-layer":"ways","filter":["==","class","rail"]},
        {"id":"y","type":"line","source":"map","source-layer":"ways","filter":["==","class","road"],"paint":{"line-width":["get","width"]}},
        {"id":"z","type":"line","source":"map","source-layer":"ways","minzoom":12,"paint":{"line-width":["get",["get","key"]]}},
        {"id":"none","type":"line","source":"map","source-layer":"other","filter":["all",["==","k",1],["==","k",2]]}
    ]));
    let doc = Style::parse_lenient(input);
    let groups = doc.requirements(0.0..12.);
    assert_eq!(groups.len(), 1);
    let group = groups.values().next().unwrap();
    assert_eq!(group.layers, ["x", "y"]);
    assert_eq!(group.properties, PropertyKeys::Known(["class".into(), "width".into()].into()));
    assert_eq!(group.constraints.property_values("class").unwrap().len(), 2);
    let groups = doc.requirements(12.0..13.);
    let group = groups.values().next().unwrap();
    assert_eq!(group.properties, PropertyKeys::All);
    assert!(group.constraints.property_values("class").is_none());
    assert!(doc.requirements(1.0..1.).is_empty());
}

#[test]
fn nonadjacent_match_labels_require_opt_in_and_preserve_fallback() {
    let mut input = document(json!([{"id":"a","type":"line","source":"map","source-layer":"roads",
        "paint":{"line-width":["match",["get","kind"],"a",1,"b",2,["c","d"],1,3],"line-opacity":["+",0.2,0.3]}}]));
    let options = OptimizationOptions::default().with_reorder_labels(true);
    let mut original = input.clone();
    assert_eq!(style::optimize(&mut original), 1);
    let report = style::optimize_with_options(&mut input, &options);
    assert_eq!((report.changed, report.constants_folded, report.matches_compacted), (2, 1, 1));
    assert_eq!(
        input["layers"][0]["paint"]["line-width"],
        json!(["match", ["get", "kind"], ["a", "c", "d"], 1, "b", 2, 3])
    );
    assert_eq!(style::optimize_with_options(&mut input, &options).changed, 0);
}

#[test]
fn explain_reports_compiled_plan_and_reads() {
    let expr = compile_expression(&json!(["+", ["get", "n"], 1]), &json!({"type":"number"}), None).unwrap();
    let plan = expr.explain();
    assert_eq!(plan.result_type, "number");
    assert!(plan.properties.contains("n"));
    assert_eq!(plan.execution, ExecutionPath::Compiled, "{plan:?}");
}

#[test]
fn simplify_only_selected_literal_cases_and_leave_errors_intact() {
    let mut style = document(json!([{"id":"a","type":"line","source":"map","source-layer":"roads",
        "paint":{
            "line-width":["case",false,["get","n"],2],
            "line-opacity":["case",["has","n"],0,1],
            "line-gap-width":["case",true,1,["bogus"]]
        }
    }]));
    let before = style.clone();
    let opts = OptimizationOptions::default().with_simplify_cases(true).with_fold_constants(false);
    assert_eq!(style::optimize_with_options(&mut style, &opts).constants_folded, 1);
    let paint = &style["layers"][0]["paint"];
    assert_eq!(paint["line-width"], json!(["literal", 2.0]));
    for name in ["line-opacity", "line-gap-width"] {
        assert_eq!(paint[name], before["layers"][0]["paint"][name]);
    }
}

#[test]
fn filter_specialization_is_local_to_each_layer_and_opt_in() {
    let width = json!(["match", ["get", "class"], ["primary", "secondary"], 5, "path", 1, 0]);
    let mut style = document(json!([
        {"id":"main","type":"line","filter":["==",["get","class"],"primary"],"paint":{"line-width":width}},
        {"id":"trail","type":"line","filter":["==","class","path"],"paint":{"line-width":width}},
        {"id":"other","ref":"main","paint":{"line-width":["+",width,2]}},
        {"id":"all","type":"line","paint":{"line-width":width}}
    ]));
    let original = style.clone();
    assert_eq!(style::optimize(&mut style), 0);
    assert_eq!(style, original);
    let opts = OptimizationOptions::default().with_prune_by_filter(true);
    let report = style::optimize_with_options(&mut style, &opts);
    assert_eq!((report.changed, report.matches_pruned), (3, 3));
    let layers = &style["layers"];
    assert_eq!(layers[0]["paint"]["line-width"], json!(["literal", 5]));
    assert_eq!(layers[1]["paint"]["line-width"], json!(["literal", 1]));
    assert_eq!(layers[2]["paint"]["line-width"], json!(["literal", 7.0]));
    assert_eq!(layers[3], original["layers"][3]);
    assert_eq!(style::optimize_with_options(&mut style, &opts).changed, 0);
}

#[test]
fn filter_specialization_prunes_nested_labels_and_keeps_fallback() {
    let width = json!(["match", ["get", "rank"], [1, 2, 3], 4, 5, 7, 8]);
    let mut style = document(json!([{
        "id":"line","type":"line","filter":[">",["get","rank"],2],
        "paint":{"line-width":["interpolate",["linear"],["zoom"],2,width,10,["*",2,width]]}
    }]));
    let opts = OptimizationOptions::default().with_prune_by_filter(true);
    let report = style::optimize_with_options(&mut style, &opts);
    assert_eq!((report.changed, report.matches_pruned), (1, 2));
    let expected = json!(["match", ["get", "rank"], [3], 4, 5, 7, 8]);
    assert_eq!(
        style["layers"][0]["paint"]["line-width"],
        json!(["interpolate", ["linear"], ["zoom"], 2, expected, 10, ["*", 2, expected]])
    );
    assert_eq!(style::optimize_with_options(&mut style, &opts).changed, 0);
}

#[test]
fn filter_specialization_skips_invalid_ambiguous_and_literal_inputs() {
    let width = json!(["match", ["get", "k"], "a", 1, "b", 2, 0]);
    let mut style = document(json!([
        {"type":"line","filter":["==",["get","k"]],"paint":{"line-width":width}},
        {"type":"line","filter":["==","k","a"],"paint":{"line-width":["match",["get","k"],"b",2,"b",3,0]}},
        {"type":"line","filter":["==","k","a"],"paint":{"line-width":["match",["get","k"],"b",["get","x"],0]}},
        {"type":"line","filter":["==","k","a"],"paint":{"line-width":["match",["get","k",["literal",{"k":"b"}]],"a",1,"b",2,0]}},
        {"type":"line","filter":["==","k","a"],"paint":{"line-width":["length",["literal",width]]}},
        {"type":"line","minzoom":8,"filter":["any",["<",["zoom"],8],["==",["get","k"],"a"]],"paint":{"line-width":width}}
    ]));
    let original = style.clone();
    let opts = OptimizationOptions::default().with_prune_by_filter(true).with_fold_constants(false);
    assert_eq!(style::optimize_with_options(&mut style, &opts).changed, 0);
    assert_eq!(style, original);
}

#[test]
fn overzoom_keeps_tile_filter_inputs_in_visible_layers() {
    let mut input = document(json!([
        {"id":"over","type":"line","source":"map","source-layer":"roads","minzoom":16,"maxzoom":18,
         "filter":["all",["<",["zoom"],15],["==",["get","class"],"road"]],
         "paint":{"line-width":["get","width"]}},
        {"id":"hidden","type":"line","source":"map","source-layer":"roads","maxzoom":16},
        {"id":"higher","type":"line","source":"map","source-layer":"roads","minzoom":17,
         "filter":[">=",["zoom"],15]}
    ]));
    input["sources"]["map"]["maxzoom"] = json!(14);
    assert!(!style::lint(&input).iter().any(|d| d.code == C::ImpossibleFilter));
    let doc = Style::parse_lenient(input);
    let tile = 14.0..14.0f64.next_up();
    assert!(doc.requirements(16.0..17.0).is_empty());
    let groups = doc.requirements_with_filter_zooms(16.0..18.0, tile.clone());
    let group = groups.values().next().unwrap();
    assert_eq!(group.layers, ["over"]);
    assert_eq!(group.constraints.zoom_ranges(), std::slice::from_ref(&tile));
    assert_eq!(group.properties, PropertyKeys::Known(["width".into(), "class".into()].into()));
    assert_eq!(group.properties, doc.filtered_property_keys("map", Some("roads"), 16.0..18.0, Some(tile.clone())));
    assert!(doc.requirements_with_filter_zooms(18.0..20.0, tile).is_empty());
    assert!(doc.requirements_with_filter_zooms(16.0..18.0, 14.0..14.0).is_empty());
    assert!(doc.requirements_with_filter_zooms(17.0..17.0, 14.0..16.0).is_empty());
    let both = doc.requirements_with_filter_zooms(16.0..18.0, 14.0..16.0);
    assert_eq!(both.values().next().unwrap().layers, ["over", "higher"]);
}

#[cfg(feature = "internal-testing")]
#[test]
fn public_execution_paths_group_internal_backends() {
    use ml_style_vm::internal_testing::{Backend, VM_ENABLED, backend};

    let compile = |input: J, ty: &str| compile_expression(&input, &json!({"type":ty}), None).unwrap();
    let literal = compile(json!(2), "number");
    let label = compile(json!(["concat", ["get", "prefix"], "!", ["get", "name"]]), "formatted");
    let ast = compile(json!(["length", ["string", ["get", "x"]]]), "number");
    let arithmetic = json!(["+", ["get", "n"], 1]);
    let vm = compile(arithmetic.clone(), "number");
    let enabled = VM_ENABLED.replace(false);
    let ir = compile(arithmetic, "number");
    VM_ENABLED.set(enabled);

    assert_eq!(backend(&literal), Backend::Literal);
    assert_eq!(backend(&ast), Backend::Ast);
    assert_eq!(backend(&label), Backend::Label);
    assert_eq!(backend(&ir), Backend::Ir);
    assert!(matches!(backend(&vm), Backend::Vm { instructions } if instructions > 0));
    assert_eq!(literal.explain().execution, ExecutionPath::Constant);
    assert_eq!(ast.explain().execution, ExecutionPath::Interpreted);
    for expr in [label, ir, vm] {
        assert_eq!(expr.explain().execution, ExecutionPath::Compiled);
    }
}

#[test]
fn requirements_preserve_promoted_ids_by_source_layer() {
    let doc = Style::parse(json!({"version":8,"sources":{
        "v":{"type":"vector","url":"v.json","promoteId":{"roads":"rid","water":"wid"}},
        "g":{"type":"geojson","data":"g.json","promoteId":"fid"}
    },"layers":[
        {"id":"r","type":"line","source":"v","source-layer":"roads","filter":["==",["id"],42],
         "paint":{"line-width":["get","width"]}},
        {"id":"p","type":"fill","source":"v","source-layer":"parks"},
        {"id":"c","type":"circle","source":"g"}
    ]}))
    .unwrap();
    let groups = doc.requirements(0.0..15.);
    assert_eq!(groups.len(), 3);
    assert_eq!(
        groups[&("v".into(), Some("roads".into()))].properties,
        PropertyKeys::Known(["rid".into(), "width".into()].into())
    );
    assert_eq!(groups[&("v".into(), Some("parks".into()))].properties, PropertyKeys::Known(Default::default()));
    assert_eq!(groups[&("g".into(), None)].properties, PropertyKeys::Known(["fid".into()].into()));
    assert_eq!(doc.property_keys("v", Some("roads"), 0.0..15.), PropertyKeys::Known(["width".into()].into()));
}

#[test]
fn paint_rewrites_respect_property_limits() {
    let mut doc = document(json!([{"id":"a","type":"line","source":"map","source-layer":"roads",
        "paint":{
            "line-width":["case",true,-1,["get","w"]],
            "line-opacity":["+",1,1],
            "line-gap-width":["case",true,0,["get","w"]]
        }
    }]));
    let before = doc.clone();
    let opts = OptimizationOptions::default().with_simplify_cases(true);
    let report = style::optimize_with_options(&mut doc, &opts);
    assert_eq!((report.changed, report.constants_folded), (1, 1));
    for key in ["line-width", "line-opacity"] {
        assert_eq!(doc["layers"][0]["paint"][key], before["layers"][0]["paint"][key]);
    }
    assert_eq!(doc["layers"][0]["paint"]["line-gap-width"], json!(["literal", 0.0]));
    assert_eq!(style::lint(&doc), style::lint(&before));
    assert_eq!(style::optimize_with_options(&mut doc, &opts).changed, 0);
}
