//! Array and string operators, including their distinct index conventions.

use super::{Arc, EvalCtx, EvalResult, Expr, LiteralIndex, RuntimeError, Value, js_number_to_string, runtime_error};

pub(super) fn at(ctx: &EvalCtx, index: &Expr, input: &Expr, key: &str) -> EvalResult {
    let i = index.eval_number(ctx)?;
    let arr = input.evaluate(ctx)?;
    let len = match &arr {
        Value::Array(a) => a.len(),
        _ => 0,
    };
    if i < 0.0 {
        return Err(runtime_error(format!("Array index out of bounds: {} < 0.", js_number_to_string(i)), key));
    }
    if i >= len as f64 {
        return Err(runtime_error(
            format!("Array index out of bounds: {} > {}.", js_number_to_string(i), len as i64 - 1),
            key,
        ));
    }
    if i != i.floor() {
        return Err(runtime_error(
            format!("Array index must be an integer, but found {} instead.", js_number_to_string(i)),
            key,
        ));
    }
    match arr {
        Value::Array(a) => Ok(a[i as usize].clone()),
        _ => Ok(Value::Null),
    }
}

pub(super) fn contains(
    ctx: &EvalCtx,
    needle: &Expr,
    haystack: &Expr,
    index: Option<&LiteralIndex>,
    key: &str,
) -> EvalResult {
    let n = needle.evaluate(ctx)?;
    if let Some(index) = index {
        check_needle(&n, key)?;
        return Ok(Value::Bool(index.position(&n).is_some()));
    }
    let h = haystack.evaluate(ctx)?;
    if !h.truthy() {
        return Ok(Value::Bool(false));
    }
    check_needle(&n, key)?;
    match &h {
        Value::String(s) => Ok(Value::Bool(s.contains(&*js_string_coerce(&n)))),
        Value::Array(a) => Ok(Value::Bool(a.iter().any(|v| v.strict_eq(&n)))),
        _ => Err(haystack_error("second argument", &h, key)),
    }
}

pub(super) fn index_of(
    ctx: &EvalCtx,
    needle: &Expr,
    haystack: &Expr,
    from: Option<&Expr>,
    index: Option<&LiteralIndex>,
    key: &str,
) -> EvalResult {
    let n = needle.evaluate(ctx)?;
    if let Some(index) = index {
        check_needle(&n, key)?;
        return Ok(Value::Number(index.position(&n).map_or(-1., |i| i as f64)));
    }
    let h = haystack.evaluate(ctx)?;
    check_needle(&n, key)?;
    let from = from.map(|e| e.eval_number(ctx)).transpose()?;
    match &h {
        Value::String(s) => Ok(Value::Number(string_index_of(s, &js_string_coerce(&n), from))),
        Value::Array(a) => {
            let start = relative_index(from, a.len());
            Ok(Value::Number(
                a.iter().enumerate().skip(start).find(|(_, v)| v.strict_eq(&n)).map_or(-1.0, |(i, _)| i as f64),
            ))
        }
        _ => Err(haystack_error("second argument", &h, key)),
    }
}

pub(super) fn slice(ctx: &EvalCtx, input: &Expr, begin: &Expr, end: Option<&Expr>, key: &str) -> EvalResult {
    let input = input.evaluate(ctx)?;
    let begin = begin.eval_number(ctx)?;
    let end = end.map(|e| e.eval_number(ctx)).transpose()?;
    match input {
        Value::String(text) => {
            let part = string_slice(&text, begin, end);
            Ok(if part.len() == text.len() { Value::String(text) } else { Value::str(part) })
        }
        Value::Array(items) => {
            let start = relative_index(Some(begin), items.len());
            let stop = end.map_or(items.len(), |i| relative_index(Some(i), items.len()));
            Ok(if start == 0 && stop == items.len() {
                Value::Array(items)
            } else {
                Value::Array(Arc::new(items[start..stop.max(start)].to_vec()))
            })
        }
        value => Err(runtime_error(
            format!("Expected first argument to be of type array or string, but found {} instead.", value.type_of()),
            key,
        )),
    }
}

pub(super) fn length(ctx: &EvalCtx, input: &Expr, key: &str) -> EvalResult {
    match input.evaluate(ctx)? {
        Value::String(s) => Ok(Value::Number(s.chars().count() as f64)),
        Value::Array(a) => Ok(Value::Number(a.len() as f64)),
        v => Err(runtime_error(
            format!("Expected value to be of type string or array, but found {} instead.", v.type_of()),
            key,
        )),
    }
}

/// The JS string search operators treat null as the text "null".
fn js_string_coerce(v: &Value) -> std::borrow::Cow<'_, str> {
    match v {
        Value::Null => "null".into(),
        Value::String(text) => text.as_ref().into(),
        _ => v.to_js_string().into(),
    }
}

fn check_needle(n: &Value, key: &str) -> Result<(), RuntimeError> {
    if matches!(n, Value::Bool(_) | Value::String(_) | Value::Number(_) | Value::Null) {
        Ok(())
    } else {
        Err(runtime_error(
            format!(
                "Expected first argument to be of type boolean, string, number or null, but found {} instead.",
                n.type_of()
            ),
            key,
        ))
    }
}

fn haystack_error(which: &str, h: &Value, key: &str) -> RuntimeError {
    runtime_error(format!("Expected {which} to be of type array or string, but found {} instead.", h.type_of()), key)
}

/// Apply ECMAScript index truncation, negative offsets from the end and bounds clamping.
fn relative_index(i: Option<f64>, len: usize) -> usize {
    let Some(i) = i else { return 0 };
    let i = if i.is_nan() { 0.0 } else { i.trunc() };
    if i < 0.0 { (len as f64 + i).max(0.0) as usize } else { (i as usize).min(len) }
}

fn forward_boundary(text: &str, count: usize) -> usize {
    if count >= text.len() {
        return text.len();
    }
    if text.as_bytes()[..count].is_ascii() {
        return count;
    }
    text.char_indices().nth(count).map_or(text.len(), |(byte, _)| byte)
}

fn backward_boundary(text: &str, count: usize) -> usize {
    let byte = text.len().saturating_sub(count);
    if byte == 0 || text.as_bytes()[byte..].is_ascii() {
        return byte;
    }
    text.char_indices().rev().nth(count - 1).map_or(0, |(byte, _)| byte)
}

fn string_slice(text: &str, begin: f64, end: Option<f64>) -> &str {
    // A negative offset counts from the end. Resolve it from that end
    // directly, so a short suffix does not require counting the whole string.
    let offset = |v: f64| v as isize;
    let start = offset(begin);
    let left =
        if start < 0 { backward_boundary(text, start.unsigned_abs()) } else { forward_boundary(text, start as usize) };
    let right = match end.map(offset) {
        None => text.len(),
        Some(stop) if stop < 0 => backward_boundary(text, stop.unsigned_abs()),
        Some(stop) if start >= 0 => left + forward_boundary(&text[left..], stop.saturating_sub(start).max(0) as usize),
        Some(stop) => forward_boundary(text, stop as usize),
    };
    &text[left..right.max(left)]
}

/// The starting offset counts UTF-16 code units, but the result counts Unicode
/// scalar values. A valid needle cannot start in the middle of a surrogate pair.
fn string_index_of(text: &str, needle: &str, from: Option<f64>) -> f64 {
    let units = (from.unwrap_or(0.0) as usize).min(text.len());
    let (byte, scalars) = if text.as_bytes()[..units].is_ascii() {
        (units, units)
    } else {
        let mut remaining = units;
        let mut consumed = (0, 0);
        for ch in text.chars() {
            if remaining == 0 {
                break;
            }
            remaining = remaining.saturating_sub(ch.len_utf16());
            consumed.0 += ch.len_utf8();
            consumed.1 += 1;
        }
        consumed
    };
    let suffix = &text[byte..];
    suffix.find(needle).map_or(-1.0, |found| (scalars + suffix[..found].chars().count()) as f64)
}
