//! Build and execute single- and multiple-output bytecode functions.
use super::*;

pub(super) struct Function<const N: usize, const MASK: bool = false> {
    pub(super) code: Code<N>,
    pub(super) results: tile_inputs::StringResultCache<N>,
}

pub(super) enum Code<const N: usize> {
    Bytecode(bytecode::Bytecode),
    #[cfg(any(test, feature = "internal-testing"))]
    Tree(Vec<Op>, NodeId, [NodeId; N]),
}

impl<const N: usize, const MASK: bool> Function<N, MASK> {
    pub(super) fn build(arena: Arena, ir: NodeId, extra: [NodeId; N], inputs: &InputLayout) -> Option<Self> {
        let ops = arena.into_nodes();
        let nodes = ops.as_slice();
        let mut budget = MAX_OPS;
        nodes[ir].budget(nodes, &mut budget)?;
        for op in &extra {
            nodes[*op].budget(nodes, &mut budget)?;
        }
        // Only differential tests and benchmarks explicitly request the IR interpreter.
        // A failed VM build follows the same fallback as an exceeded budget.
        #[cfg(any(test, feature = "internal-testing"))]
        if !VM_ENABLED.get() {
            return Some(Self {
                code: Code::Tree(ops, ir, extra),
                results: tile_inputs::StringResultCache::new(inputs),
            });
        }
        let code = Code::Bytecode(bytecode::Bytecode::build(nodes, &nodes[ir], &extra, MASK)?);
        Some(Self { code, results: tile_inputs::StringResultCache::new(inputs) })
    }
    pub(super) fn eval(&self, frame: &InputFrame, extra: &mut [f64; N]) -> Option<f64> {
        let cell = self.results.cell(frame);
        if let Some(&(x, values)) = cell.and_then(crate::sync::OnceLock::get) {
            *extra = values;
            return Some(x);
        }
        let x = match &self.code {
            Code::Bytecode(code) => code.run(frame, extra)?,
            #[cfg(any(test, feature = "internal-testing"))]
            Code::Tree(nodes, ir, ops) => {
                let x = nodes.as_slice()[*ir].run(nodes, frame)?;
                for (slot, op) in extra.iter_mut().zip(ops) {
                    *slot = nodes.as_slice()[*op].run(nodes, frame)?;
                }
                x
            }
        };
        if !x.is_finite() || !extra.iter().all(|v| v.is_finite()) {
            return None;
        }
        if let Some(cell) = cell {
            cell.get_or_init(|| (x, *extra));
        }
        Some(x)
    }
}

#[cfg(feature = "archive")]
mod wire_schema {
    use super::*;
    use crate::archive::{Corrupt, Reader, Result, Writer};
    impl<const N: usize, const MASK: bool> Function<N, MASK> {
        pub(in crate::compiler) fn save(&self, w: &mut Writer) -> Result<()> {
            match &self.code {
                Code::Bytecode(b) => w.put(b),
                #[cfg(any(test, feature = "internal-testing"))]
                Code::Tree(..) => Err(crate::archive::ArchiveError::Unsupported),
            }
        }
        pub(in crate::compiler) fn restore(r: &mut Reader<'_>, inputs: &InputLayout, len: usize) -> Result<Self> {
            let b = r.get::<bytecode::Bytecode>()?;
            if inputs.fields.len() + inputs.context_inputs.len() > CAP
                || inputs
                    .geometry_slot
                    .is_some_and(|n| !matches!(inputs.fields.get(n as usize), Some(InputField::Geometry)))
                || inputs.zoom_slot.is_some_and(|n| !matches!(inputs.fields.get(n as usize), Some(InputField::Zoom)))
                || !b.check::<N, MASK>(inputs, len)
            {
                return Err(Corrupt);
            }
            Ok(Self { code: Code::Bytecode(b), results: tile_inputs::StringResultCache::new(inputs) })
        }
    }
}
