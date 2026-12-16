//! Validate numeric stops and prepare interpolation data for the evaluator.

use super::{J, ParseCtx};
use crate::color::ColorSpace;
use crate::expr::{ColorStops, Expr, InterpolateNode, Interpolation, Node};
use crate::types::Type;
use crate::value::Value;
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;

impl ParseCtx<'_> {
    fn parse_interpolation_method(&self, method: Option<&J>) -> Option<Interpolation> {
        let Some((name, params)) = method.and_then(J::as_array).and_then(|items| items.split_first()) else {
            return self.fail("The interpolation method must be a nonempty array starting with its name.", &[1]);
        };
        match name.as_str() {
            Some("linear") => Some(Interpolation::Linear),
            Some("exponential") => match params.first().and_then(J::as_f64) {
                Some(base) => Some(Interpolation::Exponential(base)),
                None => self.fail("Exponential interpolation requires a numeric base.", &[1, 1]),
            },
            Some("cubic-bezier") => {
                if let [x1, y1, x2, y2] = params {
                    let points = [x1, y1, x2, y2].map(|v| v.as_f64().unwrap_or(f64::NAN));
                    if points.iter().all(|n| (0.0..=1.0).contains(n)) {
                        return Some(Interpolation::CubicBezier(points));
                    }
                }
                self.fail(
                    "Cubic bezier interpolation requires four numeric arguments with values between 0 and 1.",
                    &[1],
                )
            }
            _ => {
                let name = if name.is_null() { "null".into() } else { Value::from_json(name).to_js_string() };
                self.fail(format!("Unknown interpolation type {name}"), &[1, 0])
            }
        }
    }

    pub(super) fn parse_stop_expression(&self, op: &str, args: &[J]) -> Option<Expr> {
        // Validate the interpolation method first, preserving error precedence.
        let method = if op == "step" { None } else { Some(self.parse_interpolation_method(args.get(1))?) };
        let arity = args.len() - 1;
        if arity < 4 || !arity.is_multiple_of(2) {
            let prefix =
                if method.is_some() { "an interpolation method and an input" } else { "an input and a default output" };
            return self.fail(format!("'{op}' requires {prefix} followed by one or more stop/output pairs."), &[]);
        }
        let (name, input_index, first_output) = match method {
            Some(_) => ("interpolate", 2, 4),
            None => ("step", 1, 2),
        };
        let input = self.parse_at(&args[input_index], input_index, Some(Type::Number))?;
        let space = match op {
            "interpolate-hcl" => ColorSpace::Hcl,
            "interpolate-lab" => ColorSpace::Lab,
            "interpolate-oklab" => ColorSpace::Oklab,
            "interpolate-oklch" => ColorSpace::Oklch,
            _ => ColorSpace::Rgb,
        };
        let mut expected = if space != ColorSpace::Rgb && self.expected != Some(Type::ColorArray) {
            Some(Type::Color)
        } else {
            self.output_type()
        };

        // The first step output has an implicit -infinity label. Every other
        // output follows a literal numeric label in the source array.
        let count = (args.len() - first_output).div_ceil(2);
        let mut labels = Vec::with_capacity(count);
        let mut outputs = Vec::with_capacity(count);
        for i in (first_output..args.len()).step_by(2) {
            let label = if method.is_none() && outputs.is_empty() {
                f64::NEG_INFINITY
            } else {
                let Some(label) = args[i - 1].as_f64() else {
                    return self.fail(
                        format!(
                            "Input/output pairs for \"{name}\" expressions must be defined using literal numeric \
                            values (not computed expressions) for the input values."
                        ),
                        &[i - 1],
                    );
                };
                label
            };
            if labels.last().is_some_and(|&previous| previous >= label) {
                return self.fail(
                    format!(
                        "Input/output pairs for \"{name}\" expressions must be arranged with input values \
                        in strictly ascending order."
                    ),
                    &[i - 1],
                );
            }
            let output = self.parse_at(&args[i], i, expected.clone())?;
            expected.get_or_insert_with(|| output.ty.clone());
            labels.push(label);
            outputs.push(output);
        }
        let ty = expected?;
        let key = self.argument_path();
        let Some(interpolation) = method else {
            return Some(Expr { ty, node: Node::Step { input: Box::new(input), labels, outputs, key } });
        };
        if !ty.is_interpolatable() {
            return self.fail(format!("Type {ty} is not interpolatable."), &[]);
        }
        let colors = ColorStops::prepare(space, &outputs);
        let exponential_denominators = interpolation.exponential_denominators(&labels);
        let curve =
            InterpolateNode { colors, space, interpolation, exponential_denominators, input, labels, outputs, key };
        Some(Expr { ty, node: Node::Interpolate(Arc::new(curve)) })
    }
}
