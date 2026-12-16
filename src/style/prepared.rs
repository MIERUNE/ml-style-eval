//! Share fixed-zoom programs across layers without copying the style or its expression trees.

use super::Document;
use crate::property::PropertyRepr;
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
                let properties = layer.layout.values().chain(layer.paint.values()).filter_map(PropValue::as_expression);
                for expr in layer.filter.as_deref().into_iter().chain(properties) {
                    if expr.kind == Kind::Composite {
                        expressions.entry(core::ptr::from_ref(expr).addr()).or_insert_with(|| expr.prepare_zoom(zoom));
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
        self.expressions
            .get(&core::ptr::from_ref(expression).addr())
            .cloned()
            .unwrap_or_else(|| PreparedExpression::unspecialized(expression, self.zoom))
    }

    /// Resolve a paint or layout value once for a batch of features.
    pub fn property(&self, value: &'a PropValue) -> PreparedProperty<'a> {
        PreparedProperty(match &value.0 {
            PropertyRepr::Expr(expr) => PreparedValue::Expression(self.expression(expr)),
            PropertyRepr::Constant(value) => PreparedValue::Constant(value),
            PropertyRepr::Function(function) => PreparedValue::Function(function),
        })
    }
}

/// A property resolved by [`PreparedDocument::property`].
pub struct PreparedProperty<'a>(PreparedValue<'a>);

impl<'a> From<PreparedExpression<'a>> for PreparedProperty<'a> {
    fn from(expr: PreparedExpression<'a>) -> Self {
        Self(PreparedValue::Expression(expr))
    }
}

enum PreparedValue<'a> {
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
    pub fn evaluate(&self, ctx: &EvalCtx) -> Value {
        self.evaluate_local(ctx, None)
    }

    /// Preserve expression errors and raw values as in [`PropValue::try_evaluate`].
    pub fn try_evaluate(&self, ctx: &EvalCtx) -> Result<Value, crate::RuntimeError> {
        self.try_evaluate_local(ctx, None)
    }

    fn try_evaluate_local(
        &self,
        ctx: &EvalCtx,
        bindings: Option<&mut crate::PreparedBindings>,
    ) -> Result<Value, crate::RuntimeError> {
        match &self.0 {
            PreparedValue::Expression(expr) => expr.evaluate_local(ctx, bindings),
            PreparedValue::Constant(value) => Ok((*value).clone()),
            PreparedValue::Function(function) => Ok(function.evaluate(ctx)),
        }
    }

    fn evaluate_local(&self, ctx: &EvalCtx, bindings: Option<&mut crate::PreparedBindings>) -> Value {
        match &self.0 {
            PreparedValue::Constant(value) => (*value).clone(),
            PreparedValue::Expression(expr) => expr.evaluate_with_defaults(ctx, bindings),
            PreparedValue::Function(function) => function.evaluate(ctx),
        }
    }
}

/// Worker-local state for a [`PreparedProperty`]. The compiled programs stay shared.
pub struct PreparedPropertyScan<'a> {
    property: &'a PreparedProperty<'a>,
    bindings: crate::PreparedBindings,
}

impl PreparedPropertyScan<'_> {
    /// Like [`PreparedProperty::try_evaluate`], reusing this scan's dictionary bindings.
    pub fn try_evaluate(&mut self, ctx: &EvalCtx) -> Result<Value, crate::RuntimeError> {
        self.property.try_evaluate_local(ctx, Some(&mut self.bindings))
    }

    /// Apply the same defaults as [`PreparedProperty::evaluate`].
    pub fn evaluate(&mut self, ctx: &EvalCtx) -> Value {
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
    use alloc::sync::Arc;
    use serde_json::json;

    #[test]
    fn shared_layers_prepare_once_and_keep_independent_zoom_views() {
        let layer = json!({"id":"a","type":"line","paint":{
            "line-width":["interpolate",["linear"],["zoom"],10,["number",["get","w"]],14,10]
        }});
        let mut other = layer.clone();
        other["id"] = json!("b");
        let doc = Document::parse_lenient(json!({"version":8,"layers":[layer,other]}));
        let first = doc.prepare_zoom(11.);
        let second = doc.prepare_zoom(13.);
        assert_eq!(first.expressions.len(), 1);
        let width = |i: usize| doc.layers[i].paint(Paint::LineWidth);
        let a = width(0).as_expression().unwrap();
        let b = width(1).as_expression().unwrap();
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
            assert_eq!(first.property(width(0)).evaluate(&ctx).as_f64(), Some(expected));
            assert_eq!(second.property(width(1)).evaluate(&ctx).as_f64(), Some(expected));
        }
        ctx.globals.zoom = 11.;
        ctx.set_feature(None);
        assert!(first.expression(a).try_evaluate(&ctx).is_err());
        let property = first.property(width(0));
        assert_eq!(property.evaluate(&ctx).as_f64(), Some(1.));
        assert_eq!(property.scan().evaluate(&ctx).as_f64(), Some(1.));
        assert!(doc.prepare_zoom(f64::NAN).expressions.is_empty());
    }

    #[test]
    fn filters_layout_and_legacy_properties_use_the_actual_context() {
        let doc = Document::parse_lenient(json!({"version":8,"layers":[{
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
        assert!(layer.layout(Layout::IconSize).as_legacy_function().is_some());
        let props = Object::from_iter([("class".into(), Value::from("city")), ("size".into(), Value::Number(17.))]);
        let feature = Feature { properties: Properties::Object(props.into()), ..Default::default() };
        let mut ctx = EvalCtx { feature: Some(&feature), ..Default::default() };
        for zoom in [12., 8.] {
            ctx.globals.zoom = zoom;
            assert_eq!(predicate.evaluate(&ctx).is_truthy(), zoom >= 10.);
            for key in [Layout::IconSize, Layout::TextSize, Layout::TextField, Layout::Visibility] {
                let value = layer.layout(key);
                let property = prepared.property(value);
                assert_eq!(property.scan().evaluate(&ctx).to_json(), property.evaluate(&ctx).to_json());
                assert_eq!(
                    property.evaluate(&ctx).to_json(),
                    value.evaluate(&crate::EvalCtx::at_zoom(zoom).with_feature(&feature)).to_json()
                );
            }
        }
    }
}
