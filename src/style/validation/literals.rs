//! The evaluator accepts raw JSON for some literal properties. Check their
//! declaration types here without changing how permissive compilation works.
use super::{DiagnosticCode::PropertyType, J, Report};
use crate::{
    Spec,
    style::{LayerType, Layout, Paint, programs::builtin_spec},
};
use alloc::borrow::ToOwned;
use alloc::string::String;

pub(in crate::style) fn spec(ty: &str, section: &str, key: &str) -> Option<&'static Spec<'static>> {
    let i = LayerType::parse(ty).index()?;
    match section {
        "layout" => builtin_spec::<Layout>(i, key),
        "paint" => builtin_spec::<Paint>(i, key),
        _ => None,
    }
}

fn accepts(spec: &Spec, ty: &str, value: &J) -> bool {
    match ty {
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "string" | "resolvedImage" | "formatted" | "color" => value.is_string(),
        "enum" => value.as_str().is_some_and(|name| spec.enum_values().contains(name)),
        // Other types (e.g. padding) are converted and checked by the compiler.
        _ => true,
    }
}

pub(super) fn check_value(out: &mut Report, spec: &Spec, value: &J, path: impl Fn() -> String) {
    if matches!(spec.ty, "numberArray" | "colorArray") && value.as_array().is_some_and(|items| items.is_empty()) {
        out.error(PropertyType, path(), "Expected at least one element.");
    } else if spec.ty == "array" {
        let Some(items) = value.as_array() else {
            out.error(PropertyType, path(), "Expected an array.");
            return;
        };
        if let Some(n) = spec.length
            && items.len() != n
        {
            out.error(PropertyType, path(), format!("Expected {n} elements, found {}.", items.len()));
        }
        for (i, item) in items.iter().enumerate() {
            if !accepts(spec, spec.item, item) {
                out.error(PropertyType, format!("{}[{i}]", path()), format!("Expected a valid {} element.", spec.item));
            }
        }
    } else if !accepts(spec, spec.ty, value) {
        let message = if spec.ty == "enum" {
            format!("Unknown enum value {value}.")
        } else {
            format!("Expected a {} literal.", spec.ty)
        };
        out.error(PropertyType, path(), message);
    }
}

pub(super) fn check_range(out: &mut Report, rule: &J, literal: &J, path: impl Fn() -> String) {
    let mut check = |value: &J, index: Option<usize>| {
        let Some(n) = value.as_f64() else { return };
        if let Some((field, limit)) = super::violated_limit(rule, n) {
            let mut at = path();
            if let Some(i) = index {
                at.push_str(&format!("[{i}]"));
            }
            out.error(super::PropertyRange, at, format!("{n} violates the {field} of {limit}."));
        }
    };
    if let Some(items) = literal.as_array()
        && items.iter().all(J::is_number)
    {
        for (i, item) in items.iter().enumerate() {
            check(item, Some(i));
        }
    } else {
        check(literal, None);
    }
}

pub(super) fn lint_constant(
    out: &mut Report,
    rule: &J,
    expr: &crate::Expression,
    value: &crate::Value,
    path: impl Fn() -> String,
) {
    use super::DiagnosticCode::PropertyRange;
    use crate::Value;
    let mut number = |n: f64, index: Option<usize>| {
        let message = if !n.is_finite() {
            "Constant expression produces a non-finite number.".to_owned()
        } else if let Some((field, limit)) = super::violated_limit(rule, n) {
            format!("Constant expression produces {n}, which violates the {field} of {limit}.")
        } else {
            return;
        };
        let at = index.map_or_else(&path, |i| format!("{}[{i}]", path()));
        out.warn(PropertyRange, at, message);
    };
    match value {
        Value::String(name) if expr.enum_values.as_ref().is_some_and(|values| !values.contains(name)) => {
            out.warn(PropertyType, path(), format!("Constant expression produces unknown enum value {name:?}."))
        }
        Value::Number(n) => number(*n, None),
        Value::NumberArray(items) => {
            for (i, n) in items.iter().enumerate() {
                number(*n, Some(i));
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                if let Value::Number(n) = item {
                    number(*n, Some(i));
                }
            }
        }
        _ => {}
    }
}
