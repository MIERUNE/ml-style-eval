//! Properties evaluated once per camera position, without a feature.
use super::{DiagnosticCode, Light, Projection, PropertyName, Sky, Terrain};
use crate::{Dependencies, Globals, Node, PropValue, Spec, Value};
use serde_json::Value as J;
use std::{marker::PhantomData, sync::Arc};

pub struct Field {
    pub(crate) name: &'static str,
    pub(crate) spec: &'static Spec<'static>,
    pub(crate) required: bool,
    pub(crate) transition: bool,
    pub(crate) min: Option<f64>,
    pub(crate) max: Option<f64>,
}

// Only generated section keys can provide the reference metadata.
pub trait Section {
    const NAME: &'static str;
    const FIELDS: &'static [Field];
}

/// A key from one root section of the bundled style reference.
pub trait RootKey: Section + Copy + Eq + std::fmt::Debug + for<'a> PropertyName<'a, Self> {
    /// JSON spelling of the property.
    fn name(self) -> &'static str {
        Self::FIELDS[self.slot()].name
    }

    /// Look up a key by its JSON spelling.
    fn from_name(name: &str) -> Option<Self>;

    #[doc(hidden)]
    fn slot(self) -> usize;
}

/// Properties of a declared light, sky, terrain or projection section.
///
/// Keys from other sections are rejected at compile time.
///
/// ```compile_fail
/// use ml_style_eval::style::{Light, RootProperties, Sky};
/// fn example(light: &RootProperties<Light>) {
///     light.evaluate(Sky::SkyColor, 14.);
/// }
/// ```
#[derive(Debug)]
pub struct RootProperties<K: RootKey> {
    values: Box<[Option<PropValue>]>,
    key: PhantomData<K>,
}

type Report<'a> = &'a mut dyn FnMut(DiagnosticCode, String, String);

pub(super) struct Sections {
    pub light: Option<RootProperties<Light>>,
    pub sky: Option<RootProperties<Sky>>,
    pub terrain: Option<RootProperties<Terrain>>,
    pub projection: Option<RootProperties<Projection>>,
}

pub(super) fn sections(style: &J, report: Report<'_>) -> Sections {
    Sections {
        light: RootProperties::compile(style, report),
        sky: RootProperties::compile(style, report),
        terrain: RootProperties::compile(style, report),
        projection: RootProperties::compile(style, report),
    }
}

impl<K: RootKey> RootProperties<K> {
    /// Look up a property by key or JSON name, including defaults.
    pub fn get<'a>(&self, name: impl PropertyName<'a, K>) -> Option<&PropValue> {
        let key = match name.resolve() {
            Ok(key) => key,
            Err(name) => K::from_name(name)?,
        };
        self.values[key.slot()].as_ref()
    }

    /// Evaluate at a fractional zoom. An unknown or missing required property returns None.
    pub fn evaluate<'a>(&self, name: impl PropertyName<'a, K>, zoom: f64) -> Option<Value> {
        Some(self.get(name)?.eval_globals(Globals { zoom, ..Default::default() }))
    }

    fn compile(style: &J, report: Report<'_>) -> Option<Self> {
        let (name, fields) = (K::NAME, K::FIELDS);
        let value = style.get(name)?;
        let Some(input) = value.as_object() else {
            report(DiagnosticCode::Structure, name.into(), "Expected an object.".into());
            return None;
        };
        for (key, v) in input {
            if fields.iter().any(|f| f.name == key) {
                continue;
            }
            let path = format!("{name}.{key}");
            if key.strip_suffix("-transition").is_some_and(|k| fields.iter().any(|f| f.name == k && f.transition)) {
                check_transition(v, &path, report);
            } else {
                report(DiagnosticCode::Structure, path, "Unknown property.".into());
            }
        }
        let mut values = Vec::with_capacity(fields.len());
        for field in fields {
            let property = match input.get(field.name) {
                Some(v) => field.compile(v, &format!("{name}.{}", field.name), report),
                None => {
                    if field.required {
                        report(
                            DiagnosticCode::Structure,
                            format!("{name}.{}", field.name),
                            "Required property missing.".into(),
                        );
                    }
                    None
                }
            };
            values.push(
                property.or_else(|| {
                    field.spec.default_json().map(|_| PropValue::Constant(crate::spec_default(field.spec)))
                }),
            );
        }
        Some(Self { values: values.into_boxed_slice(), key: PhantomData })
    }
}

impl Field {
    fn compile(&self, input: &J, path: &str, report: Report<'_>) -> Option<PropValue> {
        use DiagnosticCode::*;
        let spec = self.spec;
        let value = if crate::is_expression(input) {
            if !spec.zoom {
                report(PropertyType, path.into(), "Expected a literal value.".into());
                return None;
            }
            let expr = match crate::compile_expression(input, spec, None, true) {
                Ok(e) => e,
                Err(errors) => {
                    for e in errors {
                        report(Compilation, format!("{path}{}", e.key), e.message);
                    }
                    return None;
                }
            };
            if !Dependencies::ZOOM.contains(expr.dependencies()) {
                report(Compilation, path.into(), "Only zoom may vary in this expression.".into());
                return None;
            }
            match &expr.expr.node {
                Node::Literal(v) => v.clone(),
                _ => return Some(PropValue::Expr(Arc::new(expr))),
            }
        } else {
            if crate::check_expression_depth(input).is_err() {
                report(PropertyType, path.into(), "Invalid property value.".into());
                return None;
            }
            // A projection transition can itself be an object. Layer property
            // compilation would interpret that object as a legacy function.
            let Some(p) = crate::decode_property_value(input, spec.ty) else {
                report(PropertyType, path.into(), format!("Invalid {}.", spec.ty));
                return None;
            };
            p
        };
        let valid = match (spec.ty, &value) {
            ("number", Value::Number(n)) => {
                if !n.is_finite() || self.min.is_some_and(|min| *n < min) || self.max.is_some_and(|max| *n > max) {
                    report(PropertyRange, path.into(), format!("{n} is outside the allowed range."));
                    return None;
                }
                true
            }
            ("color", Value::Color(_)) | ("string", Value::String(_)) => true,
            ("enum", Value::String(s)) => spec.enum_values().contains(s),
            ("array", Value::Array(a)) => {
                spec.length.is_none_or(|n| n == a.len()) && a.iter().all(|x| x.as_f64().is_some())
            }
            ("projectionDefinition", v) => crate::expression::valid_projection(v),
            _ => false,
        };
        if !valid {
            report(PropertyType, path.into(), format!("Expected a valid {}.", spec.ty));
            return None;
        }
        Some(PropValue::Constant(value))
    }
}

fn check_transition(value: &J, path: &str, report: Report<'_>) {
    let Some(fields) = value.as_object() else {
        report(DiagnosticCode::Structure, path.into(), "Expected a transition object.".into());
        return;
    };
    for (key, v) in fields {
        if !matches!(key.as_str(), "duration" | "delay") {
            report(DiagnosticCode::Structure, format!("{path}.{key}"), "Unknown transition property.".into());
        } else if !v.as_f64().is_some_and(|n| n >= 0.) {
            report(DiagnosticCode::PropertyRange, format!("{path}.{key}"), "Expected nonnegative milliseconds.".into());
        }
    }
}
