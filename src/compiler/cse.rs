//! Eliminate a common computation from the endpoints of an interpolation.
use super::{MAX_OPS, Op, R, same};

pub(super) struct Binding {
    value: R,
    local: R,
}

// A stop always needs the whole output and both operands of a binary operation.
// Never descend into conditional arms or through a guard. Keeping the original
// operators around the local preserves rounding, signed zero and operand order.
fn operands(output: &R) -> impl Iterator<Item = &R> {
    match output.as_ref() {
        Op::Binary(_, left, right) => Some([left, right]),
        _ => None,
    }
    .into_iter()
    .flatten()
}

fn candidates(output: &R) -> impl Iterator<Item = &R> {
    // Variadic multiplication lowers x * k to (1 * x) * k.
    std::iter::once(output).chain(operands(output)).chain(operands(output).flat_map(operands))
}

fn replace(node: &mut R, value: &R, local: &R, depth: usize) {
    if same(node, value) {
        *node = local.clone();
    } else if depth > 0
        && let Op::Binary(op, left, right) = node.as_ref()
    {
        let (mut a, mut b) = (left.clone(), right.clone());
        replace(&mut a, value, local, depth - 1);
        replace(&mut b, value, local, depth - 1);
        if !R::ptr_eq(left, &a) || !R::ptr_eq(right, &b) {
            *node = R::new(Op::Binary(*op, a, b));
        }
    }
}

pub(super) fn extract(outputs: &mut [R]) -> Option<Binding> {
    let value = candidates(outputs.first()?)
        .find(|candidate| {
            if matches!(candidate.as_ref(), Op::Const(_) | Op::Load(..) | Op::Local) {
                return false;
            }
            // Lowered trees may share branches. Bound the first structural walk
            // before comparing a candidate against any other stop.
            let mut budget = MAX_OPS;
            candidate.budget(&mut budget).is_some()
                && outputs[1..].iter().all(|output| candidates(output).any(|op| same(candidate, op)))
        })?
        .clone();
    let local = R::new(Op::Local);
    for output in outputs {
        replace(output, &value, &local, 2);
    }
    Some(Binding { value, local })
}

pub(super) fn bind(shared: Option<Binding>, body: R) -> R {
    match shared {
        Some(Binding { value, local }) => R::new(Op::Bind { value, local, body }),
        None => body,
    }
}
