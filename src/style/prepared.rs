//! Share fixed-zoom programs across layers without copying the style or its expression trees.

use super::Document;
use crate::{EvalCtx, Expression, Kind, PreparedExpression, PropValue, Value, function::LegacyFunction, hash::HashMap};

/// Layer filters and properties specialized for one zoom. The original document
/// remains usable at other zooms, including alongside other prepared views.
pub struct PreparedDocument<'a> {
    zoom: f64,
    // Each entry borrows its expression, keeping its address stable for the life
    // of the map. Cache unsuccessful attempts too, since layers share expressions.
    pub(crate) expressions: HashMap<usize, PreparedExpression<'a>>,
}

impl Document {
    /// Prepare each distinct layer expression that depends on both zoom and feature data once.
    /// The caller still supplies the actual zoom in [`EvalCtx`]. Non-finite zooms
    /// and expressions that cannot be specialized use ordinary evaluation.
    pub fn prepare_zoom(&self, zoom: f64) -> PreparedDocument<'_> {
        let mut expressions = HashMap::default();
        if zoom.is_finite() {
            for layer in &self.layers {
                let properties = layer.layout.values().chain(layer.paint.values()).filter_map(|value| match value {
                    PropValue::Expr(expr) => Some(expr.as_ref()),
                    _ => None,
                });
                for expr in layer.filter.as_deref().into_iter().chain(properties) {
                    if expr.kind == Kind::Composite {
                        expressions.entry(std::ptr::from_ref(expr).addr()).or_insert_with(|| expr.prepare_zoom(zoom));
                    }
                }
            }
        }
        PreparedDocument { zoom, expressions }
    }
}

impl<'a> PreparedDocument<'a> {
    /// Resolve a filter or other layer expression before iterating over features.
    /// Expressions from outside this document use their original program.
    pub fn expression(&self, expression: &'a Expression) -> PreparedExpression<'a> {
        self.expressions.get(&std::ptr::from_ref(expression).addr()).cloned().unwrap_or(PreparedExpression {
            expression,
            zoom: self.zoom,
            zoom_input: self.zoom,
            palette: None,
            program: None,
        })
    }

    /// Resolve a paint or layout value once for a batch of features.
    pub fn property(&self, value: &'a PropValue) -> PreparedProperty<'a> {
        match value {
            PropValue::Expr(expr) => PreparedProperty::Expression(self.expression(expr)),
            PropValue::Constant(value) => PreparedProperty::Constant(value),
            PropValue::Function(function) => PreparedProperty::Function(function),
        }
    }
}

/// A property resolved by [`PreparedDocument::property`].
pub enum PreparedProperty<'a> {
    Constant(&'a Value),
    Expression(PreparedExpression<'a>),
    Function(&'a LegacyFunction),
}

impl PreparedProperty<'_> {
    /// Reuse worker-local MVT bindings across features, including at other zooms.
    pub fn scan(&self) -> PreparedPropertyScan<'_> {
        PreparedPropertyScan { property: self, bindings: Default::default() }
    }

    /// Evaluate with the actual zoom and feature, applying the property's defaults.
    /// Direct MVT evaluation can contend for a shared dictionary. Use [`Self::scan`]
    /// for repeated evaluations from multiple workers.
    pub fn evaluate(&self, ctx: &mut EvalCtx) -> Value {
        self.evaluate_local(ctx, None)
    }

    fn evaluate_local(&self, ctx: &EvalCtx, bindings: Option<&mut crate::PreparedBindings>) -> Value {
        match self {
            Self::Constant(value) => (*value).clone(),
            Self::Expression(expr) => expr.evaluate_with_defaults(ctx, bindings),
            Self::Function(function) => function.evaluate(ctx.globals.zoom, ctx.feature),
        }
    }
}

/// Worker-local state for a [`PreparedProperty`]. The compiled programs stay shared.
pub struct PreparedPropertyScan<'a> {
    property: &'a PreparedProperty<'a>,
    bindings: crate::PreparedBindings,
}

impl PreparedPropertyScan<'_> {
    /// Apply the same defaults as [`PreparedProperty::evaluate`].
    pub fn evaluate(&mut self, ctx: &mut EvalCtx) -> Value {
        self.property.evaluate_local(ctx, Some(&mut self.bindings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Feature, Object, Properties,
        style::{Layout, Paint},
    };
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn shared_layers_prepare_once_and_keep_independent_zoom_views() {
        let layer = json!({"id":"a","type":"line","paint":{
            "line-width":["interpolate",["linear"],["zoom"],10,["number",["get","w"]],14,10]
        }});
        let mut other = layer.clone();
        other["id"] = json!("b");
        let doc = Document::parse(json!({"version":8,"layers":[layer,other]}));
        let first = doc.prepare_zoom(11.);
        let second = doc.prepare_zoom(13.);
        assert_eq!(first.expressions.len(), 1);
        let width = |i: usize| doc.layers[i].paint(Paint::LineWidth);
        let PropValue::Expr(a) = width(0) else { panic!() };
        let PropValue::Expr(b) = width(1) else { panic!() };
        assert!(Arc::ptr_eq(
            first.expression(a).program.as_ref().unwrap(),
            first.expression(b).program.as_ref().unwrap()
        ));
        let feature = Feature {
            properties: Properties::Object(Object::from_iter([("w".into(), Value::Number(2.))]).into()),
            ..Default::default()
        };
        let mut ctx = EvalCtx { feature: Some(&feature), ..Default::default() };
        for (zoom, expected) in [(11., 4.), (13., 8.), (14., 10.), (10., 2.)] {
            ctx.globals.zoom = zoom;
            assert_eq!(first.property(width(0)).evaluate(&mut ctx).as_f64(), Some(expected));
            assert_eq!(second.property(width(1)).evaluate(&mut ctx).as_f64(), Some(expected));
        }
        ctx.globals.zoom = 11.;
        ctx.feature = None;
        assert!(first.expression(a).evaluate_without_error_handling(&mut ctx).is_err());
        let property = first.property(width(0));
        assert_eq!(property.evaluate(&mut ctx).as_f64(), Some(1.));
        assert_eq!(property.scan().evaluate(&mut ctx).as_f64(), Some(1.));
        assert!(doc.prepare_zoom(f64::NAN).expressions.is_empty());
    }

    #[test]
    fn filters_layout_and_legacy_properties_use_the_actual_context() {
        let doc = Document::parse(json!({"version":8,"layers":[{
            "id":"labels","type":"symbol",
            "filter":["step",["zoom"],false,10,["==",["get","class"],"city"]],
            "layout":{"text-size":["step",["zoom"],8,10,["number",["get","size"]]],
                      "icon-size":{"stops":[[0,1],[12,3]]},
                      "text-field":["concat","City ",["get","class"]]}
        }]}));
        let layer = &doc.layers[0];
        let filter = layer.filter.as_ref().unwrap();
        let prepared = doc.prepare_zoom(12.);
        let predicate = prepared.expression(filter);
        assert!(predicate.program.is_some());
        assert!(matches!(layer.layout(Layout::IconSize), PropValue::Function(_)));
        let props = Object::from_iter([("class".into(), Value::str("city")), ("size".into(), Value::Number(17.))]);
        let feature = Feature { properties: Properties::Object(props.into()), ..Default::default() };
        let mut ctx = EvalCtx { feature: Some(&feature), ..Default::default() };
        for zoom in [12., 8.] {
            ctx.globals.zoom = zoom;
            assert_eq!(predicate.evaluate(&mut ctx).truthy(), zoom >= 10.);
            for key in [Layout::IconSize, Layout::TextSize, Layout::TextField, Layout::Visibility] {
                let value = layer.layout(key);
                let property = prepared.property(value);
                assert_eq!(property.scan().evaluate(&mut ctx).to_json(), property.evaluate(&mut ctx).to_json());
                assert_eq!(
                    property.evaluate(&mut ctx).to_json(),
                    value.eval(zoom, Some(&feature), None, &doc.global_state).to_json()
                );
            }
        }
    }
}
