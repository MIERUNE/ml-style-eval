//! Inspect static execution paths in a style without evaluating any features.
use ml_style_vm::{
    Expression, PropValue,
    internal_testing::{Backend, backend},
    style::{CompiledLayers, Declared},
};
use serde_json::{Value, json};

#[derive(Default)]
struct Paths {
    constant: usize,
    vm: usize,
    instructions: usize,
    ir: usize,
    label: usize,
    tree: Vec<String>,
}

impl Paths {
    fn expression(&mut self, expression: &Expression, name: impl FnOnce() -> String) {
        match backend(expression) {
            Backend::Literal => self.constant += 1,
            Backend::Vm { instructions } => {
                self.vm += 1;
                self.instructions += instructions;
            }
            Backend::Ir => self.ir += 1,
            Backend::Label => self.label += 1,
            Backend::Ast => self.tree.push(name()),
        }
    }

    fn property(&mut self, value: &PropValue, layer: &str, key: &str) {
        if let Some(expr) = value.as_expression() {
            self.expression(expr, || format!("{layer}/{key}"));
        } else if value.as_literal().is_some() {
            self.constant += 1;
        }
    }

    fn report(&self) -> Value {
        json!({"constant":self.constant, "vm":self.vm, "instructions":self.instructions,
            "ir":self.ir, "label":self.label, "tree":self.tree.len(), "tree_sites":self.tree})
    }
}

fn profile(style: &Value) -> Value {
    let (layers, diagnostics) = CompiledLayers::compile(style);
    let (mut filters, mut paint, mut layout) = (Paths::default(), Paths::default(), Paths::default());
    for layer in &layers {
        if let Some(expr) = layer.filter() {
            filters.expression(expr, || layer.id().to_owned());
        }
        for (key, form) in layer.paint_properties().declarations() {
            if form == Declared::Expression {
                paint.property(layer.paint(key), layer.id(), key);
            }
        }
        for (key, form) in layer.layout_properties().declarations() {
            if form == Declared::Expression {
                layout.property(layer.layout(key), layer.id(), key);
            }
        }
    }
    json!({"layers":layers.len(),"diagnostics":diagnostics.len(),
        "filters":filters.report(),"paint":paint.report(),"layout":layout.report()})
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut files = std::env::args().skip(1).peekable();
    if files.peek().is_none() {
        return Err("pass at least one style JSON path".into());
    }
    for file in files {
        let style = serde_json::from_slice(&std::fs::read(&file)?)?;
        let mut result = profile(&style);
        result["file"] = Value::String(file);
        println!("{result}");
    }
    Ok(())
}

#[test]
fn counts_expression_sites_without_literal_properties_or_defaults() {
    let result = profile(&json!({"version":8,"layers":[{"id":"roads","type":"line","source":"roads",
        "filter":["==",["get","class"],"primary"],"paint":{"line-color":"red","line-width":["+",1,2]}}]}));
    assert_eq!(result["diagnostics"], 0);
    assert_eq!(result["paint"]["constant"], 1);
    assert_eq!(result["filters"]["vm"], 1);
    assert_eq!(result["layout"]["constant"], 0);
}
