use crate::{Object, ParseError, ParseErrors, Value};
use serde_json::Value as Json;
use std::sync::Arc;

/// A shared snapshot of global state. Pass it to [`crate::EvalCtx::with_global_state`].
/// Missing keys and keys explicitly set to null are distinct.
#[derive(Debug, Clone, Default)]
pub struct GlobalState(Arc<Object>);

impl GlobalState {
    /// Read the style's `state` object, taking the `default` from each declaration.
    /// A declaration without a default contributes null.
    pub fn from_declarations(input: &Json) -> Result<Self, ParseErrors> {
        Self::check_declarations(input)?;
        Ok(Self(Arc::new(Self::defaults(input))))
    }

    pub(crate) fn check_declarations(input: &Json) -> Result<(), ParseErrors> {
        let mut errors = Vec::new();
        for (name, declaration) in Self::object(input)? {
            if !declaration.is_object() {
                errors.push(ParseError {
                    key: format!("[{}]", Json::String(name.clone())),
                    message: "Expected a state declaration object.".into(),
                });
            }
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.into()) }
    }

    /// Read a flat map of overrides. Object values are used as supplied.
    pub fn from_values(input: &Json) -> Result<Self, ParseErrors> {
        Self::object(input)?;
        let Value::Object(values) = Value::from_json(input) else { unreachable!() };
        Ok(Self(values))
    }

    fn object(input: &Json) -> Result<&serde_json::Map<String, Json>, ParseErrors> {
        crate::check_depth(input, 0)?;
        input.as_object().ok_or_else(|| {
            vec![ParseError { key: String::new(), message: "Expected a global state object.".into() }].into()
        })
    }

    pub(crate) fn defaults(input: &Json) -> Object {
        let mut values = Object::new();
        for (name, declaration) in input.as_object().into_iter().flatten() {
            values.insert(name.as_str().into(), Value::from_json(&declaration["default"]));
        }
        values
    }

    /// Inspect the snapshot without copying it.
    pub fn values(&self) -> &Object {
        &self.0
    }
}

impl From<GlobalState> for Arc<Object> {
    fn from(state: GlobalState) -> Self {
        state.0
    }
}
