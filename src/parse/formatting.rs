//! Parse label sections, images and locale-dependent expression options.

use super::{J, ParseCtx};
use crate::expr::{Expr, FormatSection, Node};
use crate::types::Type;
use crate::value::Value;
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;

impl ParseCtx<'_> {
    pub(super) fn parse_collator(&self, args: &[J]) -> Option<Expr> {
        if args.len() != 2 {
            return self.fail("Expected one argument.", &[]);
        }
        let J::Object(o) = &args[1] else { return self.fail("Collator options argument must be an object.", &[]) };
        let f = J::Bool(false);
        let case_sensitive = self.parse_at(o.get("case-sensitive").unwrap_or(&f), 1, Some(Type::Boolean))?;
        let diacritic_sensitive = self.parse_at(o.get("diacritic-sensitive").unwrap_or(&f), 1, Some(Type::Boolean))?;
        let locale = self.option_expr(o.get("locale"), Type::String)?.map(Box::new);
        // Keep a distinct node so constant folding of enclosing expressions
        // still follows the style-spec rule that a collator is not a literal.
        if let Node::Literal(Value::Bool(case_sensitive)) = &case_sensitive.node
            && let Node::Literal(Value::Bool(diacritic_sensitive)) = &diacritic_sensitive.node
            && locale.as_ref().is_none_or(|l| matches!(l.node, Node::Literal(_)))
        {
            let collator = crate::intl::Collator {
                case_sensitive: *case_sensitive,
                diacritic_sensitive: *diacritic_sensitive,
                locale: locale.as_ref().and_then(|l| match &l.node {
                    Node::Literal(v) => Some(v.to_js_string()),
                    _ => None,
                }),
            };
            return Some(Expr { ty: Type::Collator, node: Node::FixedCollator(Arc::new(collator)) });
        }
        Some(Expr {
            ty: Type::Collator,
            node: Node::Collator {
                case_sensitive: Box::new(case_sensitive),
                diacritic_sensitive: Box::new(diacritic_sensitive),
                locale,
            },
        })
    }

    pub(super) fn parse_number_format(&self, args: &[J]) -> Option<Expr> {
        if args.len() != 3 {
            return self.fail(
                format!(
                    "'number-format' expects two arguments (a number and an options object), but received {}.",
                    args.len() - 1
                ),
                &[],
            );
        }
        let number = self.parse_at(&args[1], 1, Some(Type::Number))?;
        let J::Object(o) = &args[2] else { return self.fail("NumberFormat options argument must be an object.", &[]) };
        let opt = |name: &str, ty| self.option_expr(o.get(name), ty).map(|expr| expr.map(Box::new));
        let locale = opt("locale", Type::String)?;
        let currency = opt("currency", Type::String)?;
        let unit = opt("unit", Type::String)?;
        if currency.is_some() && unit.is_some() {
            return self.fail("NumberFormat options `currency` and `unit` are mutually exclusive", &[]);
        }
        // A precision of zero is meaningful. Only missing or null options are absent.
        let precision = |name: &str| match o.get(name) {
            None | Some(J::Null) => Some(None),
            Some(value) => self.parse_at(value, 1, Some(Type::Number)).map(|e| Some(Box::new(e))),
        };
        let min = precision("min-fraction-digits")?;
        let max = precision("max-fraction-digits")?;
        Some(Expr {
            ty: Type::String,
            node: Node::NumberFormat {
                options_path: if !o.is_empty() {
                    self.child(2, None).argument_path().into_boxed_str()
                } else {
                    Box::default()
                },
                number: Box::new(number),
                locale,
                currency,
                unit,
                min,
                max,
            },
        })
    }

    // Formatting options use truthiness for presence. The reference parser
    // reports their diagnostics at index 1, even inside later text sections.
    fn option_expr(&self, option: Option<&J>, ty: Type) -> Option<Option<Expr>> {
        match option.filter(|value| crate::value::json_truthy(value)) {
            None => Some(None),
            Some(value) => self.parse_at(value, 1, Some(ty)).map(Some),
        }
    }

    pub(super) fn parse_format(&self, args: &[J]) -> Option<Expr> {
        match args.get(1) {
            None => return self.fail("Expected at least one argument.", &[]),
            Some(J::Object(_) | J::Null) => return self.fail("First argument must be an image or text section.", &[]),
            _ => {}
        }
        let mut parts = args[1..].iter().peekable();
        let mut sections = Vec::with_capacity(parts.len().div_ceil(2));
        while let Some(part) = parts.next() {
            let content = self.parse_at(part, 1, Some(Type::Value))?;
            if !matches!(content.ty, Type::String | Type::Value | Type::Null | Type::ResolvedImage) {
                return self.fail("Formatted text type must be 'string', 'value', 'image' or 'null'.", &[]);
            }
            let mut section =
                FormatSection { content, scale: None, font: None, text_color: None, vertical_align: None };
            if let Some(J::Object(style)) = parts.next_if(|arg| arg.is_object()) {
                section.scale = self.option_expr(style.get("font-scale"), Type::Number)?;
                section.font = self.option_expr(style.get("text-font"), Type::array(Type::String, None))?;
                section.text_color = self.option_expr(style.get("text-color"), Type::Color)?;
                let align = style.get("vertical-align");
                if let Some(J::String(value)) = align
                    && !value.is_empty()
                    && !matches!(value.as_str(), "bottom" | "center" | "top")
                {
                    return self.fail(
                        format!(
                            "'vertical-align' must be one of: 'bottom', 'center', 'top' but found '{value}' instead."
                        ),
                        &[],
                    );
                }
                section.vertical_align = self.option_expr(align, Type::String)?;
            }
            sections.push(section);
        }
        Some(Expr { ty: Type::Formatted, node: Node::Format(sections) })
    }

    pub(super) fn parse_image(&self, args: &[J]) -> Option<Expr> {
        if args.len() != 2 {
            return self
                .fail(format!("'image' expects one argument (the image name), but received {}.", args.len() - 1), &[]);
        }
        match self.parse_at(&args[1], 1, Some(Type::String)) {
            Some(name) => Some(Expr { ty: Type::ResolvedImage, node: Node::Image(Box::new(name)) }),
            None => self.fail("No image name provided.", &[]),
        }
    }
}
