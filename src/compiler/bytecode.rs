//! Lower the expression IR to bytecode with explicit branch destinations.
//! Build from the return instructions back toward the entry, so jumps have resolved addresses.
use std::sync::Arc;

use super::{Bin, CmpOp, InputFrame, NumberLookup, Op, R, Unary, compare, same};

type Pc = u16;
const RET: Pc = 0;
const MISS: Pc = 1;
const TEMPS: usize = 16;

#[derive(Clone, Copy, Debug)]
enum Insn {
    Return,
    Store(u8, Pc),
    ReturnMask,
    Accept(u32, Pc),
    Bail,
    Const(f64, Pc),
    Load(u8, Pc),
    CheckedLoad(u8, u8, Pc),
    NotNan(u8, Pc, Pc),
    Unary(Unary, Pc),
    Save(u8, Pc),
    SaveOrdered(u8, Pc),
    Recall(u8, Pc),
    SavedTest(u8, CmpOp, f64, Pc, Pc),
    Math(Bin, u8, Pc),
    ConstLeft(Bin, f64, Pc),
    ConstRight(Bin, f64, Pc),
    Lerp(u8, Pc),
    Branch(Pc, Pc),
    // These instructions test a frame slot against an immediate value.
    Test(u8, CmpOp, f64, Pc, Pc),
    NumberTest(u8, CmpOp, f64, Pc, Pc),
    Ranges(u16, Pc),
    Lookup(u16, Pc),
    Equal(u8, u8, f64, Pc, Pc),
    InSet(u8, u64, Pc, Pc),
}

#[derive(Debug)]
pub(super) struct Bytecode {
    tape: Vec<Insn>,
    start: Pc,
    ranges: Vec<Ranges>,
    lookups: Vec<Arc<NumberLookup>>,
}

fn load_test(op: &Op) -> Option<(u8, CmpOp, f64)> {
    if let Op::Binary(Bin::Compare(c), a, b) = op
        && let (Op::Load(i, j), Op::Const(k)) = (&**a, &**b)
    {
        return Some(((2 * i + j) as u8, *c, *k));
    }
    None
}

fn number_test(expr: &Op) -> Option<(usize, CmpOp, f64)> {
    if let Op::Binary(Bin::Compare(c), a, b) = expr
        && let (Op::Guard(check, value), Op::Const(n)) = (&**a, &**b)
        && let Some((tag, CmpOp::Eq, super::NUM)) = load_test(check)
        && let Op::Load(slot, 1) = **value
        && tag as usize == 2 * slot
    {
        return Some((slot, *c, *n));
    }
    None
}

#[derive(Debug)]
struct Ranges {
    slot: usize,
    starts: Vec<f64>,
    masks: Vec<u32>,
}

impl Ranges {
    // Split one numeric input into intervals with constant filter results. Store the mask at each interval's start.
    fn build(expr: &Op) -> Option<Self> {
        // Limit table construction work. Convert an exclusive bound into the next representable inclusive bound.
        fn insert(cuts: &mut Vec<f64>, x: f64) -> Option<()> {
            let at = cuts.partition_point(|&v| v < x);
            if cuts.get(at) != Some(&x) {
                if cuts.len() == 64 {
                    return None;
                }
                cuts.insert(at, x);
            }
            Some(())
        }
        fn visit(op: &Op, slot: &mut Option<usize>, cuts: &mut Vec<f64>) -> Option<()> {
            match op {
                Op::Const(_) => Some(()),
                Op::Binary(Bin::Add, x, y) => {
                    visit(x, slot, cuts)?;
                    visit(y, slot, cuts)
                }
                Op::If(c, x, y) => {
                    visit(c, slot, cuts)?;
                    visit(x, slot, cuts)?;
                    visit(y, slot, cuts)
                }
                _ => {
                    let (field, cmp, n) = number_test(op)?;
                    if *slot.get_or_insert(field) != field || !n.is_finite() {
                        return None;
                    }
                    match cmp {
                        CmpOp::Lt | CmpOp::Ge => insert(cuts, n)?,
                        CmpOp::Le | CmpOp::Gt => insert(cuts, n.next_up())?,
                        CmpOp::Eq | CmpOp::Ne => {
                            insert(cuts, n)?;
                            insert(cuts, n.next_up())?;
                        }
                    }
                    Some(())
                }
            }
        }
        let mut starts = Vec::new();
        let mut field = None;
        visit(expr, &mut field, &mut starts)?;
        let slot = field?;
        let mut frame = [[0.; 2]; super::CAP];
        // Use individual tests for short chains. Keep the table only if a missing numeric input always triggers fallback.
        if starts.len() < 3 || expr.run(&frame).is_some() {
            return None;
        }
        starts.insert(0, f64::NEG_INFINITY);
        // Reserve an extra mask for an unordered input.
        let masks = std::iter::once(f64::NAN)
            .chain(starts.iter().copied())
            .map(|x| {
                frame[slot] = [super::NUM, x];
                Some(expr.run(&frame)? as u32)
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { slot, starts, masks })
    }
}

// Encode an interned string test as a bit set with separate outcomes for unknown strings and other types.
fn string_set(expr: &Op) -> Option<(u8, u64, bool)> {
    let Op::If(tag, chain, default) = expr else { return None };
    let (i, CmpOp::Eq, super::STR) = load_test(tag)? else { return None };
    let Op::Const(miss) = **default else { return None };
    if i % 2 != 0 {
        return None;
    }
    let mut expr = &**chain;
    let mut set = 0;
    while let Op::If(c, yes, no) = expr {
        let (j, CmpOp::Eq, key) = load_test(c)? else { return None };
        let Op::Const(hit) = **yes else { return None };
        if j != i + 1 || key != (key as u8) as f64 || key >= 64. {
            return None;
        }
        if (hit != 0.) == (miss != 0.) {
            return None;
        }
        set |= 1u64 << key as u8;
        expr = no;
    }
    if !matches!(expr, Op::Const(n) if (*n != 0.) == (miss != 0.)) || set == 0 {
        return None;
    }
    Some((i / 2, set, miss != 0.))
}

// Instructions are emitted backwards. Only slots below the current depth
// are live: their saves dominate every path to this instruction. Neither
// sibling branches nor separate outputs can see each other's temporaries.
struct Emitter<'a> {
    tape: Vec<Insn>,
    ranges: Vec<Ranges>,
    lookups: Vec<Arc<NumberLookup>>,
    saved: [Option<&'a Op>; TEMPS],
}

impl Bytecode {
    pub(super) fn plan(&self) -> super::ExecutionPath {
        super::ExecutionPath::Vm { instructions: self.instruction_count() }
    }

    pub(super) fn instruction_count(&self) -> usize {
        // Exclude the two fixed return and bailout entries.
        self.tape.len() - 2
    }

    pub(super) fn build(root: &Op, outputs: &[R], mask: bool) -> Option<Self> {
        let mut p = Emitter {
            tape: vec![Insn::Return, Insn::Bail],
            ranges: Vec::new(),
            lookups: Vec::new(),
            saved: [None; TEMPS],
        };
        let start = if mask {
            debug_assert!(outputs.is_empty());
            p.tape[0] = Insn::ReturnMask;
            p.mask(root, RET)?
        } else {
            let mut next = p.value(root, 0, RET)?;
            for (i, op) in outputs.iter().enumerate().rev() {
                let store = p.emit(Insn::Store(i.try_into().ok()?, next))?;
                next = p.value(op, 0, store)?;
            }
            next
        };
        Some(Self { tape: p.tape, start, ranges: p.ranges, lookups: p.lookups })
    }
}

impl<'a> Emitter<'a> {
    fn lookup(&self, expr: &Op, d: u8) -> Option<u8> {
        if matches!(expr, Op::Const(_) | Op::Load(..)) {
            return None;
        }
        self.saved[..d as usize]
            .iter()
            .position(|v| v.is_some_and(|x| std::ptr::eq(x, expr) || same(x, expr)))
            .map(|i| i as u8)
    }

    fn emit(&mut self, i: Insn) -> Option<Pc> {
        let pc = self.tape.len().try_into().ok()?;
        self.tape.push(i);
        Some(pc)
    }
    // This lowering applies to sums of disjoint filter masks. Scalar arithmetic uses the value emitter.
    fn mask(&mut self, expr: &'a Op, next: Pc) -> Option<Pc> {
        match expr {
            Op::Const(0.) => Some(next),
            Op::Const(n) => self.emit(Insn::Accept(*n as u32, next)),
            Op::Binary(Bin::Add, a, b) => {
                if let Some(ranges) = Ranges::build(expr) {
                    let table = self.ranges.len().try_into().ok()?;
                    self.ranges.push(ranges);
                    return self.emit(Insn::Ranges(table, next));
                }
                let rhs = self.mask(b, next)?;
                self.mask(a, rhs)
            }
            Op::If(c, a, b) => {
                let y = self.mask(a, next)?;
                let n = self.mask(b, next)?;
                self.branch(c, 0, y, n)
            }
            _ => None,
        }
    }
    fn branch(&mut self, expr: &'a Op, d: u8, yes: Pc, no: Pc) -> Option<Pc> {
        if let Some((i, c, v)) = load_test(expr) {
            return self.emit(Insn::Test(i, c, v, yes, no));
        }
        // Step and interpolate guard their input with x == x. A direct
        // load is pure and the guard must still reject NaN.
        if let Op::Binary(Bin::Compare(CmpOp::Eq), a, b) = expr
            && R::ptr_eq(a, b)
            && let Op::Load(i, j) = **a
        {
            return self.emit(Insn::NotNan((2 * i + j) as u8, yes, no));
        }
        if let Op::Binary(Bin::Compare(c), a, b) = expr
            && let Op::Const(n) = **b
            && let Some(slot) = self.lookup(a, d)
        {
            return self.emit(Insn::SavedTest(slot, *c, n, yes, no));
        }
        // Check the numeric input type at the point where the predicate is executed.
        if let Some((slot, c, n)) = number_test(expr) {
            return self.emit(Insn::NumberTest(slot as u8, c, n, yes, no));
        }
        match expr {
            Op::Const(n) => Some(if *n != 0. { yes } else { no }),
            Op::Guard(cond, val) => {
                let pass = self.branch(val, d, yes, no)?;
                self.branch(cond, d, pass, MISS)
            }
            Op::If(cond, a, b) => {
                if let Some((slot, set, invert)) = string_set(expr) {
                    let (y, n) = if invert { (no, yes) } else { (yes, no) };
                    return self.emit(Insn::InSet(slot, set, y, n));
                }
                // Combine a tag check and an equality test with a shared false destination.
                if let Some((i, CmpOp::Eq, t)) = load_test(cond)
                    && let Some((j, CmpOp::Eq, v)) = load_test(a)
                    && i % 2 == 0
                    && j == i + 1
                    && t == t as u8 as f64
                    && matches!(**b, Op::Const(0.0))
                {
                    return self.emit(Insn::Equal(i, t as u8, v, yes, no));
                }
                let y = self.branch(a, d, yes, no)?;
                let n = self.branch(b, d, yes, no)?;
                self.branch(cond, d, y, n)
            }
            Op::Binary(Bin::Compare(CmpOp::Eq), a, b) if matches!(**b, Op::Const(0.0)) => self.branch(a, d, no, yes),
            _ => {
                let check = self.emit(Insn::Branch(yes, no))?;
                self.value(expr, d, check)
            }
        }
    }
    fn value(&mut self, expr: &'a Op, d: u8, next: Pc) -> Option<Pc> {
        if let Some(slot) = self.lookup(expr, d) {
            return self.emit(Insn::Recall(slot, next));
        }
        match expr {
            Op::Bind { value, local, body } => {
                *self.saved.get_mut(d as usize)? = Some(local);
                let body = self.value(body, d + 1, next)?;
                let save = self.emit(Insn::Save(d, body))?;
                self.value(value, d, save)
            }
            Op::Local => None, // A bound local was already handled by lookup.
            Op::Const(n) => self.emit(Insn::Const(*n, next)),
            Op::Load(i, j) => self.emit(Insn::Load((2 * i + j) as u8, next)),
            Op::Lookup(value, table) => {
                let index = self.lookups.len().try_into().ok()?;
                self.lookups.push(table.clone());
                let pc = self.emit(Insn::Lookup(index, next))?;
                self.value(value, d, pc)
            }
            Op::Unary(op, x) => {
                let pc = self.emit(Insn::Unary(*op, next))?;
                self.value(x, d, pc)
            }
            Op::Lerp { from, factor, to } => {
                // Evaluate the lower endpoint once, inside the selected interval.
                if d as usize + 1 >= TEMPS {
                    return None;
                }
                self.saved[d as usize] = Some(from);
                self.saved[d as usize + 1] = Some(factor);
                let apply = self.emit(Insn::Lerp(d, next))?;
                let end = self.value(to, d + 2, apply)?;
                let save_factor = self.emit(Insn::Save(d + 1, end))?;
                let scale = self.value(factor, d + 1, save_factor)?;
                let save_from = self.emit(Insn::Save(d, scale))?;
                self.value(from, d, save_from)
            }
            Op::Binary(op, a, b) => {
                // Constants need neither a scratch slot nor a separate load. Keep
                // operand order even for the implicit initial 0 + x and 1 * x.
                if let Op::Const(n) = **a {
                    let apply = self.emit(Insn::ConstLeft(*op, n, next))?;
                    return self.value(b, d, apply);
                }
                if let Op::Const(n) = **b {
                    let apply = self.emit(Insn::ConstRight(*op, n, next))?;
                    return self.value(a, d, apply);
                }
                if d as usize >= TEMPS {
                    return None;
                }
                self.saved[d as usize] = Some(a);
                let apply = self.emit(Insn::Math(*op, d, next))?;
                let rhs = self.value(b, d + 1, apply)?;
                let save = self.emit(Insn::Save(d, rhs))?;
                self.value(a, d, save)
            }
            Op::If(c, a, b) => {
                let y = self.value(a, d, next)?;
                let n = self.value(b, d, next)?;
                self.branch(c, d, y, n)
            }
            Op::Guard(c, v) => {
                // Step and interpolate already evaluate their input in the
                // NaN guard. Keep it for all stop tests and the selected arm.
                if let Op::Binary(Bin::Compare(CmpOp::Eq), a, b) = &**c
                    && R::ptr_eq(a, b)
                    && !matches!(**a, Op::Load(..) | Op::Const(_))
                    && (d as usize) < TEMPS
                {
                    self.saved[d as usize] = Some(a);
                    let pass = self.value(v, d + 1, next)?;
                    let save = self.emit(Insn::SaveOrdered(d, pass))?;
                    return self.value(a, d, save);
                }
                if let Op::Load(slot, 1) = **v
                    && let Some((tag, CmpOp::Eq, kind)) = load_test(c)
                    && tag as usize == 2 * slot
                    && kind == kind as u8 as f64
                {
                    return self.emit(Insn::CheckedLoad(slot as u8, kind as u8, next));
                }
                let pass = self.value(v, d, next)?;
                self.branch(c, d, pass, MISS)
            }
        }
    }
}

impl Bytecode {
    pub(super) fn run(&self, frame: &InputFrame, outputs: &mut [f64]) -> Option<f64> {
        let data = frame.as_flattened();
        let mut scratch = [0.; TEMPS];
        let mut pc = self.start;
        let mut acc = 0.;
        let mut mask = 0u32;
        loop {
            pc = match self.tape[pc as usize] {
                Insn::Return => return Some(acc),
                Insn::Bail => return None,
                Insn::Store(i, next) => {
                    outputs[i as usize] = acc;
                    next
                }
                Insn::ReturnMask => return Some(mask as f64),
                Insn::Accept(bits, next) => {
                    mask |= bits;
                    next
                }
                Insn::Const(n, next) => {
                    acc = n;
                    next
                }
                Insn::Load(i, next) => {
                    acc = data[i as usize];
                    next
                }
                Insn::CheckedLoad(slot, kind, next) => {
                    let [tag, value] = frame[slot as usize];
                    if tag != kind as f64 {
                        return None;
                    }
                    acc = value;
                    next
                }
                Insn::NotNan(i, y, n) => {
                    if data[i as usize].is_nan() {
                        n
                    } else {
                        y
                    }
                }
                Insn::Unary(op, next) => {
                    acc = op.apply(acc);
                    next
                }
                Insn::Save(i, next) => {
                    scratch[i as usize] = acc;
                    next
                }
                Insn::SaveOrdered(i, next) => {
                    if acc.is_nan() {
                        return None;
                    }
                    scratch[i as usize] = acc;
                    next
                }
                Insn::Recall(i, next) => {
                    acc = scratch[i as usize];
                    next
                }
                Insn::SavedTest(i, c, v, y, n) => {
                    if compare(c, scratch[i as usize], v) {
                        y
                    } else {
                        n
                    }
                }
                Insn::Math(op, i, next) => {
                    acc = op.apply(scratch[i as usize], acc);
                    next
                }
                Insn::ConstLeft(op, x, next) => {
                    acc = op.apply(x, acc);
                    next
                }
                Insn::ConstRight(op, x, next) => {
                    acc = op.apply(acc, x);
                    next
                }
                Insn::Lerp(i, next) => {
                    let from = scratch[i as usize];
                    acc = from + scratch[i as usize + 1] * (acc - from);
                    next
                }
                Insn::Test(i, c, v, y, n) => {
                    if compare(c, data[i as usize], v) {
                        y
                    } else {
                        n
                    }
                }
                Insn::Lookup(table, next) => {
                    acc = self.lookups[table as usize].get(acc);
                    next
                }
                Insn::Ranges(table, next) => {
                    let r = &self.ranges[table as usize];
                    let [tag, value] = frame[r.slot];
                    if tag != super::NUM {
                        return None;
                    }
                    mask |= r.masks[r.starts.partition_point(|&x| x <= value)];
                    next
                }
                Insn::NumberTest(i, c, v, y, n) => {
                    let [tag, value] = frame[i as usize];
                    if tag != super::NUM {
                        return None;
                    }
                    if compare(c, value, v) { y } else { n }
                }
                Insn::InSet(i, set, y, n) => {
                    let [tag, id] = frame[i as usize];
                    // A string slot carries an integer ID assigned during input encoding.
                    let bit = id as i32;
                    if tag == super::STR && (0..64).contains(&bit) && (set >> bit) & 1 != 0 { y } else { n }
                }
                Insn::Equal(i, t, v, y, n) => {
                    if data[i as usize] == t as f64 && data[i as usize + 1] == v {
                        y
                    } else {
                        n
                    }
                }
                Insn::Branch(y, n) => {
                    if acc != 0. {
                        y
                    } else {
                        n
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::{CAP, Function, InputLayout, MODE, NUM, STR, bin, branch, cmp, data, flag, guard, lit, test};

    #[test]
    fn scalar_operators_preserve_guard_and_float_semantics() {
        let input = guard(test(0, NUM), data(0));
        let mut frame = [[0.; 2]; CAP];
        for op in [CmpOp::Eq, CmpOp::Ne, CmpOp::Lt, CmpOp::Gt, CmpOp::Le, CmpOp::Ge] {
            let predicate = cmp(op, input.clone(), lit(0.));
            let value =
                branch(predicate, bin(Bin::Div, lit(1.), input.clone()), R::new(Op::Unary(Unary::Neg, input.clone())));
            let code = Bytecode::build(&value, &[], false).unwrap();
            assert!(matches!(code.tape[code.start as usize], Insn::NumberTest(..)));
            for tag in [NUM, 0.] {
                for x in [-1., -0., 0., 1., f64::INFINITY, f64::NAN] {
                    frame[0] = [tag, x];
                    assert_eq!(code.run(&frame, &mut []).map(f64::to_bits), value.run(&frame).map(f64::to_bits));
                }
            }
        }
    }

    #[test]
    fn numeric_mask_preserves_boundaries_and_the_outer_guard() {
        let x = guard(test(0, NUM), data(0));
        let predicates = [
            (CmpOp::Ge, -1.),
            (CmpOp::Le, -0.),
            (CmpOp::Eq, 0.),
            (CmpOp::Ne, 7.),
            (CmpOp::Lt, 20.),
            (CmpOp::Gt, f64::MAX),
        ];
        let mask = predicates.iter().enumerate().fold(lit(0.), |acc, (bit, &(op, n))| {
            let check = cmp(op, x.clone(), lit(n));
            bin(Bin::Add, acc, branch(check, lit((1u32 << bit) as f64), lit(0.)))
        });
        // A missing number in a skipped branch cannot cancel the decisions of the other filters.
        let root = bin(Bin::Add, branch(test(1, STR), mask, lit(0.)), lit(64.));
        let code = Bytecode::build(&root, &[], true).unwrap();
        assert_eq!(code.ranges.len(), 1);
        let mut frame = [[0.; 2]; CAP];
        for outer in [0., STR] {
            frame[1][0] = outer;
            for tag in [0., NUM, STR] {
                for (_, n) in predicates {
                    for value in [n.next_down(), n, n.next_up(), f64::NEG_INFINITY, f64::INFINITY, f64::NAN] {
                        frame[0] = [tag, value];
                        assert_eq!(code.run(&frame, &mut []), root.run(&frame));
                    }
                }
            }
        }
    }

    #[test]
    fn mixed_slots_and_large_tables_keep_individual_tests() {
        let term = |i, n| branch(cmp(CmpOp::Ge, guard(test(i, NUM), data(i)), lit(n)), lit(1.), lit(0.));
        let thresholds = |count| (0..count).fold(lit(0.), |acc, i| bin(Bin::Add, acc, term(0, i as f64)));
        assert!(Ranges::build(&bin(Bin::Add, thresholds(5), term(1, 4.))).is_none());
        assert!(Ranges::build(&thresholds(65)).is_none());
        assert!(Ranges::build(&branch(lit(0.), thresholds(5), lit(0.))).is_none());
    }

    #[test]
    fn string_sets_preserve_unknown_and_non_string_fallbacks() {
        for default in [false, true] {
            for last in [63., 64.] {
                let chain = [0., 3., last].into_iter().fold(lit(flag(default)), |rest, id| {
                    branch(cmp(CmpOp::Eq, data(1), lit(id)), lit(flag(!default)), rest)
                });
                let condition = branch(test(1, STR), chain, lit(flag(default)));
                let root = branch(condition, lit(8.), lit(0.));
                let code = Bytecode::build(&root, &[], true).unwrap();
                assert_eq!(matches!(code.tape[code.start as usize], Insn::InSet(..)), last < 64.);
                let mut frame = [[0.; 2]; CAP];
                for tag in [0., NUM, STR] {
                    for id in [-1., 0., 1., 3., 63., 64., 65.] {
                        frame[1] = [tag, id];
                        assert_eq!(code.run(&frame, &mut []), root.run(&frame));
                    }
                }
            }
        }
    }

    #[test]
    fn saved_expressions_are_local_to_a_live_slot() {
        // Independent IR nodes for the same expression. Its type guard must
        // run only on the selected path, once for each new input frame.
        let value = || bin(Bin::Sub, guard(test(0, NUM), data(0)), lit(1.));
        let repeated = bin(Bin::Div, value(), bin(Bin::Add, lit(2.), value()));
        let root = branch(test(1, NUM), repeated, lit(7.));
        let code = Bytecode::build(&root, &[], false).unwrap();
        assert_eq!(code.tape.iter().filter(|i| matches!(i, Insn::CheckedLoad(..))).count(), 1);
        assert!(code.tape.iter().any(|i| matches!(i, Insn::Recall(..))));
        let mut frame = [[0.; 2]; CAP];
        for (tag, n, active) in [(NUM, 2., NUM), (0., 0., 0.), (NUM, 5., NUM), (STR, 1., NUM)] {
            frame[0] = [tag, n];
            frame[1][0] = active;
            assert_eq!(code.run(&frame, &mut []), root.run(&frame));
        }

        // The sibling and a separate output start with no live slots.
        let a = bin(Bin::Sub, value(), value());
        let b = bin(Bin::Div, value(), lit(2.));
        let code = Bytecode::build(&branch(test(1, NUM), a, b), &[value()], false).unwrap();
        frame[0] = [NUM, 5.];
        for (tag, expected) in [(0., 2.), (NUM, 0.)] {
            frame[1][0] = tag;
            let mut outputs = [0.];
            assert_eq!(code.run(&frame, &mut outputs), Some(expected));
            assert_eq!(outputs, [4.]);
        }
    }

    #[test]
    fn computed_stop_input_is_checked_once_and_nan_still_bails() {
        let x = bin(Bin::Div, guard(test(0, NUM), data(0)), data(1));
        let result = branch(cmp(CmpOp::Lt, x.clone(), lit(1.)), lit(3.), lit(4.));
        let root = guard(cmp(CmpOp::Eq, x.clone(), x), result);
        let code = Bytecode::build(&root, &[], false).unwrap();
        assert!(code.tape.iter().any(|i| matches!(i, Insn::SavedTest(..))));
        assert_eq!(code.tape.iter().filter(|i| matches!(i, Insn::Math(Bin::Div, ..))).count(), 1);
        let mut frame = [[0.; 2]; CAP];
        for (n, denom) in [(0., 0.), (1., 0.), (-1., 0.), (1., 1.), (1.0_f64.next_down(), 1.)] {
            frame[0] = [NUM, n];
            frame[1] = [NUM, denom];
            assert_eq!(code.run(&frame, &mut []), root.run(&frame));
        }
    }

    #[test]
    fn immediate_operands_preserve_order_and_float_bits() {
        let mut frame = [[0.; 2]; CAP];
        for op in [Bin::Add, Bin::Sub, Bin::Mul, Bin::Div, Bin::Compare(CmpOp::Le)] {
            for n in [-0., 0., -3.5] {
                for expr in [bin(op, lit(n), data(0)), bin(op, data(0), lit(n))] {
                    let code = Bytecode::build(&expr, &[], false).unwrap();
                    assert!(!code.tape.iter().any(|i| matches!(i, Insn::Save(..))));
                    for x in [-1., -0., 0., 1., f64::INFINITY] {
                        frame[0] = [NUM, x];
                        let a = code.run(&frame, &mut []).unwrap();
                        let b = expr.run(&frame).unwrap();
                        assert!(a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()));
                    }
                }
            }
        }
    }

    #[test]
    fn immediate_operands_do_not_exhaust_temporaries() {
        MODE.set(1);
        let expr = (0..=TEMPS).fold(lit(1.), |e, _| bin(Bin::Add, lit(1.), e));
        let f = Function::<0>::build(expr, [], &InputLayout::default()).unwrap();
        assert_eq!(f.eval(&[[0.; 2]; CAP], &mut []), Some((TEMPS + 2) as f64));
        assert!(matches!(f.code, super::super::Code::Bytecode(_)));
    }

    #[test]
    fn excess_temporaries_use_the_tree() {
        MODE.set(1);
        let expr = (0..=TEMPS).fold(data(0), |e, _| bin(Bin::Add, data(0), e));
        let f = Function::<0>::build(expr, [], &InputLayout::default()).unwrap();
        assert_eq!(f.eval(&[[NUM, 1.]; CAP], &mut []), Some((TEMPS + 2) as f64));
        assert!(matches!(f.code, super::super::Code::Tree(..)));
    }
}
