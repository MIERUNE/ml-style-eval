//! Operator signatures and implementations used by the expression tree.

use super::expression::*;
use super::types::Type;
use super::value::*;
use crate::Dependencies;
use std::sync::Arc;

/// The style expression rounds ties away from zero and preserves signed zero.
pub(crate) fn style_round(value: f64) -> f64 {
    js_round(value.abs()).copysign(value)
}

pub enum Sig {
    Fixed(Vec<Type>),
    Varargs(Type),
}

impl Sig {
    pub fn accepts_arity(&self, count: usize) -> bool {
        match self {
            Self::Fixed(parameters) => parameters.len() == count,
            Self::Varargs(_) => true,
        }
    }

    // Fixed signatures are checked for arity before visiting operands.
    pub fn parameter(&self, index: usize) -> &Type {
        match self {
            Self::Fixed(parameters) => &parameters[index],
            Self::Varargs(parameter) => parameter,
        }
    }
}

impl std::fmt::Display for Sig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Sig::Fixed(p) => write!(f, "({})", p.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(", ")),
            Sig::Varargs(t) => write!(f, "({t}...)"),
        }
    }
}

pub struct Definition {
    pub ty: Type,
    pub overloads: Vec<Overload>,
}

pub struct Overload {
    pub signature: Sig,
    pub evaluation: Evaluation,
    pub call: CompoundFn,
}

/// Direct inputs only. The dependency walk also visits all operands.
#[derive(Debug, Clone, Copy)]
pub enum Evaluation {
    Pure,
    /// Keep evaluation errors in the selected branch, even with literal operands.
    Deferred,
    Reads(Dependencies),
}

impl Evaluation {
    pub fn dependencies(self) -> Dependencies {
        match self {
            Self::Pure | Self::Deferred => Dependencies::default(),
            Self::Reads(inputs) => inputs,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Evaluator {
    Call(CompoundFn, Box<str>),
    GetProperty(Arc<str>),
    HasProperty(Arc<str>),
    PropertyIn(Arc<LiteralIndex>),
    IdIn(Arc<LiteralIndex>),
    TypeIn(Arc<LiteralIndex>),
}

impl Evaluator {
    pub(crate) fn prepare(name: &str, args: &[Expr], f: CompoundFn, key: impl FnOnce() -> String) -> Self {
        let indexed = match (name, args) {
            ("get" | "has" | "filter-has", [arg]) if let Node::Literal(Value::String(key)) = &arg.node => {
                return if name == "get" { Self::GetProperty(key.clone()) } else { Self::HasProperty(key.clone()) };
            }
            ("filter-in-small" | "filter-in-large", [_, list]) => LiteralIndex::build(list).map(Self::PropertyIn),
            ("filter-id-in", [list]) => LiteralIndex::build(list).map(Self::IdIn),
            ("filter-type-in", [list]) => LiteralIndex::build(list).map(Self::TypeIn),
            _ => None,
        };
        indexed.unwrap_or_else(|| Self::Call(f, key().into_boxed_str()))
    }

    #[inline]
    pub(crate) fn evaluate(&self, ctx: &EvalCtx, args: &[Expr]) -> EvalResult {
        let hit = match self {
            Self::Call(f, key) => return f(ctx, args, key),
            Self::GetProperty(key) => return Ok(feature_property(ctx, key)),
            Self::HasProperty(key) => has_feature_property(ctx, key),
            Self::PropertyIn(index) => ctx
                .feature
                .and_then(|f| f.properties.get(&filter_key(&args[0])))
                .and_then(|value| index.position(value))
                .is_some(),
            Self::IdIn(index) => ctx.feature.and_then(|f| f.id.as_ref()).and_then(|id| index.position(id)).is_some(),
            Self::TypeIn(index) => {
                ctx.feature.and_then(|f| f.geom_type).and_then(|ty| index.string_position(ty)).is_some()
            }
        };
        Ok(Value::Bool(hit))
    }
}

pub(crate) fn concat(ctx: &EvalCtx, args: &[Expr], key: &str) -> Result<String, RuntimeError> {
    let mut out = String::new();
    for arg in args {
        // Stream a nested to-string into the same buffer. Its own byte limit
        // takes precedence over the limit on the complete concatenation.
        let (arg, conversion) = match &arg.node {
            Node::Coercion { args, key } if arg.ty == Type::String && args.len() == 1 => (&args[0], Some(key)),
            _ => (arg, None),
        };
        let value = match &arg.node {
            Node::Literal(v) => v,
            Node::Compound { evaluator: Evaluator::GetProperty(k), .. } => {
                ctx.feature.and_then(|f| f.properties.get(k)).unwrap_or(&Value::Null)
            }
            _ => &arg.evaluate(ctx)?,
        };
        if let Some(path) = conversion
            && !matches!(value, Value::String(_))
        {
            let limit = out.len() + MAX_BUILT_STRING;
            value.try_append_text(&mut out, limit).ok_or_else(|| built_too_long("to-string", path))?;
            if out.len() > MAX_BUILT_STRING {
                return Err(built_too_long("concat", key));
            }
        } else {
            value.try_append_text(&mut out, MAX_BUILT_STRING).ok_or_else(|| built_too_long("concat", key))?;
        }
    }
    Ok(out)
}

// Legacy filters compare against literal operands without evaluating them.
fn filter_literal(operand: &Expr) -> &Value {
    match &operand.node {
        Node::Literal(value) => value,
        _ => &Value::Null,
    }
}

/// Avoid allocating a temporary key for a literal string argument.
fn filter_key(e: &Expr) -> std::borrow::Cow<'_, str> {
    match &e.node {
        Node::Literal(Value::String(k)) => std::borrow::Cow::Borrowed(k),
        _ => std::borrow::Cow::Owned(filter_literal(e).to_js_string()),
    }
}

macro_rules! math1 {
    ($f:expr) => {
        |ctx: &EvalCtx, a: &[Expr], _: &str| -> EvalResult { Ok(Value::Number($f(a[0].eval_number(ctx)?))) }
    };
}

pub(crate) fn js_pow(b: f64, e: f64) -> f64 {
    if e.is_nan() || (b.abs() == 1.0 && e.is_infinite()) { f64::NAN } else { b.powf(e) }
}

// Math.min/max propagate NaN and order -0 below +0. Rust's min/max
// can return either zero for a tie, depending on the target.
pub(crate) fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b || (a == b && a.is_sign_negative()) {
        a
    } else {
        b
    }
}

pub(crate) fn js_max(a: f64, b: f64) -> f64 {
    -js_min(-a, -b)
}

fn object_property(obj: &Object, key: &str) -> Value {
    obj.get(key).cloned().unwrap_or(Value::Null)
}

fn rgba(ctx: &EvalCtx, a: &[Expr], key: &str) -> EvalResult {
    let r = a[0].evaluate(ctx)?;
    let g = a[1].evaluate(ctx)?;
    let b = a[2].evaluate(ctx)?;
    let alpha = match a.get(3) {
        Some(e) => e.evaluate(ctx)?,
        None => Value::Number(1.0),
    };
    let values = [r, g, b, alpha];
    rgba_value(&values).map_err(|e| runtime_error(e.message(&values), key))
}

/// Legacy filters also order booleans. Expression comparisons reject them.
fn compare_filter_values(a: &Value, b: &Value, op: CmpOp) -> bool {
    match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => op.accepts(x.cmp(y)),
        _ => compare_values(op, a, b),
    }
}

fn legacy_filter_property(ctx: &EvalCtx, k: &Expr) -> Value {
    feature_property(ctx, &filter_key(k))
}

fn feature_property(ctx: &EvalCtx, key: &str) -> Value {
    ctx.feature.and_then(|f| f.properties.get(key)).cloned().unwrap_or(Value::Null)
}

fn has_feature_property(ctx: &EvalCtx, key: &str) -> bool {
    ctx.feature.is_some_and(|f| f.properties.contains_key(key))
}

fn feature_id(ctx: &EvalCtx) -> Value {
    ctx.feature.and_then(|f| f.id.clone()).unwrap_or(Value::Null)
}

fn geometry_type(ctx: &EvalCtx) -> Value {
    ctx.feature.and_then(|f| f.geom_type).map_or(Value::Null, Value::str)
}

fn feature_properties(ctx: &EvalCtx) -> Arc<Object> {
    ctx.feature.map(|f| f.properties.to_object()).unwrap_or_default()
}

const NUMBER: Type = Type::Number;
const STRING: Type = Type::String;
const BOOLEAN: Type = Type::Boolean;
const VALUE: Type = Type::Value;
const OBJECT: Type = Type::Object;
const COLOR: Type = Type::Color;
const ERROR: Type = Type::Error;
const COLLATOR: Type = Type::Collator;

// Array types own their element types. Build each signature once, on first use.
macro_rules! definitions {
    ($name:expr, $($($pattern:literal)|+ => $definition:expr),+ $(,)?) => {
        match $name {
            $($($pattern => {
                static DEF: std::sync::LazyLock<Definition> = std::sync::LazyLock::new(|| $definition);
                Some(($pattern, &*DEF))
            },)+)+
            _ => None,
        }
    };
}

pub fn definition(name: &str) -> Option<(&'static str, &'static Definition)> {
    use Dependencies as D;
    use Evaluation::{Deferred, Pure, Reads};

    fn overload(evaluation: Evaluation, signature: Sig, call: CompoundFn) -> Overload {
        Overload { signature, evaluation, call }
    }
    fn one(evaluation: Evaluation, ty: Type, sig: Vec<Type>, f: CompoundFn) -> Definition {
        Definition { ty, overloads: vec![overload(evaluation, Sig::Fixed(sig), f)] }
    }
    fn va(evaluation: Evaluation, ty: Type, t: Type, f: CompoundFn) -> Definition {
        Definition { ty, overloads: vec![overload(evaluation, Sig::Varargs(t), f)] }
    }
    definitions! {
        name,
        "error" => one(Deferred, ERROR, vec![STRING], |ctx, a, key| Err(runtime_error(a[0].eval_text(ctx)?, key))),
        "typeof" => one(Pure, STRING, vec![VALUE], |ctx, a, _| Ok(Value::str(&a[0].evaluate(ctx)?.type_of().to_string()))),
        "to-rgba" => one(Pure, Type::array(NUMBER, Some(4)), vec![COLOR], |ctx, a, _| {
            let Value::Color(c) = a[0].evaluate(ctx)? else { return Ok(Value::Null) };
            let [r, g, b, al] = c.rgb();
            Ok(Value::Array(Arc::new(vec![
                Value::Number(r * 255.0),
                Value::Number(g * 255.0),
                Value::Number(b * 255.0),
                Value::Number(al),
            ])))
        }),
        "rgb" => one(Pure, COLOR, vec![NUMBER, NUMBER, NUMBER], rgba),
        "rgba" => one(Pure, COLOR, vec![NUMBER, NUMBER, NUMBER, NUMBER], rgba),
        "has" => Definition {
            ty: BOOLEAN,
            overloads: vec![
                overload(Reads(D::FEATURE_PROPERTIES), Sig::Fixed(vec![STRING]), |ctx, a, _| {
                    let k = a[0].eval_text(ctx)?;
                    Ok(Value::Bool(has_feature_property(ctx, &k)))
                }),
                overload(Pure, Sig::Fixed(vec![STRING, OBJECT]), |ctx, a, _| {
                    let k = a[0].eval_text(ctx)?;
                    Ok(Value::Bool(matches!(a[1].evaluate(ctx)?, Value::Object(o) if o.contains_key(&*k))))
                }),
            ],
        },
        "get" => Definition {
            ty: VALUE,
            overloads: vec![
                overload(Reads(D::FEATURE_PROPERTIES), Sig::Fixed(vec![STRING]), |ctx, a, _| {
                    let k = a[0].eval_text(ctx)?;
                    Ok(feature_property(ctx, &k))
                }),
                overload(Pure, Sig::Fixed(vec![STRING, OBJECT]), |ctx, a, _| {
                    let k = a[0].eval_text(ctx)?;
                    Ok(match a[1].evaluate(ctx)? {
                        Value::Object(o) => object_property(&o, &k),
                        _ => Value::Null,
                    })
                }),
            ],
        },
        "feature-state" => one(Reads(D::FEATURE_STATE), VALUE, vec![STRING], |ctx, a, _| {
            let k = a[0].eval_text(ctx)?;
            Ok(ctx.feature_state.map_or(Value::Null, |st| object_property(st, &k)))
        }),
        "properties" => one(Reads(D::FEATURE_PROPERTIES), OBJECT, vec![], |ctx, _, _| Ok(Value::Object(feature_properties(ctx)))),
        "geometry-type" => one(Reads(D::GEOMETRY_TYPE), STRING, vec![], |ctx, _, _| Ok(geometry_type(ctx))),
        "id" => one(Reads(D::FEATURE_ID), VALUE, vec![], |ctx, _, _| Ok(feature_id(ctx))),
        "pitch" => one(Reads(D::PITCH), NUMBER, vec![], |ctx, _, _| Ok(Value::Number(ctx.globals.pitch))),
        "bearing" => one(Reads(D::BEARING), NUMBER, vec![], |ctx, _, _| Ok(Value::Number(ctx.globals.bearing))),
        "zoom" => one(Reads(D::ZOOM), NUMBER, vec![], |ctx, _, _| Ok(Value::Number(ctx.globals.zoom))),
        "heatmap-density" => one(Reads(D::HEATMAP_DENSITY), NUMBER, vec![], |ctx, _, _| {
            Ok(Value::Number(ctx.globals.heatmap_density.filter(|v| *v != 0.0 && !v.is_nan()).unwrap_or(0.0)))
        }),
        "elevation" => one(Reads(D::ELEVATION), NUMBER, vec![], |ctx, _, _| {
            Ok(Value::Number(ctx.globals.elevation.filter(|v| *v != 0.0 && !v.is_nan()).unwrap_or(0.0)))
        }),
        "line-progress" => one(Reads(D::LINE_PROGRESS), NUMBER, vec![], |ctx, _, _| {
            Ok(Value::Number(ctx.globals.line_progress.filter(|v| *v != 0.0 && !v.is_nan()).unwrap_or(0.0)))
        }),
        "accumulated" => one(Reads(D::ACCUMULATED), VALUE, vec![], |ctx, _, _| Ok(ctx.globals.accumulated.clone().unwrap_or(Value::Null))),
        "+" => va(Pure, NUMBER, NUMBER, |ctx, a, _| {
            let mut r = 0.0;
            for e in a {
                r += e.eval_number(ctx)?;
            }
            Ok(Value::Number(r))
        }),
        "*" => va(Pure, NUMBER, NUMBER, |ctx, a, _| {
            let mut r = 1.0;
            for e in a {
                r *= e.eval_number(ctx)?;
            }
            Ok(Value::Number(r))
        }),
        "-" => Definition {
            ty: NUMBER,
            overloads: vec![
                overload(Pure, Sig::Fixed(vec![NUMBER, NUMBER]), |ctx, a, _| Ok(Value::Number(a[0].eval_number(ctx)? - a[1].eval_number(ctx)?))),
                overload(Pure, Sig::Fixed(vec![NUMBER]), |ctx, a, _| Ok(Value::Number(-a[0].eval_number(ctx)?))),
            ],
        },
        "/" => one(Pure, NUMBER, vec![NUMBER, NUMBER], |ctx, a, _| Ok(Value::Number(a[0].eval_number(ctx)? / a[1].eval_number(ctx)?))),
        "%" => one(Pure, NUMBER, vec![NUMBER, NUMBER], |ctx, a, _| Ok(Value::Number(a[0].eval_number(ctx)? % a[1].eval_number(ctx)?))),
        "ln2" => one(Pure, NUMBER, vec![], |_, _, _| Ok(Value::Number(std::f64::consts::LN_2))),
        "pi" => one(Pure, NUMBER, vec![], |_, _, _| Ok(Value::Number(std::f64::consts::PI))),
        "e" => one(Pure, NUMBER, vec![], |_, _, _| Ok(Value::Number(std::f64::consts::E))),
        "^" => one(Pure, NUMBER, vec![NUMBER, NUMBER], |ctx, a, _| Ok(Value::Number(js_pow(a[0].eval_number(ctx)?, a[1].eval_number(ctx)?)))),
        "sqrt" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::sqrt)),
        "log10" => one(Pure, NUMBER, vec![NUMBER], math1!(|x: f64| x.ln() / std::f64::consts::LN_10)),
        "ln" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::ln)),
        "log2" => one(Pure, NUMBER, vec![NUMBER], math1!(|x: f64| x.ln() / std::f64::consts::LN_2)),
        "sin" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::sin)),
        "cos" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::cos)),
        "tan" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::tan)),
        "asin" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::asin)),
        "acos" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::acos)),
        "atan" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::atan)),
        "min" => va(Pure, NUMBER, NUMBER, |ctx, a, _| {
            let mut r = f64::INFINITY;
            for e in a {
                let v = e.eval_number(ctx)?;
                r = js_min(r, v);
            }
            Ok(Value::Number(r))
        }),
        "max" => va(Pure, NUMBER, NUMBER, |ctx, a, _| {
            let mut r = f64::NEG_INFINITY;
            for e in a {
                let v = e.eval_number(ctx)?;
                r = js_max(r, v);
            }
            Ok(Value::Number(r))
        }),
        "abs" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::abs)),
        "round" => one(Pure, NUMBER, vec![NUMBER], math1!(style_round)),
        "floor" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::floor)),
        "ceil" => one(Pure, NUMBER, vec![NUMBER], math1!(f64::ceil)),
        "filter-==" => one(Reads(D::FEATURE_PROPERTIES), BOOLEAN, vec![STRING, VALUE], |ctx, a, _| {
            Ok(Value::Bool(legacy_filter_property(ctx, &a[0]).strict_eq(filter_literal(&a[1]))))
        }),
        "filter-id-==" => {
            one(Reads(D::FEATURE_ID), BOOLEAN, vec![VALUE], |ctx, a, _| Ok(Value::Bool(feature_id(ctx).strict_eq(filter_literal(&a[0])))))
        },
        "filter-type-==" => {
            one(Reads(D::GEOMETRY_TYPE), BOOLEAN, vec![STRING], |ctx, a, _| Ok(Value::Bool(geometry_type(ctx).strict_eq(filter_literal(&a[0])))))
        },
        "filter-<" => one(Reads(D::FEATURE_PROPERTIES), BOOLEAN, vec![STRING, VALUE], |ctx, a, _| {
            Ok(Value::Bool(compare_filter_values(&legacy_filter_property(ctx, &a[0]), filter_literal(&a[1]), CmpOp::Lt)))
        }),
        "filter-id-<" => one(Reads(D::FEATURE_ID), BOOLEAN, vec![VALUE], |ctx, a, _| {
            Ok(Value::Bool(compare_filter_values(&feature_id(ctx), filter_literal(&a[0]), CmpOp::Lt)))
        }),
        "filter->" => one(Reads(D::FEATURE_PROPERTIES), BOOLEAN, vec![STRING, VALUE], |ctx, a, _| {
            Ok(Value::Bool(compare_filter_values(&legacy_filter_property(ctx, &a[0]), filter_literal(&a[1]), CmpOp::Gt)))
        }),
        "filter-id->" => one(Reads(D::FEATURE_ID), BOOLEAN, vec![VALUE], |ctx, a, _| {
            Ok(Value::Bool(compare_filter_values(&feature_id(ctx), filter_literal(&a[0]), CmpOp::Gt)))
        }),
        "filter-<=" => one(Reads(D::FEATURE_PROPERTIES), BOOLEAN, vec![STRING, VALUE], |ctx, a, _| {
            Ok(Value::Bool(compare_filter_values(&legacy_filter_property(ctx, &a[0]), filter_literal(&a[1]), CmpOp::Le)))
        }),
        "filter-id-<=" => one(Reads(D::FEATURE_ID), BOOLEAN, vec![VALUE], |ctx, a, _| {
            Ok(Value::Bool(compare_filter_values(&feature_id(ctx), filter_literal(&a[0]), CmpOp::Le)))
        }),
        "filter->=" => one(Reads(D::FEATURE_PROPERTIES), BOOLEAN, vec![STRING, VALUE], |ctx, a, _| {
            Ok(Value::Bool(compare_filter_values(&legacy_filter_property(ctx, &a[0]), filter_literal(&a[1]), CmpOp::Ge)))
        }),
        "filter-id->=" => one(Reads(D::FEATURE_ID), BOOLEAN, vec![VALUE], |ctx, a, _| {
            Ok(Value::Bool(compare_filter_values(&feature_id(ctx), filter_literal(&a[0]), CmpOp::Ge)))
        }),
        "filter-has" => one(Reads(D::FEATURE_PROPERTIES), BOOLEAN, vec![VALUE], |ctx, a, _| Ok(Value::Bool(has_feature_property(ctx, &filter_key(&a[0]))))),
        "filter-has-id" => one(Reads(D::FEATURE_ID), BOOLEAN, vec![], |ctx, _, _| Ok(Value::Bool(!feature_id(ctx).is_null()))),
        "filter-type-in" => one(Reads(D::GEOMETRY_TYPE), BOOLEAN, vec![Type::array(STRING, None)], |ctx, a, _| {
            let t = geometry_type(ctx);
            Ok(Value::Bool(matches!(filter_literal(&a[0]), Value::Array(v) if v.iter().any(|x| x.strict_eq(&t)))))
        }),
        "filter-id-in" => one(Reads(D::FEATURE_ID), BOOLEAN, vec![Type::array(VALUE, None)], |ctx, a, _| {
            let id = feature_id(ctx);
            Ok(Value::Bool(matches!(filter_literal(&a[0]), Value::Array(v) if v.iter().any(|x| x.strict_eq(&id)))))
        }),
        "filter-in-small" | "filter-in-large" => one(Reads(D::FEATURE_PROPERTIES), BOOLEAN, vec![STRING, Type::array(VALUE, None)], |ctx, a, _| {
            let p = legacy_filter_property(ctx, &a[0]);
            Ok(Value::Bool(matches!(filter_literal(&a[1]), Value::Array(v) if v.iter().any(|x| x.strict_eq(&p)))))
        }),
        "all" => Definition {
            ty: BOOLEAN,
            overloads: vec![
                overload(Pure, Sig::Fixed(vec![BOOLEAN, BOOLEAN]), |ctx, a, _| {
                    Ok(Value::Bool(a[0].evaluate(ctx)?.truthy() && a[1].evaluate(ctx)?.truthy()))
                }),
                overload(Pure, Sig::Varargs(BOOLEAN), |ctx, a, _| {
                    for e in a {
                        if !e.evaluate(ctx)?.truthy() {
                            return Ok(Value::Bool(false));
                        }
                    }
                    Ok(Value::Bool(true))
                }),
            ],
        },
        "any" => Definition {
            ty: BOOLEAN,
            overloads: vec![
                overload(Pure, Sig::Fixed(vec![BOOLEAN, BOOLEAN]), |ctx, a, _| {
                    Ok(Value::Bool(a[0].evaluate(ctx)?.truthy() || a[1].evaluate(ctx)?.truthy()))
                }),
                overload(Pure, Sig::Varargs(BOOLEAN), |ctx, a, _| {
                    for e in a {
                        if e.evaluate(ctx)?.truthy() {
                            return Ok(Value::Bool(true));
                        }
                    }
                    Ok(Value::Bool(false))
                }),
            ],
        },
        "!" => one(Pure, BOOLEAN, vec![BOOLEAN], |ctx, a, _| Ok(Value::Bool(!a[0].evaluate(ctx)?.truthy()))),
        // True, as the style spec answers without an `isSupportedScript` global. MapLibre GL JS
        // passes one that also asks whether it can shape the script and whether its RTL text
        // plugin is loaded.
        "is-supported-script" => one(Reads(D::SUPPORTED_SCRIPT), BOOLEAN, vec![STRING], |_, _, _| Ok(Value::Bool(true))),
        "upcase" => one(Pure, STRING, vec![STRING], |ctx, a, _| Ok(Value::str(&a[0].eval_text(ctx)?.to_uppercase()))),
        "downcase" => one(Pure, STRING, vec![STRING], |ctx, a, _| Ok(Value::str(&a[0].eval_text(ctx)?.to_lowercase()))),
        "concat" => va(Pure, STRING, VALUE, |ctx, args, key| Ok(Value::str(&concat(ctx, args, key)?))),
        "split" => one(Pure, Type::array(STRING, None), vec![STRING, STRING], |ctx, a, key| {
            let (text, delim) = (a[0].eval_text(ctx)?, a[1].eval_text(ctx)?);
            // Short inputs cannot exceed the part limit. For longer ones
            // check only as far as the first excess part before allocating.
            if text.len() >= MAX_SPLIT_PARTS {
                let too_many = if delim.is_empty() {
                    text.chars().nth(MAX_SPLIT_PARTS).is_some()
                } else {
                    text.split(delim.as_ref()).nth(MAX_SPLIT_PARTS).is_some()
                };
                if too_many {
                    return Err(split_too_many(key));
                }
            }
            let parts: Vec<Value> = if delim.is_empty() {
                text.chars().map(|c| Value::str(&c.to_string())).collect()
            } else {
                text.split(delim.as_ref()).map(Value::str).collect()
            };
            Ok(Value::Array(Arc::new(parts)))
        }),
        "join" => one(Pure, STRING, vec![Type::array(STRING, None), STRING], |ctx, a, key| {
            let arr = a[0].evaluate(ctx)?;
            let delim = a[1].eval_text(ctx)?;
            let Value::Array(values) = arr else { return Ok(Value::str("")) };
            let text = Value::try_join_text(&values, &delim, MAX_BUILT_STRING).ok_or_else(|| built_too_long("join", key))?;
            Ok(Value::str(&text))
        }),
        "resolved-locale" => one(Pure, STRING, vec![COLLATOR], |ctx, a, _| match a[0].evaluate(ctx)? {
            Value::Collator(c) => Ok(Value::str(&c.resolved_locale())),
            _ => Ok(Value::Null),
        }),
    }
}
