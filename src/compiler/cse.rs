//! Eliminate a common computation from the endpoints of an interpolation.
use super::{Arena, MAX_OPS, NodeId, Op, same};

pub(super) struct Binding {
    value: NodeId,
    local: NodeId,
}

// A stop always needs the whole output and both operands of a binary operation.
// Never descend into conditional arms or through a guard. Keeping the original
// operators around the local preserves rounding, signed zero and operand order.
fn operands(nodes: &[Op], output: NodeId) -> impl Iterator<Item = NodeId> {
    match nodes[output] {
        Op::Binary(_, left, right) => Some([left, right]),
        _ => None,
    }
    .into_iter()
    .flatten()
}

fn candidates(nodes: &[Op], output: NodeId) -> impl Iterator<Item = NodeId> {
    // Variadic multiplication lowers x * k to (1 * x) * k.
    core::iter::once(output)
        .chain(operands(nodes, output))
        .chain(operands(nodes, output).flat_map(|id| operands(nodes, id)))
}

fn replace(arena: &Arena, node: &mut NodeId, value: NodeId, local: NodeId, depth: usize) {
    if arena.same(*node, value) {
        *node = local;
        return;
    }
    if depth == 0 {
        return;
    }
    let Op::Binary(op, left, right) = arena.nodes()[*node] else {
        return;
    };
    let (mut a, mut b) = (left, right);
    replace(arena, &mut a, value, local, depth - 1);
    replace(arena, &mut b, value, local, depth - 1);
    if a != left || b != right {
        *node = arena.bin(op, a, b);
    }
}
pub(super) fn extract(arena: &Arena, outputs: &mut [NodeId]) -> Option<Binding> {
    let nodes = arena.nodes();
    let value = candidates(&nodes, *outputs.first()?).find(|&candidate| {
        if matches!(nodes[candidate], Op::Const(_) | Op::Load(..) | Op::Local) {
            return false;
        }
        // Lowered trees may share branches. Bound the first structural walk
        // before comparing a candidate against any other stop.
        let mut budget = MAX_OPS;
        nodes[candidate].budget(&nodes, &mut budget).is_some()
            && outputs[1..]
                .iter()
                .all(|output| candidates(&nodes, *output).any(|op| same(&nodes, &nodes[candidate], &nodes[op])))
    })?;
    drop(nodes);
    let local = arena.push(Op::Local);
    for output in outputs {
        replace(arena, output, value, local, 2);
    }
    Some(Binding { value, local })
}

pub(super) fn bind(arena: &Arena, shared: Option<Binding>, body: NodeId) -> NodeId {
    match shared {
        Some(Binding { value, local }) => arena.push(Op::Bind { value, local, body }),
        None => body,
    }
}
