use ml_style_eval::{
    EvalCtx, Value, compile_expression,
    style::{DiagnosticCode, Document, Severity, validate},
};
use serde_json::{Value as Json, json};

#[test]
fn out_of_range_document_numbers_have_paths() {
    let style: Json =
        serde_json::from_str(r#"{"version":8,"sources":{},"layers":[],"zoom":1e400,"center":[0,-1e400]}"#).unwrap();
    let diagnostics = validate(&style);
    for path in ["zoom", "center[1]"] {
        assert!(
            diagnostics
                .iter()
                .any(|d| d.path == path && d.code == DiagnosticCode::PropertyRange && d.severity == Severity::Error),
            "{diagnostics:?}"
        );
    }
    assert!(Document::parse(style).is_err());
}

#[test]
fn out_of_range_match_labels_keep_the_safe_integer_diagnostic() {
    for label in ["1e400", "[-1e400,1]", "9007199254740992"] {
        let expression: Json = serde_json::from_str(&format!(r#"["match",["get","x"],{label},1,0]"#)).unwrap();
        let errors = compile_expression(&expression, &json!({"type":"number"}), None).err().unwrap();
        assert_eq!(errors[0].key, "[2]");
        assert!(errors[0].message.contains("9007199254740991"));
    }
}

#[test]
fn packaged_crate_evaluates_valid_numbers() {
    let style = json!({"version":8,"sources":{},"layers":[],"zoom":0.25,"center":[0,0]});
    Document::parse(style).unwrap();
    let input = json!(["match", ["zoom"], 2, 1, 0]);
    let expr = compile_expression(&input, &json!({"type":"number"}), None).unwrap();
    assert!(matches!(expr.evaluate(&EvalCtx::at_zoom(2.)), Value::Number(1.)));
}
