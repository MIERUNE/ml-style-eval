use ml_style_eval::{EvalCtx, Feature, Properties, Value, create_expression};
use serde_json::{Value as Json, json};
use std::sync::Arc;

#[test]
fn literal_collator_is_shared_and_preserves_options() {
    let expr =
        create_expression(&json!(["collator", {"locale":"en-GB", "case-sensitive":true}]), &Json::Null, None).unwrap();
    let mut ctx = EvalCtx::default();
    let Value::Collator(a) = expr.evaluate_without_error_handling(&mut ctx).unwrap() else { panic!() };
    let Value::Collator(b) = expr.evaluate_without_error_handling(&mut ctx).unwrap() else { panic!() };
    assert!(Arc::ptr_eq(&a, &b));
    assert!(a.case_sensitive && !a.diacritic_sensitive);
    assert_eq!(a.resolved_locale(), "en-GB");
}

#[test]
fn dynamic_collator_reads_each_feature() {
    let expr = create_expression(
        &json!(["collator", {"locale":["get","locale"], "case-sensitive":["get","flag"]}]),
        &Json::Null,
        None,
    )
    .unwrap();
    assert!(!expr.is_feature_constant());
    for (flag, name) in [(false, "en-GB"), (true, "en-US")] {
        let Value::Object(props) = Value::from_json(&json!({"locale": name,"flag":flag})) else { unreachable!() };
        let f = Feature { properties: Properties::Object(props), ..Default::default() };
        let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
        let Value::Collator(c) = expr.evaluate_without_error_handling(&mut ctx).unwrap() else { panic!() };
        assert_eq!(c.case_sensitive, flag);
        assert_eq!(c.resolved_locale(), name);
    }
}
