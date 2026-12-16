//! Infer a shared result type and index match labels in source order.

use super::{Annotation, J, ParseCtx};
use crate::expr::{Cases, Expr, Node};
use crate::math;
use crate::types::{Type, is_subtype};
use alloc::boxed::Box;
use alloc::vec::Vec;

impl ParseCtx<'_> {
    pub(super) fn parse_case(&self, args: &[J]) -> Option<Expr> {
        if args.len() < 4 || !args.len().is_multiple_of(2) {
            return self.fail("'case' requires one or more condition/output pairs followed by a fallback value.", &[]);
        }
        let mut out = self.output_type();
        let mut branches = Vec::with_capacity((args.len() - 2) / 2);
        let mut i = 1;
        while i < args.len() - 1 {
            let test = self.parse_at(&args[i], i, Some(Type::Boolean))?;
            let result = self.parse_at(&args[i + 1], i + 1, out.clone())?;
            out.get_or_insert_with(|| result.ty.clone());
            branches.push((test, result));
            i += 2;
        }
        let otherwise = self.parse_at(&args[args.len() - 1], args.len() - 1, out.clone())?;
        Some(Expr { ty: out?, node: Node::Case { branches, otherwise: Box::new(otherwise) } })
    }

    pub(super) fn parse_coalesce(&self, args: &[J]) -> Option<Expr> {
        if args.len() < 2 {
            return self.fail("Expected at least one argument.", &[]);
        }
        let expected = self.expected.as_ref();
        let mut out = self.output_type();
        let mut parsed = Vec::with_capacity(args.len() - 1);
        for (i, a) in args.iter().enumerate().skip(1) {
            let p = self.child(i, out.clone()).parse_expression(a, Some(Annotation::Omit))?;
            out.get_or_insert_with(|| p.ty.clone());
            parsed.push(p);
        }
        let out = out?;
        let needs_annotation = expected.is_some_and(|e| parsed.iter().any(|a| !is_subtype(e, &a.ty)));
        Some(Expr { ty: if needs_annotation { Type::Value } else { out }, node: Node::Coalesce(parsed) })
    }

    pub(super) fn parse_match(&self, args: &[J]) -> Option<Expr> {
        if args.len() < 5 {
            return self.fail(format!("Expected at least 4 arguments, but found only {}.", args.len() - 1), &[]);
        }
        if args.len() % 2 != 1 {
            return self.fail("'match' requires an input, label/output pairs and a final fallback value.", &[]);
        }
        let mut input_type: Option<Type> = None;
        let mut out = self.output_type();
        // Preserve source-order diagnostics: duplicates must be detected before
        // parsing each arm's output. Append increasing labels directly, then
        // switch to a tree on the first inversion to avoid quadratic shifts.
        enum Labels<K> {
            Sorted(Vec<(K, u32)>),
            Tree(alloc::collections::BTreeMap<K, u32>),
        }
        impl<K: Ord> Labels<K> {
            fn insert(&mut self, key: K, output: u32) -> bool {
                if let Self::Sorted(v) = self {
                    if v.last().is_none_or(|(last, _)| last < &key) {
                        v.push((key, output));
                        return true;
                    }
                    *self = Self::Tree(core::mem::take(v).into_iter().collect());
                }
                let Self::Tree(t) = self else { unreachable!() };
                t.insert(key, output).is_none()
            }

            fn sorted(self) -> Vec<(K, u32)> {
                match self {
                    Self::Sorted(v) => v,
                    Self::Tree(t) => t.into_iter().collect(),
                }
            }
        }
        let mut numbers = Labels::Sorted(Vec::new());
        let mut strings = Labels::Sorted(Vec::new());
        let mut outputs = Vec::with_capacity((args.len() - 3) / 2);
        let mut i = 2;
        while i < args.len() - 1 {
            let labels = match &args[i] {
                J::Array(a) => a.as_slice(),
                l => core::slice::from_ref(l),
            };
            let lctx = self.child(i, None);
            if labels.is_empty() {
                return lctx.fail("Expected at least one branch label.", &[]);
            }
            for label in labels {
                let output = outputs.len() as u32;
                let (lt, unique) = match label {
                    J::Number(n) => {
                        let Some(n) = n.as_f64().filter(|n| n.abs() <= 9007199254740991.0) else {
                            return lctx.fail("Branch labels must be integers no larger than 9007199254740991.", &[]);
                        };
                        if math::floor(n) != n {
                            return lctx.fail("Numeric branch labels must be integer values.", &[]);
                        }
                        // Safe integers round-trip exactly and both signs of zero map to 0.
                        (Type::Number, numbers.insert(n as i64, output))
                    }
                    J::String(s) => (Type::String, strings.insert(s.as_str(), output)),
                    _ => return lctx.fail("Branch labels must be numbers or strings.", &[]),
                };
                match &input_type {
                    None => input_type = Some(lt),
                    Some(t) => lctx.require_subtype(t, &lt)?,
                }
                if !unique {
                    return lctx.fail("Branch labels must be unique.", &[]);
                }
            }
            // The reference parser reports match output errors at the label index.
            let result = self.parse_at(&args[i + 1], i, out.clone())?;
            out.get_or_insert_with(|| result.ty.clone());
            outputs.push(result);
            i += 2;
        }
        let input = self.parse_at(&args[1], 1, Some(Type::Value))?;
        let otherwise = self.parse_at(&args[args.len() - 1], args.len() - 1, out.clone())?;
        let input_type = input_type?;
        if input.ty != Type::Value {
            self.child(1, None).require_subtype(&input_type, &input.ty)?;
        }
        Some(Expr {
            ty: out?,
            node: Node::Match {
                input: Box::new(input),
                cases: if input_type == Type::Number {
                    Cases::Numbers(numbers.sorted().into_iter().map(|(key, i)| (key as f64, i)).collect())
                } else {
                    Cases::Strings(strings.sorted().into_iter().map(|(key, i)| (key.into(), i)).collect())
                },
                outputs,
                otherwise: Box::new(otherwise),
            },
        })
    }
}
