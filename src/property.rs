//! Evaluation of compiled style properties with camera and feature inputs.

use crate::function::LegacyFunction;
use crate::{CanonicalTileId, Dependencies, EvalCtx, Expression, Feature, Globals, Interpolation, Kind, Object, Value};
use std::sync::Arc;

const INITIAL_NUMBER_BUCKETS: usize = 8;
const MAX_NUMBER_BUCKETS: usize = 128;

#[derive(Debug, Clone)]
pub enum PropValue {
    Constant(Value),
    Expr(Arc<Expression>),
    /// A function declared using the older stop-table syntax.
    Function(Arc<LegacyFunction>),
}

impl PropValue {
    /// Evaluation inputs for constants, compiled expressions and legacy functions.
    pub fn dependencies(&self) -> Dependencies {
        match self {
            Self::Constant(_) => Dependencies::default(),
            Self::Expr(e) => e.dependencies(),
            Self::Function(f) if f.is_composite() => Dependencies::ZOOM | Dependencies::FEATURE_PROPERTIES,
            Self::Function(f) if f.is_zoom_dependent() => Dependencies::ZOOM,
            Self::Function(_) => Dependencies::FEATURE_PROPERTIES,
        }
    }

    /// Whether this is a constant or an expression classified as [`Kind::Constant`].
    /// Use [`Self::is_input_independent`] to check for additional runtime inputs.
    pub fn is_constant(&self) -> bool {
        matches!(self, PropValue::Constant(_)) || matches!(self, PropValue::Expr(e) if e.kind == Kind::Constant)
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
    pub fn evaluate(&self, ctx: &mut EvalCtx) -> Value {
        self.eval_at(ctx.globals.zoom, ctx.feature, |expr| expr.evaluate(ctx))
    }

    /// Sample the property at a distance along a line.
    pub fn eval_line_progress(&self, progress: f64, global_state: &Arc<Object>) -> Value {
        self.eval_at(f64::NAN, None, |expr| {
            expr.evaluate(&mut EvalCtx {
                globals: Globals {
                    zoom: f64::NAN,
                    line_progress: Some(progress),
                    global_state: Some(global_state.clone()),
                    ..Default::default()
                },
                ..Default::default()
            })
        })
    }

    /// Describe the zoom dependency and thresholds of the outer camera curve.
    pub fn curve(&self) -> (Kind, Vec<f64>, Option<Interpolation>) {
        match self {
            PropValue::Constant(_) => (Kind::Constant, vec![], None),
            PropValue::Expr(e) => (e.kind, e.zoom_stops.clone(), e.interpolation),
            PropValue::Function(f) => {
                let kind = match (f.is_zoom_dependent(), f.is_composite()) {
                    (_, true) => Kind::Composite,
                    (true, false) => Kind::Camera,
                    (false, _) => Kind::Source,
                };
                let (stops, interp) = f.zoom_curve();
                (kind, stops, interp)
            }
        }
    }

    /// Evaluate with camera or operator-specific globals and no feature.
    pub fn eval_globals(&self, globals: Globals) -> Value {
        self.evaluate(&mut EvalCtx { globals, ..Default::default() })
    }

    pub fn is_feature_constant(&self) -> bool {
        match self {
            PropValue::Constant(_) => true,
            PropValue::Expr(e) => e.is_feature_constant(),
            PropValue::Function(f) => f.is_zoom_dependent() && !f.is_composite(),
        }
    }

    /// Check whether evaluating requires the feature's coordinates.
    pub fn needs_geometry(&self) -> bool {
        matches!(self, PropValue::Expr(e) if e.needs_geometry())
    }

    pub fn eval(
        &self,
        zoom: f64,
        feature: Option<&Feature>,
        canonical: Option<CanonicalTileId>,
        global_state: &Arc<Object>,
    ) -> Value {
        self.eval_with_images(zoom, feature, canonical, global_state, None)
    }

    /// Evaluate with a borrowed image lookup, for example `Some(&|name| sprites.contains_key(name))`.
    pub fn eval_with_images(
        &self,
        zoom: f64,
        feature: Option<&Feature>,
        canonical: Option<CanonicalTileId>,
        global_state: &Arc<Object>,
        image_lookup: Option<&dyn Fn(&str) -> bool>,
    ) -> Value {
        self.eval_at(zoom, feature, |expr| {
            expr.evaluate(&mut EvalCtx {
                globals: Globals { zoom, global_state: Some(global_state.clone()), ..Default::default() },
                feature,
                canonical,
                image_lookup,
                ..Default::default()
            })
        })
    }

    // Only expressions need a context. Keep global-state clones off the constant path.
    fn eval_at(&self, zoom: f64, feature: Option<&Feature>, evaluate: impl FnOnce(&Expression) -> Value) -> Value {
        match self {
            Self::Constant(value) => value.clone(),
            Self::Expr(expression) => evaluate(expression),
            Self::Function(function) => function.evaluate(zoom, feature),
        }
    }
}

/// Numeric evaluation for one property over a sequence of features.
/// The evaluator owns a bounded cache, separate from the compiled expression.
pub struct NumberEvaluator<'a> {
    property: &'a PropValue,
    input: Option<&'a NumberInput>,
    curve: Option<Curve<'a>>,
    results: Vec<[Option<NumberResult>; 2]>,
    specialization: Specialization<'a>,
}

enum Specialization<'a> {
    Disabled,
    Pending(f64),
    Ready(Box<NumberProgram<'a>>),
}

struct NumberProgram<'a> {
    expression: crate::PreparedExpression<'a>,
    bindings: crate::PreparedBindings,
}

#[derive(Clone, Copy)]
struct NumberResult {
    zoom: u64,
    input: u64,
    value: f64,
}

fn result_index(input: u64, zoom: u64) -> usize {
    let hash = (input ^ zoom.rotate_left(17)).wrapping_mul(0x9e3779b97f4a7c15);
    (hash >> 57) as usize
}

#[cold]
#[inline(never)]
fn grow_number_cache(results: &mut Vec<[Option<NumberResult>; 2]>) {
    results.resize(MAX_NUMBER_BUCKETS, [None; 2]);
    for old_index in 0..INITIAL_NUMBER_BUCKETS {
        let entries = std::mem::take(&mut results[old_index]);
        // An entry's new index has the same low bits as its old index, so
        // it cannot move into another bucket that still needs to be visited.
        for entry in entries.into_iter().rev().flatten() {
            let index = result_index(entry.input, entry.zoom) & (results.len() - 1);
            results[index] = [Some(entry), results[index][0]];
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct NumberInput {
    key: Arc<str>,
    direct: bool,
    zoom: bool,
    curve: Option<Arc<crate::expression::InterpolateNode>>,
}

// The outer cache remains keyed by exact zoom. On misses within a stop
// interval only the factor changes, so keep a second, bounded table of
// endpoint values. Both tables belong to a single property scan.
struct Curve<'a> {
    node: &'a crate::expression::InterpolateNode,
    pairs: Vec<Option<Endpoints>>,
    last: f64,
    interval: Option<(usize, f64)>,
}

#[derive(Clone, Copy)]
struct Endpoints {
    input: u64,
    interval: usize,
    values: [f64; 2],
}

impl<'a> Curve<'a> {
    fn new(node: &'a crate::expression::InterpolateNode) -> Self {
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

impl NumberInput {
    fn curve(e: &Expression, zoom_reads: usize) -> Option<Arc<crate::expression::InterpolateNode>> {
        // The key walk includes all let bindings. The input of the curve
        // must account for the only zoom read in the entire expression.
        if zoom_reads != 1 {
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
        let mut zoom_reads = 0;
        e.visit_inputs(
            &mut |key| {
                multiple |= input.get_or_insert_with(|| key.clone()) != key;
            },
            &mut |deps| zoom_reads += usize::from(deps.contains(Dependencies::ZOOM)),
        )?;
        if multiple {
            return None;
        }
        // A numeric property written as ["get", "key"] has a type assertion.
        // Keep conversions, fallbacks and explicit object arguments on their
        // normal path.
        let direct = matches!(&e.expr.node, crate::Node::Assertion { args, .. }
            if matches!(args.as_slice(), [crate::Expr { node: crate::Node::Compound { name, args, .. }, .. }]
                if *name == "get" && args.len() == 1));
        Some(Self { key: input?, direct, curve: Self::curve(e, zoom_reads), zoom: deps.contains(Dependencies::ZOOM) })
    }
}

impl PropValue {
    /// Prepare numeric evaluations. A fixed-key numeric read can bypass the VM.
    /// More complex expressions of one numeric attribute and zoom can reuse
    /// results. Other inputs still use [`PropValue::eval`].
    pub fn number_evaluator(&self) -> NumberEvaluator<'_> {
        let input = match self {
            Self::Expr(e) => e.number_input.as_deref(),
            _ => None,
        };
        let curve = input.and_then(|i| i.curve.as_deref()).map(Curve::new);
        NumberEvaluator { property: self, input, curve, results: Vec::new(), specialization: Specialization::Disabled }
    }

    /// Compile on the first evaluation at this zoom that needs the expression
    /// after checking the numeric caches. Other zooms still use the
    /// original expression. Numeric input and endpoint caches work at every zoom.
    pub fn number_evaluator_at_zoom(&self, zoom: f64) -> NumberEvaluator<'_> {
        let mut scan = self.number_evaluator();
        if zoom.is_finite() && matches!(self, Self::Expr(e) if e.kind == Kind::Composite) {
            scan.specialization = Specialization::Pending(zoom);
        }
        scan
    }
}

impl<'a> Specialization<'a> {
    fn eval(
        &mut self,
        property: &'a PropValue,
        zoom: f64,
        feature: &Feature,
        canonical: Option<CanonicalTileId>,
        global_state: &Arc<Object>,
    ) -> Option<f64> {
        // Direct reads and cached endpoints never reach this fallback.
        // Consume the request even if lowering fails, but only at its own zoom.
        if let Specialization::Pending(z) = *self
            && z.to_bits() == zoom.to_bits()
        {
            let PropValue::Expr(expr) = property else { unreachable!() };
            let expression = expr.prepare_zoom(zoom);
            *self = if expression.program.is_some() {
                Specialization::Ready(Box::new(NumberProgram { expression, bindings: Default::default() }))
            } else {
                Specialization::Disabled
            };
        }
        let Specialization::Ready(program) = self else {
            return property.eval(zoom, Some(feature), canonical, global_state).as_f64();
        };
        let ctx = EvalCtx {
            feature: Some(feature),
            canonical,
            globals: Globals { zoom, global_state: Some(global_state.clone()), ..Default::default() },
            ..Default::default()
        };
        program.expression.evaluate_with_defaults(&ctx, Some(&mut program.bindings)).as_f64()
    }
}

impl NumberEvaluator<'_> {
    /// Equivalent to evaluating the property on this feature and calling
    /// [`Value::as_f64`] on its result, including property defaults.
    pub fn eval(
        &mut self,
        zoom: f64,
        feature: &Feature,
        canonical: Option<CanonicalTileId>,
        global_state: &Arc<Object>,
    ) -> Option<f64> {
        let mut evaluate = || self.specialization.eval(self.property, zoom, feature, canonical, global_state);
        let Some(input) = self.input else {
            return evaluate();
        };
        let Some(Value::Number(n)) = feature.properties.get(&input.key) else {
            return evaluate();
        };
        if input.direct && !n.is_nan() {
            return Some(*n);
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
        let value = self.miss(zoom, bits, feature, canonical, global_state)?;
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
    fn miss(
        &mut self,
        zoom: f64,
        bits: u64,
        feature: &Feature,
        canonical: Option<CanonicalTileId>,
        global_state: &Arc<Object>,
    ) -> Option<f64> {
        let mut evaluate = || self.specialization.eval(self.property, zoom, feature, canonical, global_state);
        let value = if let Some(c) = &mut self.curve
            && let Some((i, t)) = c.select(zoom)
        {
            let Some([lo, hi]) = c.endpoints(bits, i, self.results.len(), || {
                let PropValue::Expr(e) = self.property else { unreachable!() };
                e.expr.numeric_endpoints(
                    &EvalCtx {
                        feature: Some(feature),
                        canonical,
                        globals: Globals {
                            zoom,
                            global_state: Some(e.global_state.as_ref().unwrap_or(global_state).clone()),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    i,
                )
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
        let expr = crate::create_expression(
            &json!(["interpolate", ["linear"], ["zoom"], 1, 0, 3, ["number", ["get", "v"]]]),
            &json!({"type":"number","default":13}),
            None,
        )
        .unwrap();
        let p = PropValue::Expr(Arc::new(expr));
        let mut scan = p.number_evaluator_at_zoom(2.);
        let other = p.number_evaluator();
        assert!(std::ptr::eq(scan.input.unwrap(), other.input.unwrap()));
        let state = Arc::new(Object::default());
        let Value::Object(props) = Value::from_json(&json!({"v": 8})) else { unreachable!() };
        let f = Feature { properties: crate::Properties::Object(props), ..Default::default() };
        assert_eq!(scan.eval(2., &f, None, &state), Some(4.));
        assert_eq!(scan.eval(2., &f, None, &state), Some(4.));
        assert!(other.results.is_empty());
        let missing = Feature::default();
        assert_eq!(scan.eval(4., &missing, None, &state), Some(13.));
        assert!(matches!(scan.specialization, Specialization::Pending(_)));
        assert_eq!(scan.eval(2., &missing, None, &state), Some(13.));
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
