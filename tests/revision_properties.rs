//! Shrink failures involving a cache invalidation to the edits needed to reproduce them.
use ml_style_vm::{
    EvalContext, Feature, Properties, Value,
    style::{Paint, Style, StyleCompiler, optimize},
};
use proptest::prelude::*;
use serde_json::{Value as J, json};

#[derive(Debug, Clone)]
enum Edit {
    Default(u8),
    Width(u8),
    Filter(u8),
    Visible(bool),
    Swap,
    ToggleLayer,
    Unchanged,
}

fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        (0..4u8).prop_map(Edit::Default),
        (0..4u8).prop_map(Edit::Width),
        (0..4u8).prop_map(Edit::Filter),
        any::<bool>().prop_map(Edit::Visible),
        Just(Edit::Swap),
        Just(Edit::ToggleLayer),
        Just(Edit::Unchanged),
    ]
}

fn layer(id: &str) -> J {
    json!({"id":id,"source":"s","type":"line",
           "filter":["==",["get","x"],["global-state","n"]],
           "paint":{"line-width":["+",["number",["global-state","n"]],["number",["get","x"]]]}})
}

fn apply(style: &mut J, edit: &Edit) {
    let layers = style["layers"].as_array_mut().unwrap();
    match edit {
        Edit::Default(n) => style["state"]["n"]["default"] = json!(n),
        Edit::Width(n) => layers[0]["paint"]["line-width"] = json!(["step", ["zoom"], ["+", n, 1], 8, n]),
        Edit::Filter(n) => layers[0]["filter"] = json!(["==", ["get", "x"], n]),
        Edit::Visible(v) => layers[0]["layout"]["visibility"] = json!(if *v { "visible" } else { "none" }),
        Edit::Swap => layers.swap(0, 1),
        Edit::ToggleLayer if layers.len() == 2 => layers.push(layer("extra")),
        Edit::ToggleLayer => {
            layers.pop();
        }
        Edit::Unchanged => {}
    }
}

fn observations(doc: &Style, features: &[Feature]) -> Vec<(String, bool, bool, u64)> {
    let mut out = Vec::new();
    for l in doc.layers() {
        for zoom in [7.5, 8.] {
            for f in features {
                let ctx = EvalContext::at_zoom(zoom).with_feature(f);
                out.push((
                    l.id().to_owned(),
                    l.is_hidden(&ctx),
                    l.filter().unwrap().evaluate(&ctx).is_truthy(),
                    l.paint(Paint::LineWidth).evaluate(&ctx).as_f64().unwrap().to_bits(),
                ));
            }
        }
    }
    out
}

#[cfg(feature = "archive")]
fn restored(style: &Style) -> Style {
    use ml_style_vm::archive::{Archive, ArchiveBuilder};
    let mut builder = ArchiveBuilder::default();
    builder.document(style).unwrap();
    let bytes = builder.finish().to_bytes().unwrap();
    Archive::from_bytes(&bytes).unwrap().restore().unwrap().document.unwrap()
}

proptest! {
    #[test]
    fn revisions_match_fresh_compilation(edits in prop::collection::vec(edit(),1..10)) {
        check(&edits)?;
    }
}

fn check(edits: &[Edit]) -> Result<(), TestCaseError> {
    let features: Vec<_> = (0..4)
        .map(|x| {
            let Value::Object(props) = Value::from_json(&json!({"x":x})) else { unreachable!() };
            Feature::new(Properties::Object(props))
        })
        .collect();
    let mut style = json!({"version":8,"state":{"n":{"default":1}},
        "sources":{"s":{"type":"geojson","data":{"type":"FeatureCollection","features":[]}}},
        "layers":[layer("a"),layer("b")]});
    let mut compiler = StyleCompiler::default();
    prop_assert!(compiler.compile(&style).diagnostics().is_empty());
    for (i, edit) in edits.iter().enumerate() {
        apply(&mut style, edit);
        let (doc, issues) = compiler.compile(&style).into_parts();
        prop_assert!(issues.is_empty(), "step {} {:?}", i, issues);
        let expected = observations(&Style::parse_lenient(style.clone()), &features);
        prop_assert_eq!(observations(&doc, &features), &expected[..], "incremental step {}", i);
        let mut optimized = style.clone();
        optimize(&mut optimized);
        prop_assert_eq!(
            observations(&Style::parse_lenient(optimized), &features),
            &expected[..],
            "optimized step {}",
            i
        );
        #[cfg(feature = "archive")]
        prop_assert_eq!(observations(&restored(&doc), &features), &expected[..], "archive step {}", i);
    }
    Ok(())
}
