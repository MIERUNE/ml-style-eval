//! Parse MapLibre styles and evaluate their typed expressions.
//!
//! Use [`style::Document`] for a complete style or [`style::StyleCompiler`] to compile layer declarations.
//! For a single expression, compile the JSON once and supply an [`EvalCtx`] for each evaluation.
//!
//! ```
//! use ml_style_eval::{EvalCtx, compile_expression};
//! use serde_json::json;
//!
//! let expr = compile_expression(&json!(["+", ["zoom"], 1]), &json!({"type": "number"}), None)?;
//! assert_eq!(expr.evaluate(&EvalCtx::at_zoom(12.)).as_f64(), Some(13.));
//! # Ok::<(), ml_style_eval::ParseErrors>(())
//! ```
//!
//! [`Expression::evaluate`] applies the default on failure. [`Expression::try_evaluate`]
//! returns the runtime error. See [`analysis`] for input dependencies and [`plan`]
//! for evaluating batches of filters and properties.

// Run the Markdown examples without making the guides part of the public rustdoc.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

#[cfg(doctest)]
#[doc = include_str!("../docs/usage.md")]
struct UsageExamples;

pub mod color;
mod compiler;
mod constraints;
mod dependencies;
mod errors;
/// Reusable plans and worker-local scans for filters, properties and layers.
pub mod plan {
    pub use crate::compiler::fused::{FilterPlan, FilterScan};
    pub use crate::style::batch::{LayerPlan, LayerScan, PropertyPlan, PropertyScan};
}

/// Expression metadata and conservative constraints for selecting input data.
pub mod analysis {
    pub use crate::property::ZoomCurve;

    /// A required property comparison for a matching feature.
    #[derive(Debug, Clone, Copy)]
    #[non_exhaustive]
    pub struct FilterEquality<'a> {
        /// Feature property to look up.
        pub key: &'a str,
        /// Literal required by the equality.
        pub value: &'a crate::Value,
        /// Whether the equality alone determines the filter result.
        pub exact: bool,
    }

    /// Feature inputs sufficient to reuse a filter result at fixed globals and zoom.
    #[derive(Debug, Clone, PartialEq, Eq)]
    #[non_exhaustive]
    pub struct FilterInputs {
        /// Literal feature property reads in traversal order. Names can repeat.
        pub properties: Vec<std::sync::Arc<str>>,
        /// Whether to include the geometry type in the cache key.
        pub geometry_type: bool,
    }

    pub use crate::compiler::{ExecutionPath, ExpressionInfo};
    pub use crate::constraints::FilterConstraints;
    pub use crate::dependencies::Dependencies;
    pub use crate::property_keys::PropertyKeys;
}

use analysis::{Dependencies, FilterConstraints, PropertyKeys};
pub use compiler::fused::{
    FilterBatch, FilterResult, FilterSet, FilterSlot, LineBatch, LineProgram, LineValues, PartialLinePlan,
    PartialLineProgram,
};
pub use convert::{convert_function, convert_token_string};
pub use errors::{Errors, ParseErrors};
use function::LegacyFunction;
pub use intl::Collator;
/// Internal test and benchmark controls. Outside the crate's SemVer guarantees.
#[cfg(any(feature = "internal-verify-vm", feature = "internal-testing"))]
#[doc(hidden)]
pub mod internal_testing {
    pub use crate::compiler::counts;
    #[cfg(feature = "internal-testing")]
    pub use crate::compiler::{
        MODE, VM_ENABLED,
        fused::{FILTERS, FUSION, PAINT},
        tile_inputs::STRATEGY,
    };
}
mod compound;
mod convert;
mod expression;
mod filter;
mod function;
mod geometry;
mod global_state;
pub use global_state::GlobalState;
#[doc(hidden)]
mod hash;
mod intl;
mod spec;
use spec::Spec;

macro_rules! property_enum {
    ($name:ident { $($variant:ident => $value:literal,)* }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        #[doc = concat!("Allowed Style Spec values for `", stringify!($name), "`.")]
        pub enum $name { $(#[doc = concat!("`", $value, "`")] $variant,)* }

        impl $name {
            /// Parse an exact Style Spec string, returning `None` for unknown values.
            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    $($value => Some(Self::$variant),)*
                    _ => None,
                }
            }

            /// Return the spelling used in style JSON.
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $value,)* }
            }
        }
    };
}

mod keys;
mod parse;
mod property;
mod property_keys;
pub mod source;
pub mod style;
mod types;
pub mod value;

/// JavaScript number conversions shared by style expressions and GL JS rendering code.
///
/// ```
/// use ml_style_eval::js;
/// assert_eq!(js::round(-2.5), -2.0);
/// assert_eq!(js::number_to_string(1e-7), "1e-7");
/// ```
pub mod js {
    pub use crate::value::number::{js_number_to_string as number_to_string, js_round as round};
}

pub use expression::{
    CanonicalTileId, ColorRamp, EvalCtx, Feature, GeometryType, Globals, Interpolation, MAX_BOUND_BYTES,
    MAX_BUILT_STRING, MAX_SPLIT_PARTS, Properties, RuntimeError, TagTable,
};
pub use filter::compile_filter;
pub use parse::ParseError;
pub use property::{NumberEvaluator, PropValue};
pub use value::{Object, Value};

use expression::{Expr, Node};
use parse::{Annotation, ParseCtx};
use serde_json::Value as J;
use std::sync::Arc;
pub use types::Type;

/// Classifies an expression by its use of feature data and zoom.
/// Other inputs, such as dynamic global state and available images, can vary
/// even for [`Kind::Constant`]. See [`Expression::dependencies`] for the full set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Reads neither feature data nor zoom.
    Constant,
    /// Reads feature data without reading zoom.
    Source,
    /// Reads zoom without reading feature data.
    Camera,
    /// Reads both feature data and zoom.
    Composite,
}

/// A type-checked expression with metadata and a default result.
///
/// The compiler derives [`Self::kind`], [`Self::zoom_stops`] and [`Self::interpolation`]
/// from the expression. These values are read-only.
///
/// ```compile_fail
/// fn change_kind(expr: &mut ml_style_eval::Expression) {
///     expr.kind = ml_style_eval::Kind::Constant;
/// }
/// ```
#[derive(Debug, Clone)]
pub struct Expression {
    zoom_programs: compiler::zoom::ZoomPrograms,
    compiled: Option<std::sync::Arc<compiler::Program>>,
    label: Option<Arc<compiler::label::Label>>,
    number_input: Option<Box<property::NumberInput>>,
    expr: Expr,
    kind: Kind,
    dependencies: Dependencies,
    zoom_stops: Vec<f64>,
    interpolation: Option<Interpolation>,
    default: Value,
    enum_values: Option<spec::EnumValues>,
    global_state: Option<std::sync::Arc<Object>>,
    dynamic_defaults: Option<Arc<Object>>,
}

/// An expression specialized for one zoom, for repeated use across features.
#[derive(Clone)]
pub struct PreparedExpression<'a> {
    expression: &'a Expression,
    zoom: f64,
    zoom_input: f64,
    palette: Option<Arc<[color::Color]>>,
    program: Option<Arc<compiler::Program>>,
}

impl PreparedExpression<'_> {
    /// Create a worker-local scan for repeated evaluation on MVT features.
    /// The scan borrows the prepared program.
    pub fn scan(&self) -> PreparedExpressionScan<'_> {
        PreparedExpressionScan { prepared: self, bindings: Default::default() }
    }

    /// Evaluate with the supplied context, preserving runtime errors. Other
    /// zooms and unsupported expressions use the original program.
    pub fn try_evaluate(&self, ctx: &EvalCtx) -> Result<Value, RuntimeError> {
        self.evaluate_local(ctx, None)
    }

    fn evaluate_local(&self, ctx: &EvalCtx, local: Option<&mut PreparedBindings>) -> Result<Value, RuntimeError> {
        let result = if ctx.globals.zoom.to_bits() == self.zoom.to_bits()
            && let Some(p) = &self.program
        {
            compiler::dispatch_with(
                self.expression,
                ctx,
                self.zoom_input,
                Some(p),
                self.palette.as_deref().map_or(compiler::Palette::Direct, compiler::Palette::Prepared),
                local.map(|b| &mut b.specialized),
            )
        } else {
            compiler::dispatch_local(self.expression, ctx, local.map(|b| &mut b.original), compiler::Palette::Direct)
        };
        result.map_or_else(|| self.expression.eval_tree(ctx), Ok)
    }

    /// Apply the same defaults as [`Expression::evaluate`].
    /// For parallel MVT evaluation, use [`Self::scan`] once per worker to avoid dictionary contention.
    pub fn evaluate(&self, ctx: &EvalCtx) -> Value {
        self.evaluate_with_defaults(ctx, None)
    }

    fn evaluate_with_defaults(&self, ctx: &EvalCtx, local: Option<&mut PreparedBindings>) -> Value {
        self.expression.with_default(self.evaluate_local(ctx, local))
    }
}

// Specialization can change both slot numbers and string IDs for the same tile.
#[derive(Default)]
struct PreparedBindings {
    specialized: compiler::tile_inputs::BoundDictionary,
    original: compiler::tile_inputs::BoundDictionary,
}

/// Per-worker MVT bindings for a [`PreparedExpression`] and its original program.
pub struct PreparedExpressionScan<'a> {
    prepared: &'a PreparedExpression<'a>,
    bindings: PreparedBindings,
}

impl PreparedExpressionScan<'_> {
    /// Preserve runtime errors, including errors from the tree evaluator.
    pub fn try_evaluate(&mut self, ctx: &EvalCtx) -> Result<Value, RuntimeError> {
        self.prepared.evaluate_local(ctx, Some(&mut self.bindings))
    }

    /// Apply the same defaults as [`PreparedExpression::evaluate`].
    pub fn evaluate(&mut self, ctx: &EvalCtx) -> Value {
        self.prepared.evaluate_with_defaults(ctx, Some(&mut self.bindings))
    }
}

/// Per-worker MVT input cache for a single compiled expression.
/// Switching dictionaries invalidates the cached slots and string IDs.
pub struct ExpressionScan<'a> {
    expression: &'a Expression,
    dictionary: compiler::tile_inputs::BoundDictionary,
    colors: compiler::ScanColors,
}

impl ExpressionScan<'_> {
    /// Return the raw value or runtime error, as in [`Expression::try_evaluate`].
    pub fn try_evaluate(&mut self, ctx: &EvalCtx) -> Result<Value, RuntimeError> {
        self.expression.try_evaluate_scanned(ctx, Some(&mut self.dictionary), compiler::Palette::Scan(&mut self.colors))
    }

    /// Evaluate with the same defaults and error handling as [`Expression::evaluate`].
    pub fn evaluate(&mut self, ctx: &EvalCtx) -> Value {
        self.expression.with_default(self.try_evaluate(ctx))
    }
}

impl Expression {
    /// Classification by feature and zoom only. See [`Self::dependencies`] for other inputs.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Zoom thresholds declared by the outer curve, in ascending order.
    pub fn zoom_stops(&self) -> &[f64] {
        &self.zoom_stops
    }

    /// Interpolation method of the outer zoom curve, if present.
    pub fn interpolation(&self) -> Option<Interpolation> {
        self.interpolation
    }

    /// Create one scan per worker and reuse it across features.
    pub fn scan(&self) -> ExpressionScan<'_> {
        ExpressionScan { expression: self, dictionary: Default::default(), colors: Default::default() }
    }

    fn evaluate_local(&self, ctx: &EvalCtx, local: Option<&mut compiler::tile_inputs::BoundDictionary>) -> Value {
        self.with_default(self.try_evaluate_scanned(ctx, local, compiler::Palette::Direct))
    }

    fn try_evaluate_scanned(
        &self,
        ctx: &EvalCtx,
        local: Option<&mut compiler::tile_inputs::BoundDictionary>,
        palette: compiler::Palette<'_>,
    ) -> Result<Value, RuntimeError> {
        compiler::dispatch_local(self, ctx, local, palette).map_or_else(|| self.eval_tree(ctx), Ok)
    }

    /// Specialize for many features at this zoom. The context still supplies
    /// the actual zoom at evaluation time. No feature data is captured.
    /// Reuse the handle across a batch. Supported zoom steps and numeric
    /// interpolations retain a program for each visited stop interval.
    ///
    /// ```
    /// use ml_style_eval::{EvalCtx, Feature, Properties, Value, compile_expression};
    /// use serde_json::json;
    /// let width = compile_expression(
    ///     &json!(["interpolate", ["linear"], ["zoom"], 10, 1, 14, ["number", ["get", "width"]]]),
    ///     &json!({"type":"number"}), None,
    /// ).unwrap();
    /// let prepared = width.prepare_zoom(12.);
    /// let Value::Object(o) = Value::from_json(&json!({"width": 5})) else { unreachable!() };
    /// let feature = Feature::new(Properties::Object(o));
    /// let mut ctx = EvalCtx::new(&feature);
    /// ctx.globals.zoom = 12.;
    /// assert_eq!(prepared.evaluate(&ctx).as_f64(), Some(3.));
    /// ```
    pub fn prepare_zoom(&self, zoom: f64) -> PreparedExpression<'_> {
        let (program, zoom_input) = if zoom.is_finite() && self.kind == Kind::Composite {
            self.zoom_programs.prepare(self, zoom)
        } else {
            (None, zoom)
        };
        let palette = program.as_ref().and_then(|p| p.palette(zoom));
        PreparedExpression { expression: self, zoom, zoom_input, program, palette }
    }

    /// The tree-walking evaluator alone, bypassing any compiled program: the reference that
    /// tests compare the compiled programs with.
    #[cfg(feature = "internal-testing")]
    #[doc(hidden)]
    pub fn evaluate_tree(&self, ctx: &EvalCtx) -> Result<Value, RuntimeError> {
        self.eval_tree(ctx)
    }

    /// Identify a required equality. A runtime error can bypass this test
    /// when the expression has a truthy default.
    pub fn filter_equality(&self) -> Option<analysis::FilterEquality<'_>> {
        if self.default.truthy() {
            return None;
        }
        fn equality(expr: &Expr) -> Option<(&str, &Value)> {
            let (key, value) = match &expr.node {
                Node::Compound { name, args, .. } if *name == "all" => return args.iter().find_map(equality),
                Node::Compound { name, args, .. } if *name == "filter-==" => (&args[0], &args[1]),
                Node::Comparison { op: expression::CmpOp::Eq, lhs, rhs, collator: None, .. } => {
                    let (get, value) = if matches!(lhs.node, Node::Literal(_)) { (rhs, lhs) } else { (lhs, rhs) };
                    let Node::Compound { name, args, .. } = &get.node else { return None };
                    if *name != "get" || args.len() != 1 {
                        return None;
                    }
                    (&args[0], value.as_ref())
                }
                _ => return None,
            };
            match (&key.node, &value.node) {
                (Node::Literal(Value::String(key)), Node::Literal(value)) => Some((key, value)),
                _ => None,
            }
        }
        let (key, value) = equality(&self.expr)?;
        Some(analysis::FilterEquality { key, value, exact: self.expr.compound_name() != Some("all") })
    }

    /// Find the properties and geometry type that may influence the filter result.
    /// Assumes fixed globals and zoom. Returns `None` when these inputs cannot
    /// identify a result, including when an image lookup may change between calls.
    pub fn filter_inputs(&self) -> Option<analysis::FilterInputs> {
        use Dependencies as D;
        if self.dependencies.intersects(
            D::FEATURE_ID
                | D::AVAILABLE_IMAGES
                | D::FEATURE_STATE
                | D::GEOMETRY
                | D::ACCUMULATED
                | D::LINE_PROGRESS
                | D::HEATMAP_DENSITY
                | D::ELEVATION,
        ) {
            return None;
        }
        let mut keys = Vec::new();
        self.visit_property_keys(&mut |key| keys.push(key.clone()))?;
        Some(analysis::FilterInputs { properties: keys, geometry_type: self.dependencies.contains(D::GEOMETRY_TYPE) })
    }

    /// Whether changing the feature or its state leaves the result unchanged.
    pub fn is_feature_constant(&self) -> bool {
        matches!(self.kind, Kind::Constant | Kind::Camera)
    }

    /// Inputs the caller may need to supply when evaluating this expression.
    /// Global state bound during compilation is excluded.
    pub fn dependencies(&self) -> Dependencies {
        self.dependencies
    }

    /// True if no external evaluation inputs are required. Evaluation may still fail
    /// or construct new values with observable object identity.
    pub fn is_input_independent(&self) -> bool {
        self.dependencies.is_empty()
    }

    /// Whether the feature coordinates and canonical tile ID are needed.
    pub fn needs_geometry(&self) -> bool {
        self.dependencies.contains(Dependencies::GEOMETRY)
    }

    /// Whether the expression can be evaluated independently of zoom.
    pub fn is_zoom_constant(&self) -> bool {
        matches!(self.kind, Kind::Constant | Kind::Source)
    }

    /// Whether the expression reads per-feature state. Dynamic global state is tracked separately.
    pub fn is_feature_state_dependent(&self) -> bool {
        self.dependencies.contains(Dependencies::FEATURE_STATE)
    }

    /// Test the outermost node, as GL JS does for line gradients.
    /// A `step` inside `let` or `coalesce` returns false even when it supplies zoom stops.
    pub fn is_step(&self) -> bool {
        matches!(self.expr.node, Node::Step { .. })
    }

    /// Return the Style Spec spelling of the expression's output type.
    pub fn type_name(&self) -> String {
        self.expr.ty.to_string()
    }

    // A binding belongs to this expression, even when the caller reuses the context.
    fn with_bound_state<T>(&self, ctx: &EvalCtx, evaluate: impl FnOnce(&EvalCtx) -> T) -> T {
        if let Some(state) = &self.global_state
            && !ctx.globals.global_state.as_ref().is_some_and(|s| Arc::ptr_eq(&s.0, state))
        {
            return evaluate(&EvalCtx {
                globals: Globals { global_state: Some(GlobalState(state.clone())), ..ctx.globals.clone() },
                ..*ctx
            });
        }
        if let Some(defaults) = &self.dynamic_defaults {
            return evaluate(&EvalCtx {
                globals: Globals { state_defaults: Some(defaults.clone()), ..ctx.globals.clone() },
                ..*ctx
            });
        }
        evaluate(ctx)
    }

    fn eval_tree(&self, ctx: &EvalCtx) -> expression::EvalResult {
        self.with_bound_state(ctx, |ctx| self.expr.evaluate(ctx))
    }

    /// Return the raw evaluation result, including null or NaN, or a runtime error.
    /// Use [`Self::evaluate`] to apply property defaults.
    pub fn try_evaluate(&self, ctx: &EvalCtx) -> Result<Value, RuntimeError> {
        // The compiled program already embeds bound globals. Only a tree
        // evaluation needs to overlay them on the caller's context.
        match compiler::dispatch(self, ctx) {
            Some(v) => Ok(v),
            None => self.eval_tree(ctx),
        }
    }

    /// Substitute the property's default if evaluation yields null, NaN or an error.
    /// For parallel MVT evaluation, use [`Self::scan`] once per worker to avoid dictionary contention.
    pub fn evaluate(&self, ctx: &EvalCtx) -> Value {
        self.with_default(self.try_evaluate(ctx))
    }

    fn with_default(&self, result: expression::EvalResult) -> Value {
        match result {
            Ok(Value::Null) | Err(_) => self.default.clone(),
            Ok(Value::Number(n)) if n.is_nan() => self.default.clone(),
            Ok(Value::String(s)) if self.enum_values.as_ref().is_some_and(|values| !values.contains(&s)) => {
                self.default.clone()
            }
            Ok(v) => v,
        }
    }

    /// Borrow the color ramp of a top-level interpolation with literal color stops.
    /// Sampling supplies the interpolation input directly and skips its input expression.
    ///
    /// ```
    /// use ml_style_eval::compile_expression;
    /// use serde_json::json;
    /// let input = json!(["interpolate-lab", ["linear"], ["elevation"], 0, "blue", 800, "red"]);
    /// let expr = compile_expression(&input, &json!({"type":"color"}), None).unwrap();
    /// let ramp = expr.color_ramp().unwrap();
    /// let colors = ramp.samples([0., 400., 800.]).collect::<Result<Vec<_>, _>>().unwrap();
    /// assert_eq!(colors.len(), 3);
    /// ```
    pub fn color_ramp(&self) -> Option<ColorRamp<'_>> {
        let Node::Interpolate(n) = &self.expr.node else { return None };
        n.color_ramp()
    }

    /// Read the input thresholds of the outer interpolation, which need not use zoom.
    pub fn interpolate_labels(&self) -> Option<&[f64]> {
        match &self.expr.node {
            Node::Interpolate(n) => Some(&n.labels),
            _ => None,
        }
    }

    /// Weight of the upper zoom stop, or zero when the expression has no interpolation curve.
    pub fn interpolation_factor(&self, input: f64, lower: f64, upper: f64) -> f64 {
        self.interpolation.map_or(0.0, |i| i.factor(input, lower, upper))
    }
}

fn expected_type(spec: &Spec<'_>) -> Option<Type> {
    let base = |t: &str| -> Option<Type> {
        Some(match t {
            "color" => Type::Color,
            "string" | "enum" => Type::String,
            "number" => Type::Number,
            "boolean" => Type::Boolean,
            "formatted" => Type::Formatted,
            "padding" => Type::Padding,
            "numberArray" => Type::NumberArray,
            "colorArray" => Type::ColorArray,
            "projectionDefinition" => Type::ProjectionDefinition,
            "resolvedImage" => Type::ResolvedImage,
            "variableAnchorOffsetCollection" => Type::VariableAnchorOffsetCollection,
            _ => return None,
        })
    };
    match spec.ty {
        "array" => Some(Type::array(base(spec.item).unwrap_or(Type::Value), spec.length)),
        t => base(t),
    }
}

fn spec_default(spec: &Spec<'_>) -> Value {
    let d = spec.default_json().unwrap_or(&J::Null);
    match spec.ty {
        "color" if d.is_object() => Value::Color(color::Color::TRANSPARENT),
        "variableAnchorOffsetCollection" => {
            expression::convert_property_array(spec.ty, &Value::from_json(d)).unwrap_or(Value::Null)
        }
        _ => decode_property_value(d, spec.ty).unwrap_or(Value::Null),
    }
}

// Legacy stop outputs and spec defaults share these conversions.
fn decode_property_value(json: &J, ty: &str) -> Option<Value> {
    match ty {
        "color" => color::Color::parse(json.as_str()?).map(Value::Color),
        "padding" | "numberArray" | "colorArray" => expression::convert_property_array(ty, &Value::from_json(json)),
        _ => Some(Value::from_json(json)),
    }
}

#[derive(Clone, Copy)]
enum ZoomCurve<'a> {
    None,
    Found(&'a Expr),
    Error(&'static str),
}

const ZOOM_CURVE_ERROR: &str =
    "\"zoom\" expression may only be used as input to a top-level \"step\" or \"interpolate\" expression.";

impl ZoomCurve<'_> {
    // Match upstream traversal order: later errors and curves can replace a diagnostic.
    fn check_nested(&mut self, child: ZoomCurve<'_>) {
        match child {
            ZoomCurve::None => {}
            ZoomCurve::Error(message) => *self = Self::Error(message),
            ZoomCurve::Found(found) => match self {
                Self::None => *self = Self::Error(ZOOM_CURVE_ERROR),
                // Revisiting the curve already chosen by let or coalesce is not a conflict.
                Self::Found(current) if std::ptr::eq(*current, found) => {}
                // Upstream reports a second curve even after an earlier sibling failed.
                Self::Found(_) | Self::Error(_) => {
                    *self = Self::Error(
                        "Only one zoom-based \"step\" or \"interpolate\" subexpression may be used in an expression.",
                    );
                }
            },
        }
    }
}

fn find_zoom_curve(expr: &Expr) -> ZoomCurve<'_> {
    // A let result and the first curve in coalesce can supply the outer
    // curve. Visit those subtrees once, retaining their diagnostic priority.
    match &expr.node {
        Node::Let { result, bindings } => {
            let own = find_zoom_curve(result);
            let mut curve = own;
            if !matches!(curve, ZoomCurve::Error(_)) {
                for binding in bindings {
                    curve.check_nested(find_zoom_curve(&binding.expression));
                }
                // Upstream visits the result again after the bindings.
                curve.check_nested(own);
            }
            curve
        }
        Node::Coalesce(args) => {
            let mut children = args.iter().map(find_zoom_curve);
            let mut curve = children.find(|child| !matches!(child, ZoomCurve::None)).unwrap_or(ZoomCurve::None);
            if matches!(curve, ZoomCurve::Found(_)) {
                for child in children {
                    curve.check_nested(child);
                }
            }
            curve
        }
        _ => {
            let mut curve = match &expr.node {
                Node::Step { input, .. } if input.compound_name() == Some("zoom") => ZoomCurve::Found(expr),
                Node::Interpolate(n) if n.input.compound_name() == Some("zoom") => ZoomCurve::Found(expr),
                _ => ZoomCurve::None,
            };
            expr.each_child(|child| curve.check_nested(find_zoom_curve(child)));
            curve
        }
    }
}

/// Compile an expression or legacy function against a property's JSON declaration.
///
/// Legacy functions are first converted with [`convert_function`]. To retain
/// the original evaluation of composite functions, load the style with [`style::Document`].
///
/// Pass a [`GlobalState`] to bind a snapshot or `None` to read the evaluation context.
pub fn compile_property_expression(
    input: &J,
    spec: &J,
    global_state: Option<&GlobalState>,
) -> Result<Expression, ParseErrors> {
    create(input, spec, global_state.map(|s| s.0.clone()), true).map_err(Into::into)
}

/// Compile against a result type without applying the property-specific camera restrictions.
///
/// Pass a [`GlobalState`] to bind a snapshot or `None` to read the evaluation context.
pub fn compile_expression(input: &J, spec: &J, global_state: Option<&GlobalState>) -> Result<Expression, ParseErrors> {
    create(input, spec, global_state.map(|s| s.0.clone()), false).map_err(Into::into)
}

/// Compile a boolean expression without translating legacy filter syntax.
/// Use [`compile_filter`] for a layer's `filter` field. The same JSON can have
/// different meanings under the two syntaxes.
///
/// A filter may read `zoom` anywhere. Standalone filters can also read `pitch`
/// and `bearing`. [`style::StyleCompiler`] restricts those to symbol filters.
///
/// ```
/// use ml_style_eval::{EvalCtx, Feature, compile_filter, compile_filter_expression};
/// use serde_json::json;
///
/// let feature = Feature::default();
/// let ctx = EvalCtx::new(&feature);
/// let input = json!(["==", "class", "class"]);
/// // Legacy syntax reads the missing property named "class".
/// assert!(!compile_filter(&input, None)?.evaluate(&ctx).truthy());
/// // Expression syntax compares two identical string literals.
/// assert!(compile_filter_expression(&input, None)?.evaluate(&ctx).truthy());
/// # Ok::<(), ml_style_eval::ParseErrors>(())
/// ```
///
/// Pass a [`GlobalState`] to bind a snapshot or `None` to read the evaluation context.
pub fn compile_filter_expression(input: &J, global_state: Option<&GlobalState>) -> Result<Expression, ParseErrors> {
    create_filter_with_state(input, global_state.map(|s| s.0.clone())).map_err(Into::into)
}

fn create_filter_with_state(input: &J, global_state: Option<Arc<Object>>) -> Result<Expression, Vec<ParseError>> {
    static SPEC: std::sync::LazyLock<J> = std::sync::LazyLock::new(|| {
        serde_json::json!({
            "type": "boolean",
            "default": false,
            "property-type": "data-driven",
            "expression": {"interpolated": false, "parameters": ["zoom", "feature"]}
        })
    });
    static FILTER: std::sync::LazyLock<Spec<'static>> = std::sync::LazyLock::new(|| Spec::from_json(&SPEC));
    if convert::is_function(input) {
        return create(input, &SPEC, global_state, false);
    }
    compile_with_spec(input, &FILTER, global_state, false)
}

fn state_from_json(global_state: Option<&J>) -> Option<Arc<Object>> {
    global_state.map(|g| match Value::from_json(g) {
        Value::Object(o) => o,
        _ => Default::default(),
    })
}

fn create(
    input: &J,
    spec: &J,
    global_state: Option<Arc<Object>>,
    property: bool,
) -> Result<Expression, Vec<ParseError>> {
    let converted;
    let input = if convert::is_function(input) {
        check_expression_depth(input)?;
        parse::check_literal(input).map_err(|error| vec![error])?;
        converted = convert::convert_function(input, spec);
        &converted
    } else {
        input
    };
    compile_with_spec(input, &Spec::from_json(spec), global_state, property)
}

const ANGLE_ERROR: &str = r#""pitch" and "bearing" expressions are only supported in symbol layer filters."#;

// Check the borrowed JSON before the recursive parser builds a tree. Count
// containers inside literals too, since converting their values also recurses.
fn check_expression_depth(input: &J) -> Result<(), Vec<ParseError>> {
    check_depth(input, 0)
}

const MAX_JSON_DEPTH: usize = 128;

fn check_depth(input: &J, enclosing: usize) -> Result<(), Vec<ParseError>> {
    fn within(value: &J, remaining: usize) -> bool {
        match value {
            J::Array(a) => remaining > 0 && a.iter().all(|v| within(v, remaining - 1)),
            J::Object(o) => remaining > 0 && o.values().all(|v| within(v, remaining - 1)),
            _ => true,
        }
    }
    if within(input, MAX_JSON_DEPTH - enclosing) {
        Ok(())
    } else {
        Err(vec![ParseError {
            path: String::new(),
            message: format!(
                "Expression exceeds ml-style-eval's limit of {MAX_JSON_DEPTH} levels of nesting. \
                 Flatten nested \"all\" or \"any\" expressions of the same kind, or simplify nested literal values."
            ),
        }])
    }
}

fn compile_with_spec(
    input: &J,
    spec: &Spec<'_>,
    global_state: Option<Arc<Object>>,
    property: bool,
) -> Result<Expression, Vec<ParseError>> {
    let errors = std::cell::RefCell::new(Vec::new());
    check_expression_depth(input)?;
    let ctx = ParseCtx::new(expected_type(spec), &errors);
    let ann = (spec.ty == "string").then_some(Annotation::Coerce);
    let Some(parsed) = ctx.parse_expression(input, ann) else {
        return Err(errors.into_inner());
    };
    let error = |m: &str| Err(vec![ParseError { path: String::new(), message: m.into() }]);

    let mut dependencies = Dependencies::collect(&parsed);
    // Reused expressions must not keep an unrelated revision's state alive.
    let global_state = global_state.filter(|_| dependencies.contains(Dependencies::GLOBAL_STATE));
    if global_state.is_some() {
        dependencies = dependencies.without_global_state();
    }
    if property && dependencies.intersects(Dependencies::PITCH | Dependencies::BEARING) {
        return error(ANGLE_ERROR);
    }
    let feature_constant = dependencies.feature_constant();
    let zoom_constant = !dependencies.contains(Dependencies::ZOOM);
    if property && !feature_constant && !spec.data_driven {
        return error(
            "This property cannot depend on feature data. Remove references to feature attributes, ID, geometry or state.",
        );
    }
    if property && !zoom_constant && !spec.zoom {
        return error("This property cannot vary with zoom. Remove the 'zoom' expression.");
    }
    let (zoom_stops, interpolation) = if !property || zoom_constant {
        (vec![], None)
    } else {
        match find_zoom_curve(&parsed) {
            ZoomCurve::Error(m) => return error(m),
            ZoomCurve::None => return error(ZOOM_CURVE_ERROR),
            ZoomCurve::Found(curve) => match &curve.node {
                Node::Interpolate(n) => {
                    let (labels, interpolation) = (&n.labels, &n.interpolation);
                    if !spec.interpolated {
                        return error(
                            "This property does not support interpolation. Use 'step' to change its value at zoom stops.",
                        );
                    }
                    (labels.clone(), Some(*interpolation))
                }
                Node::Step { labels, .. } => (labels.clone(), None),
                _ => unreachable!(),
            },
        }
    };
    let kind = match (feature_constant, zoom_constant) {
        (true, true) => Kind::Constant,
        (false, true) => Kind::Source,
        (true, false) => Kind::Camera,
        (false, false) => Kind::Composite,
    };
    let enum_values = (property && spec.ty == "enum").then(|| spec.enum_values());
    let mut expression = Expression {
        zoom_programs: Default::default(),
        number_input: None,
        compiled: compiler::Program::build(&parsed, global_state.as_ref()),
        label: compiler::label::Label::build(&parsed),
        expr: parsed,
        dependencies,
        kind,
        zoom_stops,
        interpolation,
        default: spec_default(spec),
        enum_values,
        global_state,
        dynamic_defaults: None,
    };
    expression.number_input = property::NumberInput::new(&expression).map(Box::new);
    Ok(expression)
}

/// Recognize arrays beginning with a registered expression operator.
pub fn is_expression(v: &J) -> bool {
    v.as_array().and_then(|a| a.first()).and_then(J::as_str).is_some_and(parse::is_expression_name)
}
