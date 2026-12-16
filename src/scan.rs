//! Zoom specialization and worker-local expression evaluation.
use super::*;

/// An expression specialized for one zoom, for repeated use across features.
#[derive(Clone)]
pub struct PreparedExpression<'a> {
    expression: &'a Expression,
    zoom: f64,
    zoom_input: f64,
    pub(crate) palette: Option<Arc<[color::Color]>>,
    pub(crate) program: Option<Arc<compiler::Program>>,
}

impl<'a> PreparedExpression<'a> {
    pub(crate) fn unspecialized(expression: &'a Expression, zoom: f64) -> Self {
        Self { expression, zoom, zoom_input: zoom, palette: None, program: None }
    }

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

    pub(crate) fn evaluate_local(
        &self,
        ctx: &EvalCtx,
        local: Option<&mut PreparedBindings>,
    ) -> Result<Value, RuntimeError> {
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

    pub(crate) fn evaluate_with_defaults(&self, ctx: &EvalCtx, local: Option<&mut PreparedBindings>) -> Value {
        self.expression.with_default(self.evaluate_local(ctx, local))
    }
}

// Specialization can change both slot numbers and string IDs for the same tile.
#[derive(Default)]
pub(crate) struct PreparedBindings {
    pub(crate) specialized: compiler::tile_inputs::BoundDictionary,
    pub(crate) original: compiler::tile_inputs::BoundDictionary,
}

/// Per-worker MVT bindings for a [`PreparedExpression`] and its original program.
pub struct PreparedExpressionScan<'a> {
    prepared: &'a PreparedExpression<'a>,
    pub(crate) bindings: PreparedBindings,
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
    pub(crate) dictionary: compiler::tile_inputs::BoundDictionary,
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
    /// Create one scan per worker and reuse it across features.
    pub fn scan(&self) -> ExpressionScan<'_> {
        ExpressionScan { expression: self, dictionary: Default::default(), colors: Default::default() }
    }

    pub(crate) fn evaluate_local(
        &self,
        ctx: &EvalCtx,
        local: Option<&mut compiler::tile_inputs::BoundDictionary>,
    ) -> Value {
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
}
