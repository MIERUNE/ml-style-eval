//! Expression nodes, feature inputs and the tree evaluator.

mod bindings;
mod coercion;
mod interpolation;
mod lookup;
mod sequence;
pub(crate) use coercion::{convert_property_array, rgba as rgba_value, valid_projection};
use interpolation::lower_stop_index;
pub use interpolation::{ColorRamp, ColorStops, InterpolateNode, Interpolation};
pub(crate) use interpolation::{lerp_number, lerp_padding};
pub use lookup::Cases;
pub(crate) use lookup::{LiteralIndex, MAX_INLINE_ITEMS, number_case};

use super::geometry;
use super::intl::{self, Collator};
use super::types::{Type, is_subtype};
use super::value::*;
use std::borrow::Cow;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeError {
    pub message: String,
    /// Argument indices from the expression root to the failure. The root itself uses an empty path.
    pub path: String,
}

pub type EvalResult = Result<Value, RuntimeError>;

/// Maximum UTF-8 bytes in a string built by `concat`, `join` or `to-string`.
pub const MAX_BUILT_STRING: usize = 1 << 16;
/// Maximum number of strings returned by a single `split`.
pub const MAX_SPLIT_PARTS: usize = 1 << 16;
/// Budget for the estimated size of simultaneously cached `let` values.
pub const MAX_BOUND_BYTES: usize = 1 << 24;

// Size limits are powers of two. Show them in the unit they were chosen in.
fn size_text(bytes: usize) -> String {
    match bytes {
        b if b % (1 << 20) == 0 => format!("{} MiB", b >> 20),
        b if b % (1 << 10) == 0 => format!("{} KiB", b >> 10),
        b => format!("{b} bytes"),
    }
}

#[cold]
pub(crate) fn built_too_long(operator: &str, key: &str) -> RuntimeError {
    let limit = size_text(MAX_BUILT_STRING);
    runtime_error(
        format!(
            "\"{operator}\" would build a string longer than ml-style-eval's {limit} limit. Use shorter input strings."
        ),
        key,
    )
}

#[cold]
pub(crate) fn split_too_many(key: &str) -> RuntimeError {
    runtime_error(
        format!(
            "\"split\" would return more than ml-style-eval's limit of {MAX_SPLIT_PARTS} parts. \
             Split a shorter string or use a separator that occurs less often."
        ),
        key,
    )
}

#[cold]
pub(crate) fn bound_too_large(name: &str, key: &str) -> RuntimeError {
    let limit = size_text(MAX_BOUND_BYTES);
    runtime_error(
        format!(
            "The values bound by \"let\" exceed ml-style-eval's {limit} limit while evaluating \"{name}\". \
             Reduce the size of intermediate strings or arrays."
        ),
        key,
    )
}

#[cold]
pub(crate) fn runtime_error(message: impl Into<String>, path: &str) -> RuntimeError {
    RuntimeError { message: message.into(), path: path.into() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanonicalTileId {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Globals {
    /// The evaluator uses NaN to represent an unspecified zoom.
    pub zoom: f64,
    /// Camera pitch in degrees for symbol filters. Defaults to zero.
    pub pitch: f64,
    /// Camera bearing in degrees for symbol filters. Defaults to zero.
    pub bearing: f64,
    pub heatmap_density: Option<f64>,
    pub elevation: Option<f64>,
    pub line_progress: Option<f64>,
    pub accumulated: Option<Value>,
    pub global_state: Option<Arc<Object>>,
}

#[derive(Debug, Clone, Default)]
pub struct Feature {
    pub id: Option<Value>,
    /// Geometry name supplied by the caller, such as `Point` or `LineString`.
    pub geom_type: Option<&'static str>,
    pub properties: Properties,
    /// Tile coordinates, in the units of the tile's extent (8192 in the expression tests).
    pub geometry: Option<Vec<Vec<[f64; 2]>>>,
}

/// Feature attributes stored in an object or as pairs of indices into a shared tile dictionary.
#[derive(Debug, Clone)]
pub enum Properties {
    Object(Arc<Object>),
    /// Use a half-open range in the shared tag buffer. Reversed or out-of-bounds
    /// ranges expose no properties. A trailing index without a value is ignored.
    Tags(Arc<TagTable>, u32, u32),
}

/// Shared dictionary and flat tag storage for an MVT layer.
#[derive(Debug, Default)]
pub struct TagTable {
    pub keys: Vec<Arc<str>>,
    pub values: Vec<Value>,
    pub tags: Vec<u32>,
}

impl TagTable {
    #[inline]
    pub(crate) fn pairs(&self, start: u32, end: u32) -> Option<&[[u32; 2]]> {
        let range = self.tags.get(start as usize..end as usize)?;
        Some(range.as_chunks::<2>().0)
    }
}

impl Feature {
    /// Create a feature from object or tile properties.
    pub fn new(properties: Properties) -> Self {
        Self { properties, ..Self::default() }
    }
}

impl Globals {
    /// Use the supplied camera zoom and defaults for the other inputs.
    pub fn at_zoom(zoom: f64) -> Self {
        Self { zoom, ..Self::default() }
    }
}

impl Default for Properties {
    fn default() -> Self {
        Properties::Object(Arc::default())
    }
}

impl Properties {
    /// Look up a value. For tags, the final valid pair wins and invalid dictionary indices are ignored.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Properties::Object(o) => o.get(key),
            Properties::Tags(table, start, end) => table.pairs(*start, *end)?.iter().rev().find_map(|&[k, v]| {
                let name = table.keys.get(k as usize)?;
                if name.as_ref() == key { table.values.get(v as usize) } else { None }
            }),
        }
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn to_object(&self) -> Arc<Object> {
        match self {
            Properties::Object(o) => o.clone(),
            Properties::Tags(table, start, end) => {
                let pairs = table.pairs(*start, *end).unwrap_or_default();
                let capacity = pairs.len().min(table.keys.len());
                let mut object = Object::with_capacity_and_hasher(capacity, Default::default());
                for &[k, v] in pairs {
                    if let (Some(key), Some(value)) = (table.keys.get(k as usize), table.values.get(v as usize)) {
                        object.insert(key.clone(), value.clone());
                    }
                }
                Arc::new(object)
            }
        }
    }
}

#[derive(Default)]
pub struct EvalCtx<'a> {
    pub globals: Globals,
    pub feature: Option<&'a Feature>,
    pub feature_state: Option<&'a Object>,
    pub canonical: Option<CanonicalTileId>,
    /// Image names used when no lookup callback is supplied.
    pub available_images: Option<&'a [String]>,
    /// Query an existing sprite dictionary. Takes precedence over `available_images`.
    pub image_lookup: Option<&'a dyn Fn(&str) -> bool>,
}

impl<'a> EvalCtx<'a> {
    /// Start with the given feature and the default globals.
    pub fn new(feature: &'a Feature) -> Self {
        Self { feature: Some(feature), ..Self::default() }
    }

    fn has_image(&self, name: &str) -> bool {
        match self.image_lookup {
            Some(lookup) => lookup(name),
            None => self.available_images.is_some_and(|list| list.iter().any(|item| item == name)),
        }
    }

    pub(crate) fn resolve_image(&self, name: String) -> Value {
        let available = !name.is_empty() && self.has_image(&name);
        Value::image(name, available)
    }

    fn geometry_type(&self) -> Option<&'static str> {
        self.feature.and_then(|f| f.geom_type)
    }
}

pub type CompoundFn = fn(&EvalCtx, &[Expr], &str) -> EvalResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}

impl CmpOp {
    pub fn name(self) -> &'static str {
        match self {
            CmpOp::Eq => "==",
            CmpOp::Ne => "!=",
            CmpOp::Lt => "<",
            CmpOp::Gt => ">",
            CmpOp::Le => "<=",
            CmpOp::Ge => ">=",
        }
    }

    pub(crate) fn accepts(self, order: std::cmp::Ordering) -> bool {
        match self {
            Self::Eq => order.is_eq(),
            Self::Ne => order.is_ne(),
            Self::Lt => order.is_lt(),
            Self::Gt => order.is_gt(),
            Self::Le => order.is_le(),
            Self::Ge => order.is_ge(),
        }
    }

    pub fn is_order(self) -> bool {
        !matches!(self, CmpOp::Eq | CmpOp::Ne)
    }
}

#[derive(Debug, Clone)]
pub struct FormatSection {
    pub content: Expr,
    pub scale: Option<Expr>,
    pub font: Option<Expr>,
    pub text_color: Option<Expr>,
    pub vertical_align: Option<Expr>,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub ty: Type,
    pub node: Node,
}

#[derive(Debug, Clone)]
pub struct Binding {
    pub expression: Arc<Expr>,
    pub referenced: bool,
}

#[derive(Debug, Clone)]
pub enum Node {
    Literal(Value),
    Compound {
        name: &'static str,
        evaluation: crate::compound::Evaluation,
        evaluator: crate::compound::Evaluator,
        args: Box<[Expr]>,
    },
    Assertion {
        args: Vec<Expr>,
        key: String,
    },
    Coercion {
        args: Vec<Expr>,
        key: String,
    },
    Let {
        bindings: Vec<Binding>,
        result: Box<Expr>,
    },
    Var {
        bound: Arc<Expr>,
        // Used only to describe a failure of the binding limit.
        name: Box<str>,
        key: String,
    },
    At {
        index: Box<Expr>,
        input: Box<Expr>,
        key: String,
    },
    In {
        needle: Box<Expr>,
        haystack: Box<Expr>,
        index: Option<Arc<LiteralIndex>>,
        key: String,
    },
    IndexOf {
        needle: Box<Expr>,
        haystack: Box<Expr>,
        from: Option<Box<Expr>>,
        index: Option<Arc<LiteralIndex>>,
        key: String,
    },
    Slice {
        input: Box<Expr>,
        begin: Box<Expr>,
        end: Option<Box<Expr>>,
        key: String,
    },
    Length {
        input: Box<Expr>,
        key: String,
    },
    Case {
        branches: Vec<(Expr, Expr)>,
        otherwise: Box<Expr>,
    },
    Match {
        input: Box<Expr>,
        cases: Cases,
        outputs: Vec<Expr>,
        otherwise: Box<Expr>,
    },
    Coalesce(Vec<Expr>),
    Step {
        input: Box<Expr>,
        labels: Vec<f64>,
        outputs: Vec<Expr>,
        key: String,
    },
    Interpolate(Arc<InterpolateNode>),
    Comparison {
        op: CmpOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        collator: Option<Box<Expr>>,
        key: String,
    },
    FixedCollator(Arc<Collator>),
    Collator {
        case_sensitive: Box<Expr>,
        diacritic_sensitive: Box<Expr>,
        locale: Option<Box<Expr>>,
    },
    Format(Vec<FormatSection>),
    NumberFormat {
        options_path: Box<str>,
        number: Box<Expr>,
        locale: Option<Box<Expr>>,
        currency: Option<Box<Expr>>,
        unit: Option<Box<Expr>>,
        min: Option<Box<Expr>>,
        max: Option<Box<Expr>>,
    },
    Image(Box<Expr>),
    GlobalState(String),
    Within(Arc<geometry::Within>),
    Distance {
        geometries: Vec<geometry::SimpleGeometry>,
        key: String,
    },
    Semiliteral(Vec<Expr>),
}

fn coalesce(args: &[Expr], ctx: &EvalCtx) -> EvalResult {
    let mut requested = None;
    for (i, arg) in args.iter().enumerate() {
        // Defer allocating an image until a candidate is available. Literal
        // names can stay borrowed even when needed for the final fallback.
        let first = if let Node::Image(expr) = &arg.node {
            let name = expr.eval_text(ctx)?;
            if name.is_empty() {
                continue;
            }
            if ctx.has_image(&name) {
                return Ok(Value::ResolvedImage(Arc::new(ResolvedImage { name: name.into_owned(), available: true })));
            }
            requested.get_or_insert(name)
        } else {
            match arg.evaluate(ctx)? {
                Value::Null => continue,
                Value::ResolvedImage(img) if !img.available => {
                    requested.get_or_insert_with(|| Cow::Owned(Arc::unwrap_or_clone(img).name))
                }
                value => return Ok(value),
            }
        };
        // A trailing null skips this fallback, as does an empty image name.
        if i + 1 == args.len() {
            return Ok(Value::str(first));
        }
    }
    Ok(Value::Null)
}

/// `match` branch labels, all numbers or all strings, sorted and unique, with the
/// position of their output.
impl Expr {
    pub fn literal(ty: Type, v: Value) -> Expr {
        Expr { ty, node: Node::Literal(v) }
    }

    /// Numeric operands are type-checked during parsing. Preserve NaN for a
    /// missing numeric value without applying the conversions of `to-number`.
    pub(crate) fn eval_number(&self, ctx: &EvalCtx) -> Result<f64, RuntimeError> {
        Ok(self.evaluate(ctx)?.as_f64().unwrap_or(f64::NAN))
    }

    /// Property names, delimiters and formatting options are often literal strings.
    pub(crate) fn eval_text(&self, ctx: &EvalCtx) -> Result<Cow<'_, str>, RuntimeError> {
        match &self.node {
            Node::Literal(Value::String(s)) => Ok(Cow::Borrowed(s)),
            Node::Compound { name, args, evaluator: crate::compound::Evaluator::Call(_, key), .. }
                if *name == "concat" =>
            {
                crate::compound::concat(ctx, args, key).map(Cow::Owned)
            }
            _ => Ok(Cow::Owned(self.evaluate(ctx)?.to_js_string())),
        }
    }

    pub(crate) fn each_child(&self, mut visit: impl FnMut(&Expr)) {
        let _ = self.try_each_child(|child| {
            visit(child);
            Some(())
        });
    }

    /// Visit immediate children in source order until the visitor returns None.
    /// Bindings are visited at their let expression, never through a var reference.
    pub(crate) fn try_each_child(&self, mut visit: impl FnMut(&Expr) -> Option<()>) -> Option<()> {
        // Keep the children of Let and Coalesce in sync with find_zoom_curve,
        // which visits them directly to preserve diagnostic priority.
        match &self.node {
            Node::Literal(_) | Node::Var { .. } | Node::GlobalState(_) | Node::Within(_) | Node::Distance { .. } => {}
            Node::Compound { args, .. } => args.iter().try_for_each(visit)?,
            Node::Assertion { args, .. }
            | Node::Coercion { args, .. }
            | Node::Coalesce(args)
            | Node::Semiliteral(args) => args.iter().try_for_each(visit)?,
            Node::Let { bindings, result } => {
                for binding in bindings {
                    visit(&binding.expression)?;
                }
                visit(result)?;
            }
            Node::At { index, input, .. } => {
                visit(index)?;
                visit(input)?;
            }
            Node::In { needle, haystack, .. } => {
                visit(needle)?;
                visit(haystack)?;
            }
            Node::IndexOf { needle, haystack, from, .. } => {
                visit(needle)?;
                visit(haystack)?;
                if let Some(e) = from {
                    visit(e)?;
                }
            }
            Node::Slice { input, begin, end, .. } => {
                visit(input)?;
                visit(begin)?;
                if let Some(e) = end {
                    visit(e)?;
                }
            }
            Node::Length { input, .. } => visit(input)?,
            Node::Case { branches, otherwise } => {
                for (t, o) in branches {
                    visit(t)?;
                    visit(o)?;
                }
                visit(otherwise)?;
            }
            Node::Match { input, outputs, otherwise, .. } => {
                visit(input)?;
                outputs.iter().try_for_each(&mut visit)?;
                visit(otherwise)?;
            }
            Node::Step { input, outputs, .. } => {
                visit(input)?;
                outputs.iter().try_for_each(visit)?;
            }
            Node::Interpolate(n) => {
                visit(&n.input)?;
                n.outputs.iter().try_for_each(visit)?;
            }
            Node::Comparison { lhs, rhs, collator, .. } => {
                visit(lhs)?;
                visit(rhs)?;
                if let Some(c) = collator {
                    visit(c)?;
                }
            }
            Node::FixedCollator(_) => {}
            Node::Collator { case_sensitive, diacritic_sensitive, locale } => {
                visit(case_sensitive)?;
                visit(diacritic_sensitive)?;
                if let Some(l) = locale {
                    visit(l)?;
                }
            }
            Node::Format(sections) => {
                for s in sections {
                    visit(&s.content)?;
                    for e in [&s.scale, &s.font, &s.text_color, &s.vertical_align].into_iter().flatten() {
                        visit(e)?;
                    }
                }
            }
            Node::NumberFormat { number, locale, currency, unit, min, max, .. } => {
                visit(number)?;
                for e in [locale, currency, unit, min, max].into_iter().flatten() {
                    visit(e)?;
                }
            }
            Node::Image(e) => visit(e)?,
        }
        Some(())
    }

    pub fn compound_name(&self) -> Option<&str> {
        if let Node::Compound { name, .. } = &self.node { Some(name) } else { None }
    }

    pub fn evaluate(&self, ctx: &EvalCtx) -> EvalResult {
        match &self.node {
            Node::Literal(v) => Ok(v.clone()),
            Node::Compound { evaluator, args, .. } => evaluator.evaluate(ctx, args),
            Node::Var { bound, name, key } => bindings::resolve(bound, ctx, name, key),
            Node::Let { bindings, result } => {
                let _scope = bindings::Scope::enter(bindings);
                result.evaluate(ctx)
            }
            Node::Assertion { args, key } => {
                for (i, a) in args.iter().enumerate() {
                    let v = a.evaluate(ctx)?;
                    let t = v.type_of();
                    if is_subtype(&self.ty, &t) {
                        return Ok(v);
                    } else if i == args.len() - 1 {
                        return Err(runtime_error(
                            format!("Expected value to be of type {}, but found {t} instead.", self.ty),
                            key,
                        ));
                    }
                }
                Err(runtime_error(format!("The {} assertion requires at least one value.", self.ty), key))
            }
            Node::Coercion { args, key } => self.eval_coercion(ctx, args, key),
            Node::At { index, input, key } => sequence::at(ctx, index, input, key),
            Node::In { needle, haystack, index, key } => {
                sequence::contains(ctx, needle, haystack, index.as_deref(), key)
            }
            Node::IndexOf { needle, haystack, from, index, key } => {
                sequence::index_of(ctx, needle, haystack, from.as_deref(), index.as_deref(), key)
            }
            Node::Slice { input, begin, end, key } => sequence::slice(ctx, input, begin, end.as_deref(), key),
            Node::Length { input, key } => sequence::length(ctx, input, key),
            Node::Case { branches, otherwise } => {
                for (test, out) in branches {
                    if test.evaluate(ctx)?.truthy() {
                        return out.evaluate(ctx);
                    }
                }
                otherwise.evaluate(ctx)
            }
            Node::Match { input, cases, outputs, otherwise } => {
                let v = input.evaluate(ctx)?;
                let found = match &v {
                    Value::Number(n) => cases.number(*n),
                    Value::String(s) => cases.string(s),
                    _ => None,
                };
                let out = found.map_or(&**otherwise, |i| &outputs[i]);
                out.evaluate(ctx)
            }
            Node::Coalesce(args) => coalesce(args, ctx),
            Node::Step { input, labels, outputs, key } => {
                if labels.len() == 1 {
                    return outputs[0].evaluate(ctx);
                }
                let v = input.eval_number(ctx)?;
                if v <= labels[0] {
                    return outputs[0].evaluate(ctx);
                }
                if v >= labels[labels.len() - 1] {
                    return outputs[labels.len() - 1].evaluate(ctx);
                }
                outputs[lower_stop_index(labels, v, key)?].evaluate(ctx)
            }
            Node::Interpolate(node) => node.evaluate(&self.ty, ctx),
            Node::Comparison { op, lhs, rhs, collator, key } => {
                let l = lhs.evaluate(ctx)?;
                let r = rhs.evaluate(ctx)?;
                let untyped = lhs.ty == Type::Value || rhs.ty == Type::Value;
                if op.is_order()
                    && untyped
                    && !matches!((&l, &r), (Value::Number(_), Value::Number(_)) | (Value::String(_), Value::String(_)))
                {
                    return Err(ordering_error(*op, &l, &r, key));
                }
                if let Some(c) = collator {
                    let both_strings = matches!((&l, &r), (Value::String(_), Value::String(_)));
                    if !(!op.is_order() && untyped && !both_strings) {
                        let Value::Collator(c) = c.evaluate(ctx)? else { return Ok(Value::Bool(false)) };
                        let ord = c.compare(l.as_str().unwrap_or(""), r.as_str().unwrap_or(""));
                        return Ok(Value::Bool(op.accepts(ord)));
                    }
                }
                Ok(Value::Bool(compare_values(*op, &l, &r)))
            }
            Node::FixedCollator(c) => Ok(Value::Collator(c.clone())),
            Node::Collator { case_sensitive, diacritic_sensitive, locale } => Ok(Value::Collator(Arc::new(Collator {
                case_sensitive: case_sensitive.evaluate(ctx)?.truthy(),
                diacritic_sensitive: diacritic_sensitive.evaluate(ctx)?.truthy(),
                locale: match locale {
                    Some(l) => Some(l.evaluate(ctx)?.to_js_string()),
                    None => None,
                },
            }))),
            Node::Format(sections) => {
                let mut out = Vec::with_capacity(sections.len());
                for s in sections {
                    let content = s.content.evaluate(ctx)?;
                    let vertical_align = match &s.vertical_align {
                        Some(e) => Some(e.evaluate(ctx)?.to_js_string()),
                        None => None,
                    };
                    if let Value::ResolvedImage(img) = content {
                        out.push(FormattedSection {
                            text: String::new(),
                            image: Some(img),
                            scale: None,
                            font_stack: None,
                            text_color: None,
                            vertical_align,
                        });
                        continue;
                    }
                    let scale = match &s.scale {
                        Some(e) => Some(e.eval_number(ctx)?),
                        None => None,
                    };
                    let font_stack = match &s.font {
                        Some(e) => Some(match e.evaluate(ctx)? {
                            Value::Array(a) => Value::join_text(&a, ","),
                            v => v.to_js_string(),
                        }),
                        None => None,
                    };
                    let text_color = match &s.text_color {
                        Some(e) => match e.evaluate(ctx)? {
                            Value::Color(c) => Some(c),
                            _ => None,
                        },
                        None => None,
                    };
                    out.push(FormattedSection {
                        text: content.to_js_string(),
                        image: None,
                        scale,
                        font_stack,
                        text_color,
                        vertical_align,
                    });
                }
                Ok(Value::Formatted(Arc::new(Formatted { sections: out })))
            }
            Node::NumberFormat { number, locale, currency, unit, min, max, options_path } => {
                let eval_precision = |e: &Option<Box<Expr>>| -> Result<Option<f64>, RuntimeError> {
                    e.as_ref().map(|e| e.eval_number(ctx)).transpose()
                };
                let locale = locale.as_deref().map(|e| e.eval_text(ctx)).transpose()?;
                let currency = currency.as_deref().map(|e| e.eval_text(ctx)).transpose()?;
                let unit = unit.as_deref().map(|e| e.eval_text(ctx)).transpose()?;
                let options = intl::NumberFormatOptions {
                    locale: locale.as_deref(),
                    currency: currency.as_deref(),
                    unit: unit.as_deref(),
                    min_fraction_digits: eval_precision(min)?,
                    max_fraction_digits: eval_precision(max)?,
                };
                options.validate_precision().map_err(|message| runtime_error(message, options_path))?;
                Ok(Value::str(&intl::format_number(number.eval_number(ctx)?, &options)))
            }
            Node::Image(e) => Ok(ctx.resolve_image(e.eval_text(ctx)?.into_owned())),
            Node::GlobalState(key) => {
                Ok(ctx.globals.global_state.as_ref().and_then(|s| s.get(key.as_str()).cloned()).unwrap_or(Value::Null))
            }
            Node::Within(polygons) => {
                Ok(Value::Bool(match (ctx.feature.and_then(|f| f.geometry.as_ref()), ctx.canonical) {
                    (Some(g), Some(c)) => polygons.contains(ctx.geometry_type(), g, c),
                    _ => false,
                }))
            }
            Node::Distance { geometries, key } => {
                Ok(Value::Number(match (ctx.feature.and_then(|f| f.geometry.as_ref()), ctx.canonical) {
                    (Some(g), Some(c)) => geometry::distance(ctx.geometry_type(), g, c, geometries)
                        .ok_or_else(|| runtime_error("A geometry is missing a point required by 'distance'.", key))?,
                    _ => f64::NAN,
                }))
            }
            Node::Semiliteral(items) => {
                Ok(Value::Array(Arc::new(items.iter().map(|e| e.evaluate(ctx)).collect::<Result<_, _>>()?)))
            }
        }
    }
}

#[cold]
fn ordering_error(op: CmpOp, lhs: &Value, rhs: &Value, key: &str) -> RuntimeError {
    runtime_error(
        format!(
            "Expected arguments for \"{}\" to be (string, string) or (number, number), but found ({}, {}) instead.",
            op.name(),
            lhs.type_of().kind(),
            rhs.type_of().kind()
        ),
        key,
    )
}

pub(crate) fn compare_values(op: CmpOp, left: &Value, right: &Value) -> bool {
    match op {
        CmpOp::Eq => left.strict_eq(right),
        CmpOp::Ne => !left.strict_eq(right),
        _ => match (left, right) {
            (Value::Number(a), Value::Number(b)) => a.partial_cmp(b).is_some_and(|order| op.accepts(order)),
            (Value::String(a), Value::String(b)) => {
                // ECMAScript orders strings by UTF-16 code units, including surrogate pairs.
                let order =
                    if a.is_ascii() && b.is_ascii() { a.cmp(b) } else { a.encode_utf16().cmp(b.encode_utf16()) };
                op.accepts(order)
            }
            _ => false,
        },
    }
}

#[cfg(test)]
mod traversal_tests {
    use super::*;

    #[test]
    fn stopping_in_a_match_arm_skips_later_arms_and_fallback() {
        let input = serde_json::json!(["match", ["get", "k"], "a", 1, "b", 2, 3]);
        let expr = crate::create_expression(&input, &serde_json::Value::Null, None).unwrap();
        let mut visited = 0;
        let result = expr.expr.try_each_child(|child| {
            visited += 1;
            (!matches!(child.node, Node::Literal(_))).then_some(())
        });
        assert_eq!(result, None);
        assert_eq!(visited, 2);
        let mut all = 0;
        expr.expr.each_child(|_| all += 1);
        assert_eq!(all, 4);
    }
}
