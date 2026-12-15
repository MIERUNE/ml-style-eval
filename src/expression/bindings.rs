//! Lazy values for active `let` scopes. Keep the cache off the compiled
//! expression and the caller's context so neither retains feature data.

use super::{Binding, EvalCtx, EvalResult, Expr, MAX_BOUND_BYTES, Value, bound_too_large};
use std::cell::RefCell;
use std::sync::Arc;

struct Slot {
    // The enclosing let owns the Arc for the lifetime of the scope. The
    // address identifies a binding across shadowing and is never dereferenced.
    expression: *const Expr,
    result: Option<EvalResult>,
    charged_bytes: usize,
}

#[derive(Default)]
struct Bindings {
    slots: Vec<Slot>,
    held_bytes: usize,
}

thread_local! {
    static ACTIVE: RefCell<Bindings> = RefCell::new(Bindings::default());
}

pub(super) struct Scope {
    start: usize,
}

impl Scope {
    pub(super) fn enter(bindings: &[Binding]) -> Self {
        ACTIVE.with_borrow_mut(|active| {
            let start = active.slots.len();
            for binding in bindings {
                if binding.referenced {
                    active.slots.push(Slot {
                        expression: Arc::as_ptr(&binding.expression),
                        result: None,
                        charged_bytes: 0,
                    });
                }
            }
            Self { start }
        })
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.with_borrow_mut(|active| {
            // An outer binding can be evaluated for the first time inside
            // this scope. Release only values owned by the departing slots.
            let released: usize = active.slots.drain(self.start..).map(|slot| slot.charged_bytes).sum();
            active.held_bytes -= released;
        });
    }
}

pub(super) fn resolve(bound: &Arc<Expr>, ctx: &EvalCtx, name: &str, key: &str) -> EvalResult {
    enum Lookup {
        Unbound,
        Pending(usize),
        Cached(EvalResult),
    }
    let slot = ACTIVE.with_borrow(|active| {
        let Some(index) = active.slots.iter().rposition(|slot| slot.expression == Arc::as_ptr(bound)) else {
            return Lookup::Unbound;
        };
        match &active.slots[index].result {
            Some(result) => Lookup::Cached(result.clone()),
            None => Lookup::Pending(index),
        }
    });
    let index = match slot {
        // Constant folding can evaluate a variable outside its enclosing let.
        Lookup::Unbound => return bound.evaluate(ctx),
        Lookup::Cached(result) => return result,
        Lookup::Pending(index) => index,
    };

    // Nested evaluations can push and pop slots above this one. Release
    // the RefCell borrow before recursing and use the stable index afterward.
    let mut result = bound.evaluate(ctx);
    ACTIVE.with_borrow_mut(|active| {
        let bytes = result.as_ref().map_or(0, estimated_bytes);
        if bytes > MAX_BOUND_BYTES - active.held_bytes {
            result = Err(bound_too_large(name, key));
        } else {
            active.held_bytes += bytes;
            active.slots[index].charged_bytes = bytes;
        }
        active.slots[index].result = Some(result.clone());
    });
    result
}

// Charge strings and formatted text by length. For arrays use a flat
// per-element estimate so sharing a large array does not require a traversal.
fn estimated_bytes(value: &Value) -> usize {
    let base = size_of::<Value>();
    let payload = match value {
        Value::String(text) => text.len(),
        Value::Array(items) => items.len().saturating_mul(base + 16),
        Value::Formatted(label) => label
            .sections
            .iter()
            .fold(0usize, |size, section| size.saturating_add(base).saturating_add(section.text.len())),
        _ => 0,
    };
    base.saturating_add(payload)
}
