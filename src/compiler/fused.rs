//! Compile related style expressions together. Functions of
//! a single string can also reuse their outputs across features and tiles.
use super::{Arena, Bin, Boolean, CAP, Function, InputLayout, NodeId, Op, Type, count, mode};
#[cfg(any(test, feature = "renderer"))]
use super::{Choice, Number};
#[cfg(any(test, feature = "renderer"))]
use crate::GeometryType;
#[cfg(any(test, feature = "renderer"))]
use crate::property::PropertyRepr;
#[cfg(any(test, feature = "renderer"))]
use crate::{Dependencies, EvalContext, Feature, PropValue, Value};
use crate::{Expression, Properties};
#[cfg(any(test, feature = "renderer"))]
use alloc::boxed::Box;
use alloc::vec::Vec;

use super::tile_inputs::BoundDictionary;
#[cfg(any(test, feature = "renderer"))]
mod line_batch;
#[cfg(any(test, feature = "renderer"))]
pub use line_batch::LineBatch;
mod plan;
pub(crate) use plan::FilterWorker;
pub use plan::{FilterPlan, FilterScan};

/// Enable fused paint evaluation in tests.
pub const PAINT: u8 = 1;
/// Enable fused filter evaluation in tests.
pub const FILTERS: u8 = 2;

#[cfg(any(test, feature = "internal-testing"))]
thread_local! {
    /// Thread-local mask of enabled paint and filter optimizations.
    pub static FUSION: core::cell::Cell<u8> = const { core::cell::Cell::new(PAINT | FILTERS) };
}

pub(super) fn enabled() -> u8 {
    if mode() == 0 {
        return 0;
    }
    #[cfg(any(test, feature = "internal-testing"))]
    return FUSION.get();
    #[cfg(not(any(test, feature = "internal-testing")))]
    {
        PAINT | FILTERS
    }
}

/// Evaluated line properties. Color is still in style space, before opacity.
#[non_exhaustive]
#[cfg(any(test, feature = "renderer"))]
pub struct LineValues<'a> {
    /// Line opacity before compositing.
    pub opacity: f64,
    /// Stroke width in pixels.
    pub width: f64,
    /// Inner gap width in pixels.
    pub gap: f64,
    /// Signed perpendicular offset in pixels.
    pub offset: f64,
    /// Blur radius in pixels.
    pub blur: f64,
    /// Evaluated line color.
    pub color: &'a Value,
}

/// Joint evaluation of the six common line properties.
/// Builders return `None` when a required property is unavailable.
#[cfg(any(test, feature = "renderer"))]
pub struct LineProgram {
    fixed_zoom: Option<f64>,
    inputs: InputLayout,
    pub(super) function: Function<5>,
}

/// A reusable line program and the properties that still require individual evaluation.
#[derive(Debug)]
#[cfg(any(test, feature = "renderer"))]
pub struct PartialLinePlan {
    pub(super) program: LineProgram,
    remaining: Vec<(LineOutput, PropValue)>,
    ramp: Option<super::color_match::Ramp>,
}

#[cfg(any(test, feature = "renderer"))]
enum PlanRef<'a> {
    Owned(Box<PartialLinePlan>),
    Shared(&'a PartialLinePlan),
}

#[cfg(any(test, feature = "renderer"))]
impl PlanRef<'_> {
    fn get(&self) -> &PartialLinePlan {
        match self {
            Self::Owned(plan) => plan,
            Self::Shared(plan) => plan,
        }
    }
}

/// One scan of a partial line plan. The dictionary and sampled color are local to this scan.
#[cfg(any(test, feature = "renderer"))]
pub struct PartialLineProgram<'a> {
    plan: PlanRef<'a>,
    dictionary: BoundDictionary,
    last_position: Option<u64>,
    colors: super::ScanColors,
    color: Value,
}

// Each property's discriminant is its slot in the combined result.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(any(test, feature = "renderer"))]
enum LineOutput {
    Opacity,
    Width,
    Gap,
    Offset,
    Blur,
    Color,
}

#[cfg(any(test, feature = "renderer"))]
impl LineOutput {
    const ALL: [Self; 6] = [Self::Opacity, Self::Width, Self::Gap, Self::Offset, Self::Blur, Self::Color];

    fn property(self) -> (crate::style::Paint, super::ResultKind) {
        use crate::style::Paint::*;
        match self {
            Self::Opacity => (LineOpacity, Number),
            Self::Width => (LineWidth, Number),
            Self::Gap => (LineGapWidth, Number),
            Self::Offset => (LineOffset, Number),
            Self::Blur => (LineBlur, Number),
            Self::Color => (LineColor, Choice),
        }
    }
}

#[cfg(any(test, feature = "renderer"))]
type LineResults = [f64; LineOutput::ALL.len()];

#[cfg(any(test, feature = "renderer"))]
impl<'a> LineValues<'a> {
    fn from_results(values: LineResults, color: &'a Value) -> Self {
        use LineOutput::*;
        Self {
            opacity: values[Opacity as usize],
            width: values[Width as usize],
            gap: values[Gap as usize],
            offset: values[Offset as usize],
            blur: values[Blur as usize],
            color,
        }
    }
}

#[cfg(any(test, feature = "renderer"))]
impl core::fmt::Debug for LineProgram {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("LineProgram").field(&self.inputs.fields).finish()
    }
}
#[cfg(any(test, feature = "renderer"))]
impl LineProgram {
    /// True when all six properties exist and depend at most on zoom.
    pub fn is_shared(layer: &crate::style::Layer) -> bool {
        layer.data.ty == crate::style::LayerType::Line
            && LineOutput::ALL.iter().all(|output| {
                layer.data.paint.get(output.property().0).is_some_and(|p| Dependencies::ZOOM.contains(p.dependencies()))
            })
    }

    /// Use one input layout for numeric line paint and a lookup into the original color values.
    pub fn build(layer: &crate::style::Layer) -> Option<Self> {
        Self::compile(layer, false, None).map(|plan| plan.program)
    }

    /// Compile for repeated use at one finite paint zoom. This can select
    /// active steps and precompute interpolation factors. Evaluation at any
    /// other zoom returns `None`, just like a failed input guard.
    pub fn build_at_zoom(layer: &crate::style::Layer, zoom: f64) -> Option<Self> {
        if !zoom.is_finite() {
            return None;
        }
        Self::compile(layer, false, Some(zoom)).map(|plan| plan.program)
    }

    /// Allow a color ramp and individual evaluation of properties
    /// that cannot join the program. When some properties are left out,
    /// at least two nonconstant properties must still share the program,
    /// including one that reads the feature.
    pub fn build_partial(layer: &crate::style::Layer) -> Option<PartialLineProgram<'_>> {
        Some(PartialLineProgram::new(PlanRef::Owned(Box::new(PartialLinePlan::build(layer)?))))
    }

    fn compile(layer: &crate::style::Layer, partial: bool, zoom: Option<f64>) -> Option<PartialLinePlan> {
        if layer.data.ty != crate::style::LayerType::Line {
            return None;
        }
        let props = LineOutput::ALL.map(|output| {
            let (key, kind) = output.property();
            (output, layer.data.paint.get(key), kind)
        });
        if enabled() & PAINT == 0 || props.iter().all(|(_, p, _)| p.is_none_or(PropValue::is_feature_constant)) {
            return None;
        }
        // Only fixed zoom can precompute interpolated colors, and only partial
        // plans can sample a ramp. Reject before lowering the numeric outputs.
        if !partial
            && zoom.is_none()
            && let Some(color) = props[LineOutput::Color as usize].1?.as_expression()
            && matches!(color.expr.node, super::Node::Interpolate(_))
        {
            return None;
        }
        let arena = Arena::default();
        let mut inputs = InputLayout::default();
        let lower = |inputs: &mut InputLayout, p: &PropValue, kind| match (&p.0, kind) {
            (PropertyRepr::Constant(Value::Number(n)), Number) => Some(arena.lit(*n)),
            (PropertyRepr::Constant(v @ Value::Color(_)), Choice) => {
                inputs.literals.push(v.clone());
                Some(arena.lit((inputs.literals.len() - 1) as f64))
            }
            (PropertyRepr::Expr(e), _) => {
                // A combined paint program can evaluate camera inputs alongside feature inputs without building separate programs.
                if !matches!((&e.expr.ty, kind), (Type::Number, Number) | (Type::Color, Choice)) {
                    return None;
                }
                super::Lowering { arena: &arena, inputs, state: e.global_state.as_ref(), on_error: None, zoom }
                    .lower(&e.expr, kind)
            }
            _ => None,
        };
        let mut remaining = Vec::new();
        let mut ramp = None;
        // Each output needs at least one instruction, including placeholders.
        let mut budget = super::MAX_OPS - props.len();
        let mut feature_input = false;
        let mut compiled = 0;
        let mut ops = [const { None }; LineOutput::ALL.len()];
        for (output, p, kind) in props {
            let p = p?;
            let i = output as usize;
            let curve = match p.as_expression() {
                Some(e) if partial && output == LineOutput::Color => match &e.expr.node {
                    super::Node::Interpolate(n) if n.labels.len() > 1 && e.expr.ty == Type::Color => Some((n, e)),
                    _ => None,
                },
                _ => None,
            };
            let mark = arena.checkpoint();
            let op = inputs.try_lower(|inputs| {
                // run() receives only these inputs. Leave all other properties
                // to the full context, even if lowering gains new operators.
                let supported = Dependencies::FEATURE_PROPERTIES | Dependencies::GEOMETRY_TYPE | Dependencies::ZOOM;
                if !supported.contains(p.dependencies()) {
                    return None;
                }
                let (op, curve) = match curve {
                    Some((n, e)) => {
                        let mut lower = super::Lowering {
                            arena: &arena,
                            inputs,
                            state: e.global_state.as_ref(),
                            on_error: None,
                            zoom: None,
                        };
                        let (op, ramp) = lower.color_ramp(n)?;
                        (op, Some(ramp))
                    }
                    None => (lower(inputs, p, kind)?, None),
                };
                if !inputs.supports_batch() {
                    return None;
                }
                if partial {
                    let mut left = budget + 1;
                    arena.budget(op, &mut left)?;
                    budget = left;
                }
                Some((op, curve))
            });
            if let Some((op, curve)) = op {
                if curve.is_some() {
                    ramp = curve;
                }
                feature_input |= !p.is_feature_constant();
                compiled += usize::from(!p.is_constant());
                ops[i] = Some(op);
            } else if partial {
                arena.rewind(mark);
                remaining.push((output, p.clone()));
                ops[i] = Some(arena.lit(0.));
            } else {
                return None;
            }
        }
        if !feature_input || (!remaining.is_empty() && compiled < 2) {
            return None;
        }
        let [root, rest @ ..] = ops.map(|op| op.expect("every output has an operation or placeholder"));
        let function = Function::build(arena, root, rest, &inputs)?;
        Some(PartialLinePlan { program: Self { inputs, function, fixed_zoom: zoom }, remaining, ramp })
    }

    /// Evaluate the whole group, returning `None` if the caller must evaluate each property separately.
    /// A feature is required. Fixed-zoom programs also require the prepared zoom.
    pub fn evaluate(&self, ctx: &EvalContext) -> Option<LineValues<'_>> {
        let feature = ctx.feature?;
        count(2);
        let result = self.run(feature, ctx.environment.globals.zoom, None).and_then(|v| self.values(v));
        count(if result.is_some() { 3 } else { 4 });
        result
    }

    fn values(&self, values: LineResults) -> Option<LineValues<'_>> {
        let color = self.inputs.literals.get(values[LineOutput::Color as usize] as usize)?;
        Some(LineValues::from_results(values, color))
    }

    fn run(&self, feature: &Feature, zoom: f64, local: Option<&mut BoundDictionary>) -> Option<LineResults> {
        if self.fixed_zoom.is_some_and(|z| z.to_bits() != zoom.to_bits()) {
            return None;
        }
        let mut frame = [[0.; 2]; CAP];
        self.inputs.fill(
            local,
            zoom,
            feature.geometry_type.map(GeometryType::as_str),
            Some(&feature.properties),
            &mut frame,
        )?;
        let mut out = LineResults::default();
        let [root, extra @ ..] = &mut out;
        *root = self.function.eval(&frame, extra)?;
        Some(out)
    }
}

#[cfg(any(test, feature = "renderer"))]
impl PartialLinePlan {
    /// Compile once per layer. The plan owns its inputs and can outlive the layer.
    pub fn build(layer: &crate::style::Layer) -> Option<Self> {
        LineProgram::compile(layer, true, None)
    }

    /// Start an independent scan for a tile or worker.
    pub fn scan(&self) -> PartialLineProgram<'_> {
        PartialLineProgram::new(PlanRef::Shared(self))
    }
}

#[cfg(any(test, feature = "renderer"))]
impl<'a> PartialLineProgram<'a> {
    fn new(plan: PlanRef<'a>) -> Self {
        Self {
            plan,
            dictionary: Default::default(),
            colors: Default::default(),
            last_position: None,
            color: Value::Null,
        }
    }

    pub(super) fn plan(&self) -> &PartialLinePlan {
        self.plan.get()
    }

    /// Number of properties evaluated individually on each successful call.
    pub fn individual_count(&self) -> usize {
        self.plan().remaining.len()
    }

    /// Evaluate all six properties with the same context. A missing feature
    /// or failed guard returns None so the caller can evaluate them individually.
    pub fn evaluate(&mut self, ctx: &EvalContext) -> Option<LineValues<'_>> {
        let plan = self.plan.get();
        let zoom = ctx.environment.globals.zoom;
        let mut values = plan.program.run(ctx.feature?, zoom, Some(&mut self.dictionary))?;
        let mut computed = false;
        for (output, p) in &plan.remaining {
            let v = p.evaluate(ctx);
            if *output == LineOutput::Color {
                self.color = v;
                computed = true;
            } else {
                values[*output as usize] = v.as_f64()?;
            }
        }
        let index = values[LineOutput::Color as usize];
        let color = if let Some(ramp) = &plan.ramp {
            match ramp {
                super::color_match::Ramp::Matched(..) => {
                    self.color = Value::Color(self.colors.sample(ramp, zoom, index)?)
                }
                super::color_match::Ramp::Position(_) if self.last_position != Some(index.to_bits()) => {
                    self.color = Value::Color(ramp.sample(zoom, index)?);
                    self.last_position = Some(index.to_bits());
                }
                _ => {}
            }
            &self.color
        } else if computed {
            &self.color
        } else {
            plan.program.inputs.literals.get(index as usize)?
        };
        Some(LineValues::from_results(values, color))
    }
}

// Reserve the highest bit to signal a fallback for the feature without overloading any filter result.
const FALLBACK: u32 = 1 << 31;
const MAX_FILTERS: usize = 31;

/// Position of a filter within a particular batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FilterSlot(u32);

#[cfg(any(test, feature = "renderer"))]
impl FilterSlot {
    /// Zero-based position within the batch, as returned by [`FilterResult::matching_indices`].
    pub const fn index(self) -> usize {
        self.0.trailing_zeros() as usize
    }
}

/// Active filters from the same batch.
#[derive(Default)]
#[cfg(any(test, feature = "renderer"))]
pub struct FilterSet(u32);
#[cfg(any(test, feature = "renderer"))]
impl FilterSet {
    /// Mark the filter slot as matched.
    pub fn insert(&mut self, slot: FilterSlot) {
        self.0 |= slot.0;
    }
}

/// Decisions for one feature. A failed guard requires individual evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilterResult(u32);
#[cfg(any(test, feature = "renderer"))]
impl FilterResult {
    /// Query a slot from the batch that produced this result. `None` means the
    /// original expression must be evaluated before accepting or rejecting the feature.
    pub fn get(self, slot: FilterSlot) -> Option<bool> {
        (self.0 != FALLBACK).then_some(self.0 & slot.0 != 0)
    }
    /// Matching filter indices in ascending order, relative to this batch.
    /// Add the range start from [`FilterBatch::compile`] for input indices.
    /// An empty iterator means no matches. `None` requires individual evaluation.
    pub fn matching_indices(self) -> Option<impl Iterator<Item = usize>> {
        if self.0 == FALLBACK {
            return None;
        }
        let mut bits = self.0;
        Some(core::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let index = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            Some(index)
        }))
    }

    /// Includes unknown results so that early rejection is conservative.
    pub fn may_match(self, active: &FilterSet) -> bool {
        self.0 & (active.0 | FALLBACK) != 0
    }
}

// Share tests only after their common path has been selected. A guard in an unused branch cannot invalidate the result.
fn factor(arena: &Arena, mut terms: Vec<(NodeId, u32)>) -> NodeId {
    // Keep the unfactored IR as a benchmark control.
    #[cfg(any(test, feature = "internal-testing"))]
    if !super::VM_ENABLED.get() {
        return terms.into_iter().fold(arena.lit(0.), |mask, (test, bit)| {
            arena.bin(Bin::Add, mask, arena.branch(test, arena.lit(bit as f64), arena.lit(0.)))
        });
    }
    let mut mask = None;
    let mut accepted = 0;
    while let Some((expr, bit)) = terms.pop() {
        if let Op::Const(n) = arena.nodes()[expr] {
            if n != 0. {
                accepted |= bit;
            }
            continue;
        }
        let part = if let Some((test, a, b)) = arena.conditional(expr) {
            let mut yes = vec![(a, bit)];
            let mut no = vec![(b, bit)];
            terms.retain(|(other, bit)| {
                if let Some((c, x, y)) = arena.conditional(*other)
                    && arena.same(test, c)
                {
                    yes.push((x, *bit));
                    no.push((y, *bit));
                    return false;
                }
                true
            });
            if yes.len() > 1 {
                arena.branch(test, factor(arena, yes), factor(arena, no))
            } else {
                arena.branch(expr, arena.lit(bit as f64), arena.lit(0.))
            }
        } else {
            let mut bits = bit;
            terms.retain(|(other, other_bit)| {
                if arena.same(expr, *other) {
                    bits |= other_bit;
                    return false;
                }
                true
            });
            arena.branch(expr, arena.lit(bits as f64), arena.lit(0.))
        };
        mask = Some(match mask {
            None => part,
            Some(prev) => arena.bin(Bin::Add, prev, part),
        });
    }
    match mask {
        None => arena.lit(accepted as f64),
        Some(op) if accepted == 0 => op,
        Some(op) => arena.bin(Bin::Add, op, arena.lit(accepted as f64)),
    }
}

/// A compiled group of predicates sharing their feature inputs. A runtime error
/// that decides a predicate rejects the feature, as `Expression::evaluate` does.
pub struct FilterBatch {
    len: usize,
    inputs: InputLayout,
    pub(super) function: Function<0, true>,
    // Whether the mask is one test whose false branch is the constant 0.
    #[cfg(feature = "internal-testing")]
    single_outer_test: bool,
}
impl core::fmt::Debug for FilterBatch {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("FilterBatch").field(&self.inputs.fields).finish()
    }
}
impl FilterBatch {
    /// Whether this predicate can use a batch that rejects on evaluation errors.
    /// A true default requires individual evaluation even for supported bytecode.
    pub fn supports(e: &Expression) -> bool {
        enabled() & FILTERS != 0
            && !e.default.is_truthy()
            && e.compiled.as_ref().is_some_and(|p| p.kind == Boolean && p.inputs.supports_batch())
    }

    /// Return disjoint ranges into the input slice. Evaluate uncovered filters individually.
    #[cfg(any(test, feature = "renderer"))]
    pub fn compile(filters: &[&Expression]) -> Vec<(core::ops::Range<usize>, Self)> {
        Self::compile_batches(filters, None)
    }

    fn compile_batches(filters: &[&Expression], zoom: Option<f64>) -> Vec<(core::ops::Range<usize>, Self)> {
        fn split(
            filters: &[&Expression],
            start: usize,
            zoom: Option<f64>,
            out: &mut Vec<(core::ops::Range<usize>, FilterBatch)>,
        ) {
            if let Some(batch) = FilterBatch::build(filters, zoom) {
                out.push((start..start + filters.len(), batch));
            } else if filters.len() > 2 {
                // A shared frame or program can exceed the budget even if each predicate fits.
                let (left, right) = filters.split_at(filters.len() / 2);
                split(left, start, zoom, out);
                split(right, start + left.len(), zoom, out);
            }
        }
        let mut out = Vec::new();
        for (i, chunk) in filters.chunks(MAX_FILTERS).enumerate() {
            split(chunk, i * MAX_FILTERS, zoom, &mut out);
        }
        out
    }

    /// Slots in input order for this batch only.
    pub fn slots(&self) -> impl Iterator<Item = FilterSlot> {
        (0..self.len).map(|i| FilterSlot(1 << i))
    }

    fn can_specialize(f: &Expression) -> bool {
        // Discarding inactive zoom arms can make an unsupported filter compilable.
        f.expr.ty == Type::Boolean
            && !f.default.is_truthy()
            && (Self::supports(f) || f.dependencies().contains(crate::Dependencies::ZOOM))
    }

    fn build(filters: &[&Expression], zoom: Option<f64>) -> Option<Self> {
        let eligible = if zoom.is_some() { Self::can_specialize } else { Self::supports };
        if filters.is_empty() || filters.len() > MAX_FILTERS || !filters.iter().all(|e| eligible(e)) {
            return None;
        }
        // Even one predicate can benefit from eliminating zoom branches.
        if let [only] = filters
            && (zoom.is_none() || !only.dependencies().contains(crate::Dependencies::ZOOM))
        {
            return None;
        }
        let arena = Arena::default();
        let mut inputs = InputLayout::default();
        // The operands use distinct bits, so addition combines them exactly.
        let mut budget = super::MAX_OPS;
        let mut terms = Vec::with_capacity(filters.len());
        for (i, e) in filters.iter().enumerate() {
            // An evaluation error rejects the feature in this layer only.
            let test = super::Lowering {
                arena: &arena,
                inputs: &mut inputs,
                state: e.global_state.as_ref(),
                on_error: Some(false),
                zoom,
            }
            .lower(&e.expr, Boolean)?;
            if !inputs.supports_batch() {
                return None;
            }
            arena.budget(test, &mut budget)?;
            terms.push((test, 1u32 << i));
        }
        let mask = factor(&arena, terms);
        #[cfg(feature = "internal-testing")]
        let single_outer_test =
            matches!(arena.nodes()[mask], Op::If(_, _, no) if matches!(arena.nodes()[no], Op::Const(0.)));
        let function = Function::build(arena, mask, [], &inputs)?;
        Some(Self {
            inputs,
            function,
            len: filters.len(),
            #[cfg(feature = "internal-testing")]
            single_outer_test,
        })
    }

    /// Evaluate all predicates on one feature, using the zoom for filter evaluation.
    #[cfg(any(test, feature = "renderer"))]
    pub fn evaluate(&self, zoom: f64, geometry: GeometryType, props: &Properties) -> FilterResult {
        self.run(zoom, Some(geometry.as_str()), props, None)
    }

    fn run(
        &self,
        zoom: f64,
        geometry: Option<&str>,
        props: &Properties,
        local: Option<&mut BoundDictionary>,
    ) -> FilterResult {
        count(2);
        let mut frame = [[0.; 2]; CAP];
        if self.inputs.fill(local, zoom, geometry, Some(props), &mut frame).is_some()
            && let Some(mask) = self.function.eval(&frame, &mut [])
        {
            count(3);
            return FilterResult(mask as u32);
        }
        count(4);
        FilterResult(FALLBACK)
    }
}

/// Inspection for tests, with the `internal-testing` feature.
#[cfg(feature = "internal-testing")]
#[doc(hidden)]
impl FilterBatch {
    pub fn field_count(&self) -> usize {
        self.inputs.fields.len()
    }
    /// This shape branches once and contributes no bits on the false path.
    pub fn single_outer_test(&self) -> bool {
        self.single_outer_test
    }
    pub fn has_bytecode(&self) -> bool {
        matches!(self.function.code, super::Code::Bytecode(_))
    }
}

#[cfg(feature = "internal-testing")]
#[doc(hidden)]
#[cfg(any(test, feature = "renderer"))]
impl LineProgram {
    pub fn field_count(&self) -> usize {
        self.inputs.fields.len()
    }
    pub fn has_bytecode(&self) -> bool {
        matches!(self.function.code, super::Code::Bytecode(_))
    }
}

#[cfg(test)]
mod tests {
    use crate::compiler::{Op, same};

    #[test]
    fn matching_indices_preserve_slot_order_and_bailouts() {
        use super::{FALLBACK, FilterResult, FilterSlot, MAX_FILTERS};
        for index in 0..MAX_FILTERS {
            assert_eq!(FilterSlot(1 << index).index(), index);
        }
        assert!(FilterResult(FALLBACK).matching_indices().is_none());
        assert_eq!(FilterResult(0).matching_indices().unwrap().next(), None);
        assert!(FilterResult(1 << 30 | 5).matching_indices().unwrap().eq([0, 2, 30]));
    }

    #[test]
    fn signed_zero_constants_differ() {
        assert!(!same(&[], &Op::Const(0.), &Op::Const(-0.)));
    }
}

#[cfg(feature = "archive")]
mod wire_schema {
    use super::*;
    use crate::archive::{Corrupt, Reader, Result, Wire, Writer};
    #[cfg(any(test, feature = "renderer"))]
    variants!(LineOutput {
        0 => Opacity, 1 => Width, 2 => Gap, 3 => Offset, 4 => Blur, 5 => Color,
    });
    #[cfg(any(test, feature = "renderer"))]
    record!(PartialLinePlan { program, remaining, ramp });
    impl Wire for FilterBatch {
        fn put(&self, w: &mut Writer) -> Result<()> {
            w.put(&self.len)?;
            w.put(&self.inputs)?;
            self.function.save(w)
        }
        fn get(r: &mut Reader<'_>) -> Result<Self> {
            let len = r.get::<usize>()?;
            if !(1..=MAX_FILTERS).contains(&len) {
                return Err(Corrupt);
            }
            let inputs = r.get()?;
            let function = Function::restore(r, &inputs, len)?;
            Ok(Self {
                len,
                inputs,
                function,
                #[cfg(feature = "internal-testing")]
                single_outer_test: false,
            })
        }
    }
    #[cfg(any(test, feature = "renderer"))]
    impl Wire for LineProgram {
        fn put(&self, w: &mut Writer) -> Result<()> {
            w.put(&self.fixed_zoom)?;
            w.put(&self.inputs)?;
            self.function.save(w)
        }
        fn get(r: &mut Reader<'_>) -> Result<Self> {
            let fixed_zoom = r.get()?;
            let inputs = r.get()?;
            let function = Function::restore(r, &inputs, 0)?;
            Ok(Self { fixed_zoom, inputs, function })
        }
    }
}
