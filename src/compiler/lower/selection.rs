use super::*;
use alloc::boxed::Box;
use alloc::vec::Vec;

impl Lowering<'_> {
    // A match tests the type of the first non-null value. A wrong type
    // selects "otherwise" rather than advancing to the next coalesce input.
    pub(in crate::compiler) fn match_input(&mut self, input: &Expr, cases: &Cases) -> Option<(NodeId, NodeId)> {
        let input = unwrapped(input)?;
        // Read a scalar as text for to-string. An assertion must still
        // fail on other types, even if a fallback arm exists.
        if input.ty == Type::String
            && let Node::Coercion { args, .. } | Node::Assertion { args, .. } = &input.node
            && let [arg] = args.as_slice()
        {
            if matches!(input.node, Node::Coercion { .. })
                && let Some(InputSource::Field(InputField::Property(key))) = get(arg)
            {
                return Some((
                    self.arena.lit(STR),
                    self.arena.data(self.inputs.transform(key, InputTransform::Stringify)?),
                ));
            }
            let (ty, x) = self.read(get(arg)?)?;
            return Some((
                self.arena.guard(self.arena.cmp(CmpOp::Eq, ty, self.arena.lit(STR)), self.arena.lit(STR)),
                x,
            ));
        }
        let Node::Coalesce(args) = &input.node else {
            return self.read(get(input)?);
        };
        let (last, rest) = args.split_last()?;
        if args.len() > 64 {
            return None;
        }
        let (mut ty, mut value) = if let Some(v) = literal(last) {
            let selected = match v {
                Value::Number(n) => cases.number(*n),
                Value::String(s) => cases.string(s),
                _ => None,
            };
            // A missing field and an unmatched default select the same arm.
            if selected.is_none()
                && let [first] = rest
            {
                return self.read(get(first)?);
            }
            let [t, x] = encode(v.into(), |s| self.inputs.string(s))?;
            (self.arena.lit(t), self.arena.lit(x))
        } else {
            self.read(get(last)?)?
        };
        for arg in rest.iter().rev() {
            let (t, x) = self.read(get(arg)?)?;
            let absent = self.arena.cmp(CmpOp::Le, t, self.arena.lit(NULL));
            ty = self.arena.branch(absent, ty, t);
            value = self.arena.branch(absent, value, x);
        }
        Some((ty, value))
    }

    pub(in crate::compiler) fn select_match(
        &mut self,
        (ty, value): (NodeId, NodeId),
        cases: &Cases,
        outputs: &[NodeId],
        fallback: NodeId,
    ) -> NodeId {
        let (labels, expected): (Vec<_>, _) = match cases {
            Cases::Numbers(c) => (c.iter().map(|&(n, j)| (n, j)).collect(), NUM),
            Cases::Strings(c) => (c.iter().map(|(s, j)| (self.inputs.string(s), *j)).collect(), STR),
        };
        // A single arm may have many labels and large subexpressions.
        // Branch once so neither output is expanded more than once.
        if let [yes] = outputs
            && (self.arena.constant(fallback).is_none() || self.arena.constant(*yes).is_none())
        {
            let mut found = self.arena.lit(0.);
            for (label, _) in labels {
                found = self.arena.branch(
                    self.arena.cmp(CmpOp::Eq, value, self.arena.lit(label)),
                    self.arena.lit(1.),
                    found,
                );
            }
            let test =
                self.arena.branch(self.arena.cmp(CmpOp::Eq, ty, self.arena.lit(expected)), found, self.arena.lit(0.));
            return self.arena.branch(test, *yes, fallback);
        }
        let mut r = fallback;
        for (x, j) in labels {
            r = self.arena.branch(self.arena.cmp(CmpOp::Eq, value, self.arena.lit(x)), outputs[j as usize], r);
        }
        self.arena.branch(self.arena.cmp(CmpOp::Eq, ty, self.arena.lit(expected)), r, fallback)
    }
    pub(super) fn selection(&mut self, e: &Expr, k: ResultKind) -> Option<NodeId> {
        Some(match &e.node {
            // Even a single unavailable image can turn into its requested name.
            Node::Coalesce(args) if k != Image && args.len() <= 64 => {
                let (last, first) = args.split_last()?;
                let mut r = self.lower(last, k)?;
                for a in first.iter().rev() {
                    let (ty, value) = self.read(get(a)?)?;
                    let is_null = self.arena.cmp(CmpOp::Le, ty, self.arena.lit(NULL));
                    r = self.arena.branch(
                        is_null,
                        r,
                        self.arena.guard(self.arena.cmp(CmpOp::Eq, ty, self.arena.lit(check_kind(k)?)), value),
                    );
                }
                r
            }
            Node::Case { branches, otherwise } => {
                let mut r = self.lower(otherwise, k)?;
                for (c, v) in branches.iter().rev() {
                    r = self.arena.branch(self.lower(c, Boolean)?, self.lower(v, k)?, r)
                }
                r
            }
            Node::Match { input, cases: cases @ Cases::Numbers(labels), outputs, otherwise } if labels.len() > 64 => {
                let fallback = self.encode_constant(k, literal(otherwise)?)?;
                let outputs = outputs
                    .iter()
                    .map(|output| self.encode_constant(k, literal(output)?))
                    .collect::<Option<Box<[_]>>>()?;
                let (ty, value) = self.match_input(input, cases)?;
                let table = NumberLookup { cases: labels.clone(), outputs, fallback };
                self.arena.branch(
                    self.arena.cmp(CmpOp::Eq, ty, self.arena.lit(NUM)),
                    self.arena.push(Op::Lookup(value, Arc::new(table))),
                    self.arena.lit(fallback),
                )
            }
            Node::Match { input, cases, outputs, otherwise, .. } if cases.len() <= 64 => {
                let (ty, value) = self.match_input(input, cases)?;
                let fallback = self.lower(otherwise, k)?;
                let outputs = outputs.iter().map(|v| self.lower(v, k)).collect::<Option<Vec<_>>>()?;
                self.select_match((ty, value), cases, &outputs, fallback)
            }
            _ => return None,
        })
    }
}
