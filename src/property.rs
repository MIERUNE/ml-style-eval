//! Evaluation of compiled style properties with camera and feature inputs.

use crate::function::LegacyFunction;
use crate::{Dependencies, EvalContext, Expression, Interpolation, Kind, Value};
use alloc::{borrow::Cow, sync::Arc};
#[cfg(any(test, feature = "renderer"))]
use alloc::{boxed::Box, vec::Vec};

#[cfg(any(test, feature = "renderer"))]
const INITIAL_NUMBER_BUCKETS: usize = 8;
#[cfg(any(test, feature = "renderer"))]
const MAX_NUMBER_BUCKETS: usize = 128;

/// Zoom metadata for a compiled property. The stops describe the zoom axis,
/// independently of any feature lookup performed at each stop.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ZoomCurve<'a> {
    /// Classification by feature and zoom dependence.
    pub kind: Kind,
    /// Zoom thresholds, borrowed from expressions or extracted from legacy functions.
    pub stops: Cow<'a, [f64]>,
    /// GL JS interpolation metadata for blending values sampled at zoom stops.
    /// Legacy composite functions report linear blending even when direct
    /// evaluation between the stops uses an exponential base.
    pub interpolation: Option<Interpolation>,
}

/// A compiled property. Use [`Self::evaluate`] for the effective value and
/// [`Self::as_expression`] to inspect an expression without cloning it.
///
/// Constants and expressions can be supplied via [`From`].
#[derive(Debug, Clone)]
pub struct PropValue(pub(crate) PropertyRepr);

#[derive(Debug, Clone)]
pub(crate) enum PropertyRepr {
    Constant(Value),
    Expr(Arc<Expression>),
    /// A function declared using the older stop-table syntax.
    Function(Arc<LegacyFunction>),
}

impl From<Value> for PropValue {
    fn from(value: Value) -> Self {
        Self(PropertyRepr::Constant(value))
    }
}

impl From<Expression> for PropValue {
    fn from(expr: Expression) -> Self {
        Self::from(Arc::new(expr))
    }
}

impl From<Arc<Expression>> for PropValue {
    fn from(expr: Arc<Expression>) -> Self {
        Self(PropertyRepr::Expr(expr))
    }
}

impl PropValue {
    pub(crate) fn from_legacy(function: Arc<LegacyFunction>) -> Self {
        // Empty camera tables always evaluate to their fallback. Exposing one
        // as a curve would leave size interpolation without a single endpoint.
        if let Some(value) = function.empty_camera_default() {
            return Self::from(value.clone());
        }
        Self(PropertyRepr::Function(function))
    }

    /// Borrow a stored value, including a literal default. An expression can
    /// be [`constant`](Self::is_constant) without storing a literal.
    pub fn as_literal(&self) -> Option<&Value> {
        match &self.0 {
            PropertyRepr::Constant(value) => Some(value),
            _ => None,
        }
    }

    /// Borrow the compiled expression, if present.
    pub fn as_expression(&self) -> Option<&Expression> {
        match &self.0 {
            PropertyRepr::Expr(expr) => Some(expr),
            _ => None,
        }
    }

    /// Borrow a function written in legacy stop-table syntax, if present.
    #[cfg(test)]
    pub(crate) fn as_legacy_function(&self) -> Option<&LegacyFunction> {
        match &self.0 {
            PropertyRepr::Function(function) => Some(function),
            _ => None,
        }
    }

    /// Evaluation inputs for constants, compiled expressions and legacy functions.
    pub fn dependencies(&self) -> Dependencies {
        match &self.0 {
            PropertyRepr::Constant(_) => Dependencies::default(),
            PropertyRepr::Expr(e) => e.dependencies(),
            PropertyRepr::Function(f) if f.is_composite() => Dependencies::ZOOM | Dependencies::FEATURE_PROPERTIES,
            PropertyRepr::Function(f) if f.is_zoom_dependent() => Dependencies::ZOOM,
            PropertyRepr::Function(_) => Dependencies::FEATURE_PROPERTIES,
        }
    }

    /// Whether this is a constant or an expression classified as [`Kind::Constant`].
    /// Use [`Self::is_input_independent`] to check for additional runtime inputs.
    pub fn is_constant(&self) -> bool {
        matches!(&self.0, PropertyRepr::Constant(_)) || self.as_expression().is_some_and(|e| e.kind == Kind::Constant)
    }

    /// True if no external evaluation inputs are required, including image availability.
    /// This does not guarantee successful evaluation or stable object identity.
    pub fn is_input_independent(&self) -> bool {
        self.dependencies().is_empty()
    }

    /// Whether the property can be evaluated without the current zoom.
    pub fn is_zoom_constant(&self) -> bool {
        !self.dependencies().contains(Dependencies::ZOOM)
    }

    /// Evaluate with all runtime inputs, including feature state and image availability.
    /// Expressions apply the same defaults as [`Expression::evaluate`].
    pub fn evaluate(&self, ctx: &EvalContext) -> Value {
        match &self.0 {
            PropertyRepr::Constant(value) => value.clone(),
            PropertyRepr::Expr(expression) => expression.evaluate(ctx),
            PropertyRepr::Function(function) => function.evaluate(ctx),
        }
    }

    /// Return the raw expression result or its runtime error before default substitution.
    /// Constants and legacy functions return their normal values, including any
    /// fallback selected by the legacy function itself.
    pub fn try_evaluate(&self, ctx: &EvalContext) -> Result<Value, crate::RuntimeError> {
        match &self.0 {
            PropertyRepr::Expr(expression) => expression.try_evaluate(ctx),
            PropertyRepr::Constant(value) => Ok(value.clone()),
            PropertyRepr::Function(function) => Ok(function.evaluate(ctx)),
        }
    }

    /// Describe the zoom dependency and thresholds of the outer camera curve.
    /// Expressions borrow the compiled stops. Legacy functions extract them from the stop table.
    ///
    /// For legacy composite functions, the curve describes linear blending of
    /// stop samples for GL JS symbol sizing. [`Self::evaluate`] uses the declared
    /// base directly. With base 2 and stops at zooms 0 and 2, the upper stop
    /// has weight 1/2 at zoom 1 for rendering and 1/3 for direct evaluation.
    pub fn curve(&self) -> ZoomCurve<'_> {
        let (kind, stops, interpolation): (_, Cow<'_, [f64]>, _) = match &self.0 {
            PropertyRepr::Constant(_) => (Kind::Constant, Cow::Borrowed(&[]), None),
            PropertyRepr::Expr(e) => (e.kind(), Cow::Borrowed(e.zoom_stops()), e.interpolation()),
            PropertyRepr::Function(f) => {
                let kind = match (f.is_zoom_dependent(), f.is_composite()) {
                    (_, true) => Kind::Composite,
                    (true, false) => Kind::Camera,
                    (false, _) => Kind::Source,
                };
                let (stops, interp) = f.zoom_curve();
                (kind, Cow::Owned(stops), interp)
            }
        };
        ZoomCurve { kind, stops, interpolation }
    }

    /// Whether the property can be evaluated independently of the feature.
    pub fn is_feature_constant(&self) -> bool {
        match &self.0 {
            PropertyRepr::Constant(_) => true,
            PropertyRepr::Expr(e) => e.is_feature_constant(),
            PropertyRepr::Function(f) => f.is_zoom_dependent() && !f.is_composite(),
        }
    }

    /// Check whether evaluating requires the feature's coordinates.
    pub fn needs_geometry(&self) -> bool {
        self.as_expression().is_some_and(Expression::needs_geometry)
    }
}

/// Numeric evaluation for one property over a sequence of features.
/// The evaluator owns a bounded cache, separate from the compiled expression.
#[cfg(any(test, feature = "renderer"))]
pub struct NumberEvaluator<'a> {
    property: &'a PropValue,
    input: Option<&'a NumberInput>,
    curve: Option<Curve<'a>>,
    results: Vec<[Option<NumberResult>; 2]>,
    specialization: Specialization<'a>,
}

#[cfg(any(test, feature = "renderer"))]
enum Specialization<'a> {
    Disabled,
    Pending(f64),
    Ready(Box<NumberProgram<'a>>),
}

#[cfg(any(test, feature = "renderer"))]
struct NumberProgram<'a> {
    expression: crate::PreparedExpression<'a>,
    bindings: crate::PreparedBindings,
}

#[derive(Clone, Copy)]
#[cfg(any(test, feature = "renderer"))]
struct NumberResult {
    zoom: u64,
    input: u64,
    value: f64,
}

#[cfg(any(test, feature = "renderer"))]
fn result_index(input: u64, zoom: u64) -> usize {
    let hash = (input ^ zoom.rotate_left(17)).wrapping_mul(0x9e3779b97f4a7c15);
    (hash >> 57) as usize
}

#[cold]
#[inline(never)]
#[cfg(any(test, feature = "renderer"))]
fn grow_number_cache(results: &mut Vec<[Option<NumberResult>; 2]>) {
    results.resize(MAX_NUMBER_BUCKETS, [None; 2]);
    for old_index in 0..INITIAL_NUMBER_BUCKETS {
        let entries = core::mem::take(&mut results[old_index]);
        // An entry's new index has the same low bits as its old index, so
        // it cannot move into another bucket that still needs to be visited.
        for entry in entries.into_iter().rev().flatten() {
            let index = result_index(entry.input, entry.zoom) & (results.len() - 1);
            results[index] = [Some(entry), results[index][0]];
        }
    }
}

#[derive(Debug, Clone)]
#[cfg(any(test, feature = "renderer", feature = "archive"))]
pub(super) struct NumberInput {
    key: Arc<str>,
    direct: bool,
    zoom: bool,
    curve: Option<Arc<crate::expr::InterpolateNode>>,
}

// The outer cache remains keyed by exact zoom. On misses within a stop
// interval only the factor changes, so keep a second, bounded table of
// endpoint values. Both tables belong to a single property scan.
#[cfg(any(test, feature = "renderer"))]
struct Curve<'a> {
    node: &'a crate::expr::InterpolateNode,
    pairs: Vec<Option<Endpoints>>,
    last: f64,
    interval: Option<(usize, f64)>,
}

#[derive(Clone, Copy)]
#[cfg(any(test, feature = "renderer"))]
struct Endpoints {
    input: u64,
    interval: usize,
    values: [f64; 2],
}

#[cfg(any(test, feature = "renderer"))]
impl<'a> Curve<'a> {
    fn new(node: &'a crate::expr::InterpolateNode) -> Self {
        Self { pairs: vec![], node, last: f64::NAN, interval: None }
    }

    fn select(&mut self, z: f64) -> Option<(usize, f64)> {
        if self.last.to_bits() != z.to_bits() {
            let labels = &self.node.labels;
            self.last = z;
            self.interval = if z > labels[0] && z < labels[labels.len() - 1] {
                let i = labels.partition_point(|v| *v <= z) - 1;
                Some((i, self.node.factor(z, i)))
            } else {
                None
            };
        }
        self.interval
    }

    fn endpoints(
        &mut self,
        input: u64,
        interval: usize,
        capacity: usize,
        compute: impl FnOnce() -> Option<[f64; 2]>,
    ) -> Option<[f64; 2]> {
        // Follow the outer table's growth so short scans stay small.
        if self.pairs.len() < capacity {
            self.pairs.resize(capacity, None);
        }
        let pos = (input.wrapping_mul(0x9e3779b97f4a7c15) >> 57) as usize & (capacity - 1);
        if let Some(entry) = self.pairs[pos]
            && entry.input == input
            && entry.interval == interval
        {
            return Some(entry.values);
        }
        let values = compute()?;
        self.pairs[pos] = Some(Endpoints { input, interval, values });
        Some(values)
    }
}

#[cfg(any(test, feature = "renderer", feature = "archive"))]
impl NumberInput {
    fn curve(e: &Expression) -> Option<Arc<crate::expr::InterpolateNode>> {
        if !e.single_zoom_read {
            return None;
        }
        let mut root = &e.expr;
        while let crate::Node::Let { result, .. } = &root.node {
            root = result;
        }
        let crate::Node::Interpolate(n) = &root.node else { return None };
        if n.input.compound_name() != Some("zoom") {
            return None;
        }
        Some(n.clone())
    }

    pub(super) fn new(e: &Expression) -> Option<Self> {
        let deps = e.dependencies();
        if e.expr.ty != crate::Type::Number || !(Dependencies::FEATURE_PROPERTIES | Dependencies::ZOOM).contains(deps) {
            return None;
        }
        let mut input = None;
        let mut multiple = false;
        e.visit_property_keys(&mut |key| {
            multiple |= input.get_or_insert_with(|| key.clone()) != key;
        })?;
        if multiple {
            return None;
        }
        // A numeric property written as ["get", "key"] has a type assertion.
        // Keep conversions, fallbacks and explicit object arguments on their
        // normal path.
        let direct = matches!(&e.expr.node, crate::Node::Assertion { args, .. }
            if matches!(args.as_slice(), [crate::Expr { node: crate::Node::Compound { name, args, .. }, .. }]
                if *name == "get" && args.len() == 1));
        Some(Self { key: input?, direct, curve: Self::curve(e), zoom: deps.contains(Dependencies::ZOOM) })
    }
}

impl PropValue {
    /// Prepare numeric evaluations. A fixed-key numeric read can bypass the VM.
    /// More complex expressions of one numeric attribute and zoom can reuse
    /// results. Other inputs still use [`PropValue::evaluate`].
    #[cfg(any(test, feature = "renderer"))]
    pub fn number_evaluator(&self) -> NumberEvaluator<'_> {
        let input = self.as_expression().and_then(|e| e.number_input.as_deref());
        let curve = input.and_then(|i| i.curve.as_deref()).map(Curve::new);
        NumberEvaluator { property: self, input, curve, results: Vec::new(), specialization: Specialization::Disabled }
    }

    /// Compile on the first evaluation at this zoom that needs the expression
    /// after checking the numeric caches. Other zooms still use the
    /// original expression. Numeric input and endpoint caches work at every zoom.
    #[cfg(any(test, feature = "renderer"))]
    pub fn number_evaluator_at_zoom(&self, zoom: f64) -> NumberEvaluator<'_> {
        let mut scan = self.number_evaluator();
        if zoom.is_finite() && matches!(&self.0, PropertyRepr::Expr(e) if e.kind == Kind::Composite) {
            scan.specialization = Specialization::Pending(zoom);
        }
        scan
    }
}

#[cfg(any(test, feature = "renderer"))]
impl<'a> Specialization<'a> {
    fn eval(&mut self, property: &'a PropValue, ctx: &EvalContext) -> Option<f64> {
        let zoom = ctx.environment.globals.zoom;
        // Direct reads and cached endpoints never reach this fallback.
        // Consume the request even if lowering fails, but only at its own zoom.
        if let Specialization::Pending(z) = *self
            && z.to_bits() == zoom.to_bits()
        {
            let expr = property.as_expression().expect("only expressions can be specialized");
            let expression = expr.prepare_zoom(zoom);
            *self = if expression.program.is_some() {
                Specialization::Ready(Box::new(NumberProgram { expression, bindings: Default::default() }))
            } else {
                Specialization::Disabled
            };
        }
        let Specialization::Ready(program) = self else {
            return property.evaluate(ctx).as_f64();
        };
        program.expression.evaluate_with_defaults(ctx, Some(&mut program.bindings)).as_f64()
    }
}

#[cfg(any(test, feature = "renderer"))]
impl NumberEvaluator<'_> {
    /// Equivalent to calling [PropValue::evaluate] with this context and
    /// extracting the number with [Value::as_f64], including property defaults.
    pub fn evaluate(&mut self, ctx: &EvalContext) -> Option<f64> {
        let zoom = ctx.environment.globals.zoom;
        let mut evaluate = || self.specialization.eval(self.property, ctx);
        let (Some(input), Some(feature)) = (self.input, ctx.feature) else {
            return evaluate();
        };
        let Some(crate::PropertyRef::Number(n)) = feature.properties.get(&input.key) else {
            return evaluate();
        };
        if input.direct && !n.is_nan() {
            return Some(n);
        }
        // Preserve signed zero and the actual zoom, including fractional stops.
        let z = if input.zoom { zoom.to_bits() } else { 0 };
        let bits = n.to_bits();
        if self.results.is_empty() {
            self.results.resize(INITIAL_NUMBER_BUCKETS, [None; 2]);
        }
        let index = result_index(bits, z);
        let slot = index & (self.results.len() - 1);
        let bucket = &self.results[slot];
        for entry in bucket.iter().flatten() {
            if entry.zoom == z && entry.input == bits {
                return Some(entry.value);
            }
        }
        let value = self.miss(ctx, bits)?;
        if self.results[slot][1].is_some() && self.results.len() == INITIAL_NUMBER_BUCKETS {
            grow_number_cache(&mut self.results);
        }
        let slot = index & (self.results.len() - 1);
        let entry = NumberResult { zoom: z, input: bits, value };
        self.results[slot] = [Some(entry), self.results[slot][0]];
        Some(value)
    }

    // Keep the endpoint evaluation context off the WASM stack on cache hits.
    #[inline(never)]
    fn miss(&mut self, ctx: &EvalContext, bits: u64) -> Option<f64> {
        let zoom = ctx.environment.globals.zoom;
        let mut evaluate = || self.specialization.eval(self.property, ctx);
        let value = if let Some(c) = &mut self.curve
            && let Some((i, t)) = c.select(zoom)
        {
            let Some([lo, hi]) = c.endpoints(bits, i, self.results.len(), || {
                let e = self.property.as_expression().expect("only expressions have numeric inputs");
                e.with_bound_state(ctx, |ctx| e.expr.numeric_endpoints(ctx, i))
            }) else {
                return evaluate();
            };
            let r = lo + t * (hi - lo);
            if r.is_nan() { evaluate()? } else { r }
        } else {
            evaluate()?
        };
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_scans_share_analysis_but_only_specialize_on_demand() {
        use serde_json::json;
        let expr = crate::compile_expression(
            &json!(["interpolate", ["linear"], ["zoom"], 1, 0, 3, ["number", ["get", "v"]]]),
            &json!({"type":"number","default":13}),
            None,
        )
        .unwrap();
        let p = PropValue::from(expr);
        let mut scan = p.number_evaluator_at_zoom(2.);
        let other = p.number_evaluator();
        assert!(core::ptr::eq(scan.input.unwrap(), other.input.unwrap()));
        use crate::Feature;
        let Value::Object(props) = Value::from_json(&json!({"v": 8})) else { unreachable!() };
        let f = Feature { properties: crate::Properties::Object(props), ..Default::default() };
        assert_eq!(scan.evaluate(&EvalContext::at_zoom(2.).with_feature(&f)), Some(4.));
        assert_eq!(scan.evaluate(&EvalContext::at_zoom(2.).with_feature(&f)), Some(4.));
        assert!(other.results.is_empty());
        let missing = Feature::default();
        assert_eq!(scan.evaluate(&EvalContext::at_zoom(4.).with_feature(&missing)), Some(13.));
        assert!(matches!(scan.specialization, Specialization::Pending(_)));
        assert_eq!(scan.evaluate(&EvalContext::at_zoom(2.).with_feature(&missing)), Some(13.));
        assert!(matches!(scan.specialization, Specialization::Ready(_)));
    }

    #[test]
    fn number_cache_growth_keeps_entries_reachable() {
        let mut results = vec![[None; 2]; INITIAL_NUMBER_BUCKETS];
        let mut original = Vec::new();
        for value in 0..64 {
            let input = f64::from(value).to_bits();
            let zoom = 3.5_f64.to_bits();
            let index = result_index(input, zoom) & (results.len() - 1);
            if results[index][1].is_none() {
                let entry = NumberResult { input, zoom, value: f64::from(value) };
                results[index] = [Some(entry), results[index][0]];
                original.push(entry);
            }
        }

        grow_number_cache(&mut results);
        assert_eq!(results.len(), MAX_NUMBER_BUCKETS);
        assert_eq!(results.iter().flatten().flatten().count(), original.len());
        for entry in original {
            let index = result_index(entry.input, entry.zoom) & (results.len() - 1);
            assert!(results[index].iter().flatten().any(|e| e.input == entry.input && e.zoom == entry.zoom));
        }
    }
}

#[cfg(feature = "archive")]
wrapper!(PropValue);

#[cfg(feature = "archive")]
variants!(PropertyRepr {
    0 => Constant(a),
    1 => Expr(a),
    2 => Function(a),
});

#[cfg(feature = "archive")]
record!(NumberInput { key, direct, zoom, curve });
