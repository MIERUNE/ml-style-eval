//! Retain only programs used by the last revision. Metadata, inherited fields,
//! declaration flags and sharing groups are rebuilt in current document order.
use super::{
    Diagnostic, Document,
    programs::{Declaration, Syntax},
};
use crate::{Expr, Expression, Node, ParseError, hash::HashMap};
use alloc::sync::Arc;
use alloc::vec::Vec;
use serde_json::Value as J;

/// Compile successive JSON revisions with the built-in reference. Each returned
/// document owns its programs and remains usable after the next update.
#[derive(Default)]
pub struct IncrementalCompiler {
    programs: HashMap<Vec<u8>, Arc<Expression>>,
    state: J,
    reused: usize,
}

impl IncrementalCompiler {
    /// Compile and validate the current revision, including all diagnostics for
    /// invalid declarations. Invalid programs are never cached.
    pub fn update(&mut self, style: J) -> (Document, Vec<Diagnostic>) {
        let previous = core::mem::take(self);
        let mut next = Self { state: style["state"].clone(), ..Default::default() };
        let (compiled, diagnostics) =
            super::validation::check_with_cache(&style, false, Some(Reuse { previous: &previous, next: &mut next }));
        *self = next;
        (Document::assemble(style, compiled), diagnostics)
    }

    /// Distinct filter and property expressions reused from the preceding revision.
    pub fn reused_expressions(&self) -> usize {
        self.reused
    }

    /// Distinct expression programs retained for the next revision.
    pub fn cached_expressions(&self) -> usize {
        self.programs.len()
    }
}

pub(super) struct Reuse<'a> {
    previous: &'a IncrementalCompiler,
    next: &'a mut IncrementalCompiler,
}

fn unchanged(expr: &Expr, old: &J, new: &J) -> bool {
    if let Node::GlobalState(key) = &expr.node {
        return Syntax(&old[key]["default"]) == Syntax(&new[key]["default"]);
    }
    expr.try_each_child(|child| unchanged(child, old, new).then_some(())).is_some()
}

impl Reuse<'_> {
    pub(super) fn resolve(
        &mut self,
        declaration: Declaration<'_>,
        input: &J,
        build: impl FnOnce() -> Result<Expression, Vec<ParseError>>,
    ) -> Result<Arc<Expression>, Vec<ParseError>> {
        // Keep exact syntax, including object order and signed zero, without
        // retaining a second JSON tree. Only distinct programs reach this path.
        let mut key = match declaration {
            Declaration::Filter => vec![0],
            Declaration::Builtin(id) => vec![1, id],
            Declaration::Custom(_) => return build().map(Arc::new),
        };
        crate::value::append_json(&mut key, input);
        let program = match self.previous.programs.get(&key) {
            Some(expr)
                if (self.previous.state.is_null() && self.next.state.is_null())
                    || unchanged(&expr.expr, &self.previous.state, &self.next.state) =>
            {
                self.next.reused += 1;
                expr.clone()
            }
            _ => Arc::new(build()?),
        };
        self.next.programs.insert(key, program.clone());
        Ok(program)
    }
}
