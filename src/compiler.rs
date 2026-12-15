//! Lower checked expressions to portable bytecode. Unsupported expressions and
//! failed runtime guards fall back to the original evaluator.
use super::{
    EvalCtx, Expr, Interpolation, Node, Object, Type, Value,
    expression::{Cases, CmpOp, MAX_INLINE_ITEMS},
};
use crate::GeometryType;
#[cfg(any(test, feature = "internal-testing", feature = "internal-verify-vm"))]
use std::cell::Cell;
use std::sync::Arc;
mod bytecode;
mod color_match;
pub(crate) use color_match::{Palette, ScanColors};
mod cse;
pub mod fused;
pub(super) mod label;
pub(super) mod tile_inputs;
pub(super) mod zoom;
#[cfg(any(test, feature = "internal-testing", feature = "internal-verify-vm"))]
thread_local! {
    // Read only at construction. 0 = AST, 1 = compiled.
    #[cfg(any(test, feature = "internal-testing"))]
    #[doc(hidden)]
    pub static MODE: Cell<u8> = const {Cell::new(1)};
    #[cfg(any(test, feature = "internal-testing"))]
    #[doc(hidden)]
    pub static VM_ENABLED: Cell<bool> = const { Cell::new(true) };
    static COUNTS: Cell<[usize;5]> = const {Cell::new([0;5])};
}
/// Read and reset the counters for compilation attempts, lowered programs, evaluation attempts, fast results and fallbacks.
#[cfg(any(test, feature = "internal-testing", feature = "internal-verify-vm"))]
#[doc(hidden)]
pub fn counts() -> [usize; 5] {
    COUNTS.replace([0; 5])
}
fn count(_index: usize) {
    #[cfg(any(test, feature = "internal-testing", feature = "internal-verify-vm"))]
    {
        let mut a = COUNTS.get();
        a[_index] += 1;
        COUNTS.set(a);
    }
}

const CAP: usize = 16;
const MAX_OPS: usize = 1024;
type InputFrame = [[f64; 2]; CAP];
const MISSING: f64 = 0.;
const NULL: f64 = 1.;
const NUM: f64 = 2.;
const BOOL: f64 = 3.;
const STR: f64 = 4.;
const OTHER: f64 = 5.;
#[derive(Debug, PartialEq, Eq)]
enum InputField {
    Property(Arc<str>),
    Geometry,
    Zoom,
}

// Unbound globals occupy slots from the end of the frame. This leaves the
// feature and dictionary loops independent of the evaluation context.
#[derive(Debug, PartialEq, Eq)]
struct GlobalInput {
    key: Arc<str>,
    // Distinct strings outside the program's alphabet have the same interned
    // ID. Compare original values for equality between two runtime inputs.
    compare_with: Option<Arc<str>>,
}

#[derive(Default, Debug)]
struct InputLayout {
    fields: Vec<InputField>,
    strings: Vec<Arc<str>>,
    literals: Vec<Value>,
    nodes: usize,
    binding: tile_inputs::TileBinding,
    // Whether any field reads a feature property.
    properties: bool,
    // Once the dictionary has filled the property slots, only these two
    // feature inputs can remain. Remember their positions at compile time.
    zoom_slot: Option<u8>,
    geometry_slot: Option<u8>,
    // Expressions without a feature can still use global state.
    uses_globals: bool,
    runtime_globals: Vec<GlobalInput>,
}
impl InputLayout {
    // Lowering only appends to the pools. The tile binding is populated at runtime.
    // Destructure exhaustively so new layout fields require a rollback decision.
    fn try_lower<T>(&mut self, lower: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let Self {
            fields,
            strings,
            literals,
            runtime_globals,
            nodes,
            properties,
            zoom_slot,
            geometry_slot,
            uses_globals,
            binding: _,
        } = self;
        let lengths = (fields.len(), strings.len(), literals.len(), runtime_globals.len());
        let state = (*nodes, *properties, *zoom_slot, *geometry_slot, *uses_globals);
        let result = lower(self);
        if result.is_none() {
            self.fields.truncate(lengths.0);
            self.strings.truncate(lengths.1);
            self.literals.truncate(lengths.2);
            self.runtime_globals.truncate(lengths.3);
            (self.nodes, self.properties, self.zoom_slot, self.geometry_slot, self.uses_globals) = state;
        }
        result
    }

    fn field(&mut self, field: InputField) -> Option<usize> {
        if let Some(i) = self.fields.iter().position(|k| k == &field) {
            return Some(i);
        }
        if self.fields.len() + self.runtime_globals.len() >= CAP {
            return None;
        }
        let slot = self.fields.len() as u8;
        match field {
            InputField::Property(_) => self.properties = true,
            InputField::Zoom => self.zoom_slot = Some(slot),
            InputField::Geometry => self.geometry_slot = Some(slot),
        }
        self.fields.push(field);
        Some(self.fields.len() - 1)
    }
    fn global(&mut self, key: &str, compare_with: Option<Arc<str>>) -> Option<usize> {
        self.uses_globals = true;
        let index = self.runtime_globals.iter().position(|g| &*g.key == key && g.compare_with == compare_with);
        if let Some(i) = index {
            return Some(CAP - 1 - i);
        }
        if self.fields.len() + self.runtime_globals.len() >= CAP {
            return None;
        }
        self.runtime_globals.push(GlobalInput { key: key.into(), compare_with });
        Some(CAP - self.runtime_globals.len())
    }
    fn string(&mut self, s: &str) -> f64 {
        if let Some(i) = self.strings.iter().position(|k| &**k == s) {
            return i as f64;
        }
        self.strings.push(s.into());
        (self.strings.len() - 1) as f64
    }
    #[inline]
    fn fill(
        &self,
        local: Option<&mut tile_inputs::BoundDictionary>,
        zoom: f64,
        geometry: Option<&str>,
        props: Option<&super::Properties>,
        frame: &mut InputFrame,
    ) -> Option<()> {
        if self.properties
            && let Some(super::Properties::Tags(table, start, end)) = props
            && self.binding.enabled(table, *start, *end)
        {
            self.binding.fill(self, table, *start, *end, frame, local)?;
            if let Some(i) = self.zoom_slot {
                frame[i as usize] = [NUM, zoom];
            }
            if let Some(i) = self.geometry_slot {
                frame[i as usize] = geometry.map_or([NULL, 0.], |s| [STR, self.string_id(s)]);
            }
            return Some(());
        }
        self.fill_fields(zoom, geometry, props, frame)
    }

    fn fill_fields(
        &self,
        zoom: f64,
        geometry: Option<&str>,
        props: Option<&super::Properties>,
        frame: &mut InputFrame,
    ) -> Option<()> {
        for (dst, src) in frame.iter_mut().zip(&self.fields) {
            *dst = match src {
                InputField::Zoom => [NUM, zoom],
                InputField::Geometry => geometry.map_or([NULL, 0.], |s| [STR, self.string_id(s)]),
                InputField::Property(k) => match props.and_then(|p| match p {
                    // On small objects a scan of the dense entries avoids hashing
                    // each property name on every evaluation.
                    super::Properties::Object(o) if o.len() <= 4 => {
                        o.iter().find_map(|(key, v)| (key == k).then_some(v))
                    }
                    _ => p.get(k),
                }) {
                    None => [MISSING, 0.],
                    Some(v) => encode(v, |s| self.string_id(s))?,
                },
            };
        }
        Some(())
    }
    fn string_id(&self, s: &str) -> f64 {
        self.strings.iter().position(|k| &**k == s).map_or(-1., |i| i as f64)
    }
}
#[inline]
fn encode(value: &Value, id: impl FnOnce(&str) -> f64) -> Option<[f64; 2]> {
    Some(match value {
        Value::Null => [NULL, 0.],
        Value::Number(n) => [NUM, *n],
        Value::Bool(b) => [BOOL, flag(*b)],
        Value::String(s) => [STR, id(s)],
        Value::ResolvedImage(_) => return None,
        _ => [OTHER, 0.],
    })
}
#[inline]
fn compare(op: CmpOp, x: f64, y: f64) -> bool {
    match op {
        CmpOp::Eq => x == y,
        CmpOp::Ne => x != y,
        CmpOp::Lt => x < y,
        CmpOp::Gt => x > y,
        CmpOp::Le => x <= y,
        CmpOp::Ge => x >= y,
    }
}

fn flag(b: bool) -> f64 {
    if b { 1. } else { 0. }
}

// Booleans use numeric flags and choices use indices into the literal pool.
// A guard can trigger tree evaluation only on an executed path.
#[derive(Debug, Clone, Copy, PartialEq)]
enum ResultKind {
    Number,
    Boolean,
    Choice,
    Image,
}
use ResultKind::{Boolean, Choice, Image, Number};
type R = Arc<Op>;
#[derive(Debug, Clone, Copy, PartialEq)]
enum Unary {
    Neg,
    Abs,
    Sqrt,
    Floor,
    Ceil,
    Round,
}
impl Unary {
    #[inline]
    fn apply(self, x: f64) -> f64 {
        match self {
            Self::Neg => -x,
            Self::Abs => x.abs(),
            Self::Sqrt => x.sqrt(),
            Self::Floor => x.floor(),
            Self::Ceil => x.ceil(),
            Self::Round => crate::compound::style_round(x),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Min,
    Max,
    Compare(CmpOp),
}
impl Bin {
    #[inline]
    fn apply(self, a: f64, b: f64) -> f64 {
        match self {
            Bin::Add => a + b,
            Bin::Sub => a - b,
            Bin::Mul => a * b,
            Bin::Div => a / b,
            Bin::Rem => a % b,
            Bin::Pow => crate::value::number::js_pow(a, b),
            Bin::Min => crate::value::number::js_min(a, b),
            Bin::Max => crate::value::number::js_max(a, b),
            Bin::Compare(op) => flag(compare(op, a, b)),
        }
    }
}

#[derive(Debug)]
enum Op {
    // Each binding has a distinct Local node. The emitters use its identity,
    // never structural equality, to find the saved value.
    Bind { value: R, local: R, body: R },
    Local,
    Const(f64),
    Load(usize, usize),
    Lookup(R, Arc<NumberLookup>),
    Binary(Bin, R, R),
    Lerp { from: R, factor: R, to: R },
    Unary(Unary, R),
    If(R, R, R),
    Guard(R, R),
}
#[derive(Debug)]
struct NumberLookup {
    cases: Arc<[(f64, u32)]>,
    // Encoded VM values. Color and string choices index the program's literals.
    outputs: Box<[f64]>,
    fallback: f64,
}

impl NumberLookup {
    fn get(&self, number: f64) -> f64 {
        crate::expression::number_case(&self.cases, number).map_or(self.fallback, |index| self.outputs[index])
    }

    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cases, &other.cases)
            && self.fallback.to_bits() == other.fallback.to_bits()
            && self.outputs.iter().map(|v| v.to_bits()).eq(other.outputs.iter().map(|v| v.to_bits()))
    }
}

// IR equality assumes a shared input schema and compares float bits to preserve the sign of zero.
fn same(a: &Op, b: &Op) -> bool {
    match (a, b) {
        (Op::Const(x), Op::Const(y)) => x.to_bits() == y.to_bits(),
        (Op::Load(i, j), Op::Load(k, l)) => (i, j) == (k, l),
        (Op::Lookup(a, x), Op::Lookup(b, y)) => x.same(y) && same(a, b),
        (Op::Binary(x, l, r), Op::Binary(y, u, v)) => x == y && same(l, u) && same(r, v),
        (Op::Unary(u, x), Op::Unary(v, y)) => u == v && same(x, y),
        (Op::If(x, l, r), Op::If(y, u, v))
        | (Op::Lerp { from: x, factor: l, to: r }, Op::Lerp { from: y, factor: u, to: v }) => {
            same(x, y) && same(l, u) && same(r, v)
        }
        (Op::Guard(l, r), Op::Guard(u, v)) => same(l, u) && same(r, v),
        _ => false,
    }
}

fn lit(x: f64) -> R {
    Arc::new(Op::Const(x))
}
fn tag(i: usize) -> R {
    Arc::new(Op::Load(i, 0))
}
fn data(i: usize) -> R {
    Arc::new(Op::Load(i, 1))
}
fn bin(op: Bin, x: R, y: R) -> R {
    Arc::new(Op::Binary(op, x, y))
}
fn cmp(op: CmpOp, x: R, y: R) -> R {
    if let (Op::Const(a), Op::Const(b)) = (&*x, &*y) {
        return lit(flag(compare(op, *a, *b)));
    }
    bin(Bin::Compare(op), x, y)
}
fn test(i: usize, t: f64) -> R {
    cmp(CmpOp::Eq, tag(i), lit(t))
}
fn branch(cond: R, a: R, b: R) -> R {
    if let Op::Const(v) = *cond {
        return if v != 0. { a } else { b };
    }
    Arc::new(Op::If(cond, a, b))
}
fn guard(cond: R, v: R) -> R {
    if matches!(*cond, Op::Const(1.)) {
        return v;
    }
    Arc::new(Op::Guard(cond, v))
}
fn check_kind(k: ResultKind) -> Option<f64> {
    match k {
        Number => Some(NUM),
        Boolean => Some(BOOL),
        Choice | Image => None,
    }
}
impl Op {
    fn run(&self, f: &InputFrame) -> Option<f64> {
        self.run_in(f, None)
    }
    fn run_in(&self, f: &InputFrame, local: Option<f64>) -> Option<f64> {
        Some(match self {
            Self::Bind { value, body, .. } => body.run_in(f, Some(value.run_in(f, local)?))?,
            Self::Local => local?,
            Self::Const(n) => *n,
            Self::Load(i, j) => f[*i][*j],
            Self::Lookup(value, table) => table.get(value.run_in(f, local)?),
            Self::Unary(op, x) => op.apply(x.run_in(f, local)?),
            Self::Lerp { from, factor, to } => {
                let a = from.run_in(f, local)?;
                a + factor.run_in(f, local)? * (to.run_in(f, local)? - a)
            }
            Self::If(c, a, b) => {
                if c.run_in(f, local)? != 0. {
                    a.run_in(f, local)?
                } else {
                    b.run_in(f, local)?
                }
            }
            Self::Guard(c, v) => {
                if c.run_in(f, local)? == 0. {
                    return None;
                }
                v.run_in(f, local)?
            }
            Self::Binary(op, l, r) => {
                let (a, b) = (l.run_in(f, local)?, r.run_in(f, local)?);
                op.apply(a, b)
            }
        })
    }
    fn budget(&self, left: &mut usize) -> Option<()> {
        *left = left.checked_sub(1)?;
        match self {
            Self::If(c, a, b) | Self::Lerp { from: c, factor: a, to: b } => {
                c.budget(left)?;
                a.budget(left)?;
                b.budget(left)?
            }
            Self::Binary(_, a, b) | Self::Guard(a, b) | Self::Bind { value: a, body: b, .. } => {
                a.budget(left)?;
                b.budget(left)?
            }
            Self::Unary(_, x) | Self::Lookup(x, _) => x.budget(left)?,
            _ => (),
        }
        Some(())
    }
}
fn literal(e: &Expr) -> Option<&Value> {
    if let Node::Literal(v) = &e.node { Some(v) } else { None }
}
fn prop(e: &Expr) -> Option<InputField> {
    let Value::String(s) = literal(e)? else { return None };
    Some(InputField::Property(s.clone()))
}
fn unwrapped(mut e: &Expr) -> Option<&Expr> {
    for _ in 0..64 {
        match &e.node {
            Node::Var { bound, .. } => e = bound,
            Node::Let { result, .. } => e = result,
            _ => return Some(e),
        }
    }
    None
}
// Both the compiler and the reuse check must select the same arm at a stop.
fn zoom_step(e: &Expr, zoom: f64) -> Option<(&Expr, std::ops::Range<f64>)> {
    let Node::Step { input, labels, outputs, .. } = &e.node else { return None };
    if unwrapped(input)?.compound_name() != Some("zoom") {
        return None;
    }
    let i = labels.partition_point(|&stop| stop <= zoom).saturating_sub(1);
    let end = labels.get(i + 1).copied().unwrap_or(f64::INFINITY);
    Some((&outputs[i], labels[i]..end))
}

enum Input<'a> {
    FeatureField(InputField),
    Global(&'a str),
}
fn get(e: &Expr) -> Option<Input<'_>> {
    match &unwrapped(e)?.node {
        Node::Compound { name, args, .. } if *name == "get" && args.len() == 1 => {
            prop(&args[0]).map(Input::FeatureField)
        }
        Node::Compound { name, .. } if *name == "geometry-type" => Some(Input::FeatureField(InputField::Geometry)),
        Node::GlobalState(key) => Some(Input::Global(key)),
        _ => None,
    }
}
fn fixed<'a>(e: &'a Expr, state: Option<&'a Object>) -> Option<&'a Value> {
    match &unwrapped(e)?.node {
        Node::GlobalState(key) => Some(state?.get(key.as_str()).unwrap_or(&Value::Null)),
        _ => literal(e),
    }
}
// `typeof` of an input.
fn type_of(e: &Expr) -> Option<Input<'_>> {
    match &e.node {
        Node::Compound { name, args, .. } if *name == "typeof" && args.len() == 1 => get(&args[0]),
        _ => None,
    }
}
// A single-argument number assertion of an input, which fails with an
// error unless the input is a number.
fn asserted_number(e: &Expr) -> Option<Input<'_>> {
    match &e.node {
        Node::Assertion { args, .. } if e.ty == Type::Number && args.len() == 1 => get(&args[0]),
        _ => None,
    }
}
// A fused program shares one schema, but each expression can bind a different
// global state. Keep the binding local to this traversal.
struct Lowering<'a> {
    inputs: &'a mut InputLayout,
    state: Option<&'a Arc<Object>>,
    // The value that an evaluation error at this node must produce when it
    // determines the result of the entire predicate.
    on_error: Option<bool>,
    // Only set for programs guarded by a zoom check.
    zoom: Option<f64>,
}

impl InputLayout {
    fn count_node(&mut self) -> Option<()> {
        self.nodes += 1;
        (self.nodes <= 256).then_some(())
    }
}

impl Lowering<'_> {
    // A bound global is a constant pair in the same representation as a frame
    // slot. Unbound expressions read the current context on every evaluation.
    fn read(&mut self, input: Input<'_>) -> Option<(R, R)> {
        let i = match input {
            Input::FeatureField(field) => self.inputs.field(field)?,
            Input::Global(key) => {
                if let Some(state) = self.state {
                    self.inputs.uses_globals = true;
                    let value = state.get(key).unwrap_or(&Value::Null);
                    let [ty, x] = encode(value, |s| self.inputs.string(s))?;
                    return Some((lit(ty), lit(x)));
                }
                self.inputs.global(key, None)?
            }
        };
        Some((tag(i), data(i)))
    }

    // A match tests the type of the first non-null value. A wrong type
    // selects "otherwise" rather than advancing to the next coalesce input.
    fn match_input(&mut self, input: &Expr, cases: &Cases) -> Option<(R, R)> {
        let Node::Coalesce(args) = &unwrapped(input)?.node else {
            return self.read(get(input)?);
        };
        let (last, rest) = args.split_last()?;
        if args.len() > 64 {
            return None;
        }
        let (mut ty, mut value) = if let Some(v) = literal(last) {
            let selected = match v {
                Value::Number(n) => cases.number(*n),
                Value::String(s) => cases.string(s),
                _ => None,
            };
            // A missing field and an unmatched default select the same arm.
            if selected.is_none()
                && let [first] = rest
            {
                return self.read(get(first)?);
            }
            let [t, x] = encode(v, |s| self.inputs.string(s))?;
            (lit(t), lit(x))
        } else {
            self.read(get(last)?)?
        };
        for arg in rest.iter().rev() {
            let (t, x) = self.read(get(arg)?)?;
            let absent = cmp(CmpOp::Le, t.clone(), lit(NULL));
            ty = branch(absent.clone(), ty, t);
            value = branch(absent, value, x);
        }
        Some((ty, value))
    }

    fn select_match(&mut self, (ty, value): (R, R), cases: &Cases, outputs: &[R], fallback: R) -> R {
        let (labels, expected): (Vec<_>, _) = match cases {
            Cases::Numbers(c) => (c.iter().map(|&(n, j)| (n, j)).collect(), NUM),
            Cases::Strings(c) => (c.iter().map(|(s, j)| (self.inputs.string(s), *j)).collect(), STR),
        };
        // A single arm may have many labels and large subexpressions.
        // Branch once so neither output is expanded more than once.
        if let [yes] = outputs
            && (!matches!(*fallback, Op::Const(_)) || !matches!(**yes, Op::Const(_)))
        {
            let mut found = lit(0.);
            for (label, _) in labels {
                found = branch(cmp(CmpOp::Eq, value.clone(), lit(label)), lit(1.), found);
            }
            let test = branch(cmp(CmpOp::Eq, ty, lit(expected)), found, lit(0.));
            return branch(test, yes.clone(), fallback);
        }
        let mut r = fallback.clone();
        for (x, j) in labels {
            r = branch(cmp(CmpOp::Eq, value.clone(), lit(x)), outputs[j as usize].clone(), r);
        }
        branch(cmp(CmpOp::Eq, ty, lit(expected)), r, fallback)
    }

    fn equal_value(&mut self, ty: R, value: R, v: &Value) -> Option<R> {
        let (t, x) = match v {
            Value::Number(n) => (NUM, *n),
            Value::String(s) => (STR, self.inputs.string(s)),
            Value::Bool(b) => (BOOL, flag(*b)),
            Value::Null => return Some(cmp(CmpOp::Le, ty, lit(NULL))),
            _ => return None,
        };
        Some(branch(cmp(CmpOp::Eq, ty, lit(t)), cmp(CmpOp::Eq, value, lit(x)), lit(0.)))
    }
    fn membership(&mut self, ty: R, x: R, items: &[Value]) -> Option<R> {
        if items.len() > MAX_INLINE_ITEMS {
            return None;
        }
        let mut result = lit(0.);
        for item in items.iter().rev() {
            result = branch(self.equal_value(ty.clone(), x.clone(), item)?, lit(1.), result);
        }
        Some(result)
    }
    fn encode_constant(&mut self, k: ResultKind, v: &Value) -> Option<f64> {
        match (k, v) {
            (Number, Value::Number(x)) => Some(*x),
            (Boolean, Value::Bool(b)) => Some(flag(*b)),
            (Choice, Value::Color(_) | Value::String(_) | Value::Array(_) | Value::NumberArray(_))
            | (Image, Value::ResolvedImage(_) | Value::Null) => {
                self.inputs.literals.push(v.clone());
                Some((self.inputs.literals.len() - 1) as f64)
            }
            _ => None,
        }
    }
    fn constant(&mut self, k: ResultKind, v: &Value) -> Option<R> {
        self.encode_constant(k, v).map(lit)
    }
    fn lower(&mut self, e: &Expr, k: ResultKind) -> Option<R> {
        // Only the boolean connectives pass this on to their operands.
        let on_error = self.on_error.take();
        self.inputs.count_node()?;
        if let Some(zoom) = self.zoom
            && let Some((selected, _)) = zoom_step(e, zoom)
        {
            self.on_error = on_error;
            return self.lower(selected, k);
        }
        if let Some(field) = get(e) {
            let (ty, value) = self.read(field)?;
            return Some(guard(cmp(CmpOp::Eq, ty, lit(check_kind(k)?)), value));
        }
        Some(match &e.node {
            Node::Literal(v) => self.constant(k, v)?,
            // An explicit image reads availability after selection. An implicit
            // string conversion never consults the image list and can be folded.
            Node::Image(name) if k == Image && name.ty == Type::String => self.lower(name, Choice)?,
            Node::Coercion { args, .. }
                if k == Image && matches!(args.as_slice(), [arg] if matches!(literal(arg), Some(Value::String(_)))) =>
            {
                self.constant(Image, &e.evaluate(&EvalCtx::default()).ok()?)?
            }
            Node::Var { bound, .. } => self.lower(bound, k)?,
            Node::Let { result, .. } => self.lower(result, k)?,
            Node::Coercion { args, .. } | Node::Assertion { args, .. }
                if self.state.is_some()
                    && args.len() == 1
                    && matches!(unwrapped(&args[0])?.node, Node::GlobalState(_)) =>
            {
                // Use the AST's conversions (including CSS colors). An invalid
                // conversion must still fail only if its branch is selected.
                self.inputs.uses_globals = true;
                let mut ctx = EvalCtx::default();
                ctx.globals.global_state = self.state.cloned().map(crate::GlobalState);
                let Ok(v) = e.evaluate(&ctx) else { return Some(guard(lit(0.), lit(0.))) };
                self.constant(k, &v)?
            }
            Node::Assertion { args, .. }
                if args.len() <= 64 && matches!((&e.ty, k), (Type::Number, Number) | (Type::Boolean, Boolean)) =>
            {
                let (last, first) = args.split_last()?;
                let mut r = self.lower(last, k)?;
                for a in first.iter().rev() {
                    let (ty, value) = self.read(get(a)?)?;
                    r = branch(cmp(CmpOp::Eq, ty, lit(check_kind(k)?)), value, r);
                }
                r
            }
            Node::Coercion { args, .. } if e.ty == Type::Number && k == Number => {
                // Numbers, booleans, null and missing properties already carry
                // their numeric value. Strings, arrays and NaN need the full
                // conversion rules, including any later fallback arguments.
                let (ty, x) = self.read(get(args.first()?)?)?;
                let number = guard(cmp(CmpOp::Eq, x.clone(), x.clone()), x);
                guard(cmp(CmpOp::Le, ty, lit(BOOL)), number)
            }
            Node::In { needle, haystack, .. } if k == Boolean => {
                let Value::Array(items) = literal(haystack)? else { return None };
                let (ty, x) = self.read(get(needle)?)?;
                let result = self.membership(ty.clone(), x, items)?;
                // An object or array needle is an error even for an empty list.
                guard(cmp(CmpOp::Le, ty, lit(STR)), result)
            }
            // Even a single unavailable image can turn into its requested name.
            Node::Coalesce(args) if k != Image && args.len() <= 64 => {
                let (last, first) = args.split_last()?;
                let mut r = self.lower(last, k)?;
                for a in first.iter().rev() {
                    let (ty, value) = self.read(get(a)?)?;
                    let is_null = cmp(CmpOp::Le, ty.clone(), lit(NULL));
                    r = branch(is_null, r, guard(cmp(CmpOp::Eq, ty, lit(check_kind(k)?)), value));
                }
                r
            }
            Node::Case { branches, otherwise } => {
                let mut r = self.lower(otherwise, k)?;
                for (c, v) in branches.iter().rev() {
                    r = branch(self.lower(c, Boolean)?, self.lower(v, k)?, r)
                }
                r
            }
            Node::Match { input, cases: cases @ Cases::Numbers(labels), outputs, otherwise } if labels.len() > 64 => {
                let fallback = self.encode_constant(k, literal(otherwise)?)?;
                let outputs = outputs
                    .iter()
                    .map(|output| self.encode_constant(k, literal(output)?))
                    .collect::<Option<Box<[_]>>>()?;
                let (ty, value) = self.match_input(input, cases)?;
                let table = NumberLookup { cases: labels.clone(), outputs, fallback };
                branch(cmp(CmpOp::Eq, ty, lit(NUM)), Arc::new(Op::Lookup(value, Arc::new(table))), lit(fallback))
            }
            Node::Match { input, cases, outputs, otherwise, .. } if cases.len() <= 64 => {
                let (ty, value) = self.match_input(input, cases)?;
                let fallback = self.lower(otherwise, k)?;
                let outputs = outputs.iter().map(|v| self.lower(v, k)).collect::<Option<Vec<_>>>()?;
                self.select_match((ty, value), cases, &outputs, fallback)
            }
            Node::Comparison { op, lhs, rhs, collator: None, .. } if k == Boolean => {
                let bound = self.state.map(Arc::as_ref);
                // An assertion error ends the predicate with a known value, so a
                // failed type check need not leave the compiled code.
                if let Some(value) = on_error {
                    for (a, b, swap) in [(lhs, rhs, false), (rhs, lhs, true)] {
                        if let (Some(f), Some(Value::Number(n))) = (asserted_number(a), fixed(b, bound)) {
                            let (ty, x) = self.read(f)?;
                            let (x, y) = if swap { (lit(*n), x) } else { (x, lit(*n)) };
                            return Some(branch(cmp(CmpOp::Eq, ty, lit(NUM)), cmp(*op, x, y), lit(flag(value))));
                        }
                    }
                }
                if !op.is_order() {
                    // typeof never names these four types for any other tag.
                    for (a, b) in [(lhs, rhs), (rhs, lhs)] {
                        if let (Some(f), Some(Value::String(name))) = (type_of(a), fixed(b, bound)) {
                            let (ty, _) = self.read(f)?;
                            let eq = match &**name {
                                "null" => cmp(CmpOp::Le, ty, lit(NULL)),
                                "number" => cmp(CmpOp::Eq, ty, lit(NUM)),
                                "string" => cmp(CmpOp::Eq, ty, lit(STR)),
                                "boolean" => cmp(CmpOp::Eq, ty, lit(BOOL)),
                                _ => return None,
                            };
                            return Some(if *op == CmpOp::Eq { eq } else { cmp(CmpOp::Eq, eq, lit(0.)) });
                        }
                    }
                    for (a, b) in [(lhs, rhs), (rhs, lhs)] {
                        let Some(field) = get(a) else { continue };
                        let eq = if let Some(v) = fixed(b, bound) {
                            let (ty, value) = self.read(field)?;
                            self.equal_value(ty, value, v)?
                        } else if let (Input::FeatureField(InputField::Property(key)), Some(Input::Global(global))) =
                            (field, get(b))
                        {
                            data(self.inputs.global(global, Some(key))?)
                        } else {
                            continue;
                        };
                        return Some(if *op == CmpOp::Eq { eq } else { cmp(CmpOp::Eq, eq, lit(0.)) });
                    }
                }
                let ty =
                    if !op.is_order() && lhs.ty == Type::Boolean && rhs.ty == Type::Boolean { Boolean } else { Number };
                cmp(*op, self.lower(lhs, ty)?, self.lower(rhs, ty)?)
            }
            Node::Step { input, labels, outputs, .. } if labels.len() >= 2 && labels.len() <= 32 => {
                let x = self.lower(input, Number)?;
                let mut r = self.lower(outputs.last()?, k)?;
                for j in (1..labels.len()).rev() {
                    r = branch(cmp(CmpOp::Lt, x.clone(), lit(labels[j])), self.lower(&outputs[j - 1], k)?, r);
                }
                guard(cmp(CmpOp::Eq, x.clone(), x), r)
            }
            Node::Interpolate(n) if k == Choice && e.ty == Type::Color => self.color_match(n, self.zoom?)?,
            Node::Interpolate(n)
                if k == Number && (2..=32).contains(&n.labels.len()) && n.labels.windows(2).all(|w| w[0] < w[1]) =>
            {
                let (input, labels, outputs) = (&n.input, &n.labels, &n.outputs);
                // At an interior stop the original evaluator still evaluates
                // both endpoints, even if the factor is zero.
                if let Some(z) = self.zoom
                    && z != 0.
                    && unwrapped(input)?.compound_name() == Some("zoom")
                {
                    if z <= labels[0] {
                        return self.lower(&outputs[0], Number);
                    }
                    if z >= *labels.last()? {
                        return self.lower(outputs.last()?, Number);
                    }
                    let i = labels.partition_point(|&stop| stop <= z).checked_sub(1)?;
                    return self.interval(&outputs[i..=i + 1], lit(n.factor(z, i)));
                }
                let base = match n.interpolation {
                    Interpolation::Linear => 1.,
                    Interpolation::Exponential(base) if base.is_finite() && base > 0. => base,
                    _ => return None,
                };
                let x = self.lower(input, Number)?;
                let mut v = outputs.iter().map(|e| self.lower(e, Number)).collect::<Option<Vec<_>>>()?;
                let shared = cse::extract(&mut v);
                let mut r = v.last()?.clone();
                for j in (1..labels.len()).rev() {
                    let a = v[j - 1].clone();
                    let progress = bin(Bin::Sub, x.clone(), lit(labels[j - 1]));
                    let t = if let Some(denominators) = &n.exponential_denominators {
                        let scaled = bin(Bin::Sub, bin(Bin::Pow, lit(base), progress), lit(1.));
                        bin(Bin::Div, scaled, lit(denominators[j - 1]))
                    } else {
                        bin(Bin::Div, progress, lit(labels[j] - labels[j - 1]))
                    };
                    let y = Arc::new(Op::Lerp { from: a, factor: t, to: v[j].clone() });
                    r = branch(cmp(CmpOp::Lt, x.clone(), lit(labels[j])), y, r);
                }
                let r = branch(cmp(CmpOp::Le, x.clone(), lit(labels[0])), v[0].clone(), r);
                let r = cse::bind(shared, r);
                guard(cmp(CmpOp::Eq, x.clone(), x), r)
            }
            Node::Compound { name, args, .. } => self.compound(name, args, k, on_error)?,
            _ => return None,
        })
    }
    fn interval(&mut self, outputs: &[Expr], factor: R) -> Option<R> {
        let mut ends = [self.lower(&outputs[0], Number)?, self.lower(&outputs[1], Number)?];
        let shared = cse::extract(&mut ends);
        let [from, to] = ends;
        Some(cse::bind(shared, Arc::new(Op::Lerp { from, factor, to })))
    }

    fn compound(&mut self, name: &str, args: &[Expr], k: ResultKind, on_error: Option<bool>) -> Option<R> {
        Some(match (name, k) {
            ("zoom", Number) => match self.zoom {
                // A half-open interval cannot distinguish signed zeroes.
                Some(z) if z != 0. => lit(z),
                _ => data(self.inputs.field(InputField::Zoom)?),
            },
            ("+" | "*", Number) => {
                let (op, mut r) = if name == "+" { (Bin::Add, lit(0.)) } else { (Bin::Mul, lit(1.)) };
                for a in args {
                    r = bin(op, r, self.lower(a, Number)?);
                }
                r
            }
            ("min" | "max", Number) => {
                let op = if name == "min" { Bin::Min } else { Bin::Max };
                let (first, rest) = args.split_first()?;
                let mut r = self.lower(first, Number)?;
                for arg in rest {
                    r = bin(op, r, self.lower(arg, Number)?);
                }
                r
            }
            ("-" | "abs" | "sqrt" | "floor" | "ceil" | "round", Number) if args.len() == 1 => {
                let op = match name {
                    "-" => Unary::Neg,
                    "abs" => Unary::Abs,
                    "sqrt" => Unary::Sqrt,
                    "floor" => Unary::Floor,
                    "ceil" => Unary::Ceil,
                    _ => Unary::Round,
                };
                Arc::new(Op::Unary(op, self.lower(&args[0], Number)?))
            }
            ("%", Number) => bin(Bin::Rem, self.lower(&args[0], Number)?, self.lower(&args[1], Number)?),
            ("^", Number) => bin(Bin::Pow, self.lower(&args[0], Number)?, self.lower(&args[1], Number)?),
            ("-" | "/", Number) => bin(
                if name == "-" { Bin::Sub } else { Bin::Div },
                self.lower(&args[0], Number)?,
                self.lower(&args[1], Number)?,
            ),
            ("has" | "filter-has", Boolean) if args.len() == 1 => {
                cmp(CmpOp::Ne, tag(self.inputs.field(prop(&args[0])?)?), lit(MISSING))
            }
            ("!", Boolean) => {
                self.on_error = on_error.map(|v| !v);
                cmp(CmpOp::Eq, self.lower(&args[0], Boolean)?, lit(0.))
            }
            ("all" | "any", Boolean) => {
                let all = name == "all";
                let mut r = lit(flag(all));
                for (j, arg) in args.iter().enumerate().rev() {
                    // An operand that evaluates to `value` short-circuits to `value`
                    // unless it is the last one. The others continue to later operands.
                    self.on_error = on_error.filter(|&value| value != all || j + 1 == args.len());
                    let t = self.lower(arg, Boolean)?;
                    r = if all { branch(t, r, lit(0.)) } else { branch(t, lit(1.), r) };
                }
                r
            }
            ("filter-==" | "filter-type-==", Boolean) => {
                let field = if name == "filter-==" { prop(&args[0])? } else { InputField::Geometry };
                let i = self.inputs.field(field)?;
                self.equal_value(tag(i), data(i), literal(args.last()?)?)?
            }
            ("filter-in-small" | "filter-in-large" | "filter-type-in", Boolean) => {
                let i =
                    self.inputs.field(if name == "filter-type-in" { InputField::Geometry } else { prop(&args[0])? })?;
                let Value::Array(v) = literal(args.last()?)? else { return None };
                self.membership(tag(i), data(i), v)?
            }
            ("filter-<" | "filter-<=" | "filter->" | "filter->=", Boolean) => {
                let i = self.inputs.field(prop(&args[0])?)?;
                let Value::Number(n) = literal(&args[1])? else { return None };
                let op = match name {
                    "filter-<" => CmpOp::Lt,
                    "filter-<=" => CmpOp::Le,
                    "filter->" => CmpOp::Gt,
                    _ => CmpOp::Ge,
                };
                branch(test(i, NUM), cmp(op, data(i), lit(*n)), lit(0.))
            }
            _ => return None,
        })
    }
}

fn mode() -> u8 {
    #[cfg(any(test, feature = "internal-testing"))]
    return MODE.get();
    #[cfg(not(any(test, feature = "internal-testing")))]
    1
}

struct Function<const N: usize, const MASK: bool = false> {
    code: Code<N>,
    results: tile_inputs::StringResultCache<N>,
}

enum Code<const N: usize> {
    Bytecode(bytecode::Bytecode),
    Tree(R, [R; N]),
}

impl<const N: usize, const MASK: bool> Function<N, MASK> {
    fn build(ir: R, extra: [R; N], inputs: &InputLayout) -> Option<Self> {
        let mut budget = MAX_OPS;
        ir.budget(&mut budget)?;
        for op in &extra {
            op.budget(&mut budget)?;
        }
        #[cfg(any(test, feature = "internal-testing"))]
        let vm = VM_ENABLED.get();
        #[cfg(not(any(test, feature = "internal-testing")))]
        let vm = true;
        let code = match vm.then(|| bytecode::Bytecode::build(&ir, &extra, MASK)).flatten() {
            Some(code) => Code::Bytecode(code),
            None => Code::Tree(ir, extra),
        };
        Some(Self { code, results: tile_inputs::StringResultCache::new(inputs) })
    }
    fn eval(&self, frame: &InputFrame, extra: &mut [f64; N]) -> Option<f64> {
        let cell = self.results.cell(frame);
        if let Some(&(x, values)) = cell.and_then(std::sync::OnceLock::get) {
            *extra = values;
            return Some(x);
        }
        let x = match &self.code {
            Code::Bytecode(code) => code.run(frame, extra)?,
            Code::Tree(ir, ops) => {
                let x = ir.run(frame)?;
                for (slot, op) in extra.iter_mut().zip(ops) {
                    *slot = op.run(frame)?;
                }
                x
            }
        };
        if !x.is_finite() || !extra.iter().all(|v| v.is_finite()) {
            return None;
        }
        if let Some(cell) = cell {
            let _ = cell.set((x, *extra));
        }
        Some(x)
    }
}

/// Available execution path before runtime guards, zoom specialization or caching.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExecutionPath {
    /// The result is stored directly.
    Literal,
    /// Evaluate the expression tree.
    Ast,
    /// Use a specialized label evaluator.
    Label,
    /// Evaluate the lowered operation tree.
    Ir,
    /// Run bytecode with the indicated instruction count.
    Vm {
        /// Number of bytecode instructions in the compiled program.
        instructions: usize,
    },
}

/// Static metadata for one expression. Inspection never executes it.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ExpressionInfo {
    /// Name of the inferred output type.
    pub result_type: String,
    /// Initial execution strategy before runtime guards.
    pub execution: ExecutionPath,
    /// Inputs that any branch may read.
    pub dependencies: crate::Dependencies,
    /// Feature property names that may be accessed.
    pub properties: crate::PropertyKeys,
    /// Zoom breakpoints in the outer curve, empty if absent.
    pub zoom_stops: Vec<f64>,
}

impl crate::Expression {
    /// Inspect the execution strategy and potential inputs without evaluating the expression.
    pub fn explain(&self) -> ExpressionInfo {
        let execution = match self.compiled.as_deref().map(|p| &p.function.code) {
            Some(Code::Bytecode(vm)) => vm.plan(),
            Some(Code::Tree(..)) => ExecutionPath::Ir,
            None if matches!(self.expr.node, Node::Literal(_)) => ExecutionPath::Literal,
            None if self.label.is_some() => ExecutionPath::Label,
            None => ExecutionPath::Ast,
        };
        ExpressionInfo {
            result_type: self.type_name(),
            execution,
            dependencies: self.dependencies(),
            properties: self.property_keys(),
            zoom_stops: self.zoom_stops.clone(),
        }
    }
}

pub(super) struct Program {
    inputs: InputLayout,
    kind: ResultKind,
    ramp: Option<color_match::Ramp>,
    function: Function<0>,
}
impl std::fmt::Debug for Program {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Program").field("fields", &self.inputs.fields).field("kind", &self.kind).finish()
    }
}
impl Program {
    pub(super) fn palette(&self, zoom: f64) -> Option<Arc<[crate::color::Color]>> {
        self.ramp.as_ref()?.palette(zoom)
    }

    pub(super) fn build(e: &Expr, state: Option<&Arc<Object>>) -> Option<Arc<Self>> {
        Self::build_at(e, state, None)
    }
    pub(super) fn build_at(e: &Expr, state: Option<&Arc<Object>>, zoom: Option<f64>) -> Option<Arc<Self>> {
        if mode() == 0 || matches!(e.node, Node::Literal(_)) {
            return None;
        }
        count(0);
        let kind = match e.ty {
            Type::Number => Number,
            Type::Boolean => Boolean,
            Type::Color | Type::String | Type::Array(..) | Type::NumberArray => Choice,
            Type::ResolvedImage => Image,
            _ => return None,
        };
        let mut inputs = InputLayout::default();
        // Literal ramps consume a position. Matched ramps consume an arm
        // index and either the current zoom or a prepared palette.
        let mut lower = Lowering { inputs: &mut inputs, state, on_error: None, zoom };
        let (ir, ramp) = match &e.node {
            Node::Interpolate(n) if e.ty == Type::Color && (zoom.is_none() || n.color_ramp().is_some()) => {
                lower.zoom = None;
                let (ir, ramp) = lower.color_ramp(n)?;
                (ir, Some(ramp))
            }
            _ => (lower.lower(e, kind)?, None),
        };
        debug_assert!(state.is_none() || inputs.runtime_globals.is_empty());
        Self::finish(inputs, kind, ramp, ir)
    }
    fn finish(inputs: InputLayout, kind: ResultKind, ramp: Option<color_match::Ramp>, ir: R) -> Option<Arc<Self>> {
        // Camera expressions are evaluated once per layer, not per feature.
        if !inputs.uses_globals && !inputs.properties && inputs.geometry_slot.is_none() {
            return None;
        }
        let function = Function::build(ir, [], &inputs)?;
        count(1);
        Some(Arc::new(Self { inputs, kind, ramp, function }))
    }
    // Fixed programs never need to fill runtime state slots.
    fn fill_globals(&self, ctx: &EvalCtx, defaults: Option<&Object>, frame: &mut InputFrame) -> Option<()> {
        for (dst, input) in frame.iter_mut().rev().zip(&self.inputs.runtime_globals) {
            let value = ctx.globals.lookup_state(&input.key, defaults);
            *dst = if let Some(property) = &input.compare_with {
                let other = ctx.feature.and_then(|f| f.properties.get(property)).unwrap_or(&Value::Null);
                [BOOL, flag(value.strict_eq(other))]
            } else {
                encode(value, |s| self.inputs.string_id(s))?
            };
        }
        Some(())
    }
    #[cfg(test)]
    pub(super) fn eval(&self, ctx: &EvalCtx) -> Option<Value> {
        self.eval_with(ctx, ctx.globals.zoom, Palette::Direct, None, None)
    }
    fn eval_with(
        &self,
        ctx: &EvalCtx,
        zoom_input: f64,
        palette: Palette<'_>,
        local: Option<&mut tile_inputs::BoundDictionary>,
        defaults: Option<&Object>,
    ) -> Option<Value> {
        let props = ctx.feature.map(|f| &f.properties);
        let x = if let Some(x) = self.function.results.lookup(&self.inputs.binding, local.as_deref(), props) {
            x
        } else {
            let mut frame = [[0.; 2]; CAP];
            self.inputs.fill(
                local,
                zoom_input,
                ctx.feature.and_then(|f| f.geometry_type).map(GeometryType::as_str),
                props,
                &mut frame,
            )?;
            if !self.inputs.runtime_globals.is_empty() {
                self.fill_globals(ctx, defaults, &mut frame)?;
            }
            self.function.eval(&frame, &mut [])?
        };
        Some(match self.kind {
            Number => Value::Number(x),
            Boolean => Value::Bool(x != 0.),
            Image => match self.inputs.literals.get(x as usize)? {
                Value::String(name) => ctx.resolve_image(name.to_string()),
                value => value.clone(),
            },
            Choice => match (palette, &self.ramp) {
                (Palette::Prepared(colors), _) => Value::Color(*colors.get(x as usize)?),
                (Palette::Scan(cache), Some(ramp)) => Value::Color(cache.sample(ramp, zoom_input, x)?),
                (_, Some(ramp)) => Value::Color(ramp.sample(zoom_input, x)?),
                _ => self.inputs.literals.get(x as usize)?.clone(),
            },
        })
    }
}

#[cfg(any(test, feature = "internal-verify-vm"))]
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.to_bits() == y.to_bits(),
        (Value::Color(x), Value::Color(y)) => x == y,
        (Value::ResolvedImage(x), Value::ResolvedImage(y)) => x == y,
        (Value::NumberArray(x), Value::NumberArray(y)) => {
            x.iter().map(|v| v.to_bits()).eq(y.iter().map(|v| v.to_bits()))
        }
        _ => a.strict_eq(b),
    }
}

pub(super) fn dispatch(expression: &super::Expression, ctx: &EvalCtx) -> Option<Value> {
    dispatch_local(expression, ctx, None, Palette::Direct)
}

pub(super) fn dispatch_local(
    expression: &super::Expression,
    ctx: &EvalCtx,
    local: Option<&mut tile_inputs::BoundDictionary>,
    palette: Palette<'_>,
) -> Option<Value> {
    if let Some(label) = &expression.label {
        count(2);
        let Some(text) = label.evaluate(&ctx.feature?.properties) else {
            count(4);
            return None;
        };
        count(3);
        #[cfg(feature = "internal-verify-vm")]
        label::verify(&text, expression.eval_tree(ctx).unwrap());
        return Some(Value::Formatted(Arc::new(crate::value::Formatted::from_string(text))));
    }
    dispatch_with(expression, ctx, ctx.globals.zoom, expression.compiled.as_deref(), palette, local)
}

pub(super) fn dispatch_with(
    expression: &super::Expression,
    ctx: &EvalCtx,
    zoom_input: f64,
    program: Option<&Program>,
    palette: Palette<'_>,
    local: Option<&mut tile_inputs::BoundDictionary>,
) -> Option<Value> {
    if ctx.feature.is_none() && !program?.inputs.uses_globals {
        return None;
    }
    count(2);
    let p = program?;
    let Some(v) = p.eval_with(ctx, zoom_input, palette, local, expression.dynamic_defaults.as_deref()) else {
        count(4);
        return None;
    };
    count(3);
    #[cfg(feature = "internal-verify-vm")]
    {
        let orig = expression.eval_tree(ctx).unwrap();
        assert!(same_value(&v, &orig), "{v:?} vs {orig:?} {:?}", expression.expr);
    }
    Some(v)
}

#[cfg(test)]
mod checks;
