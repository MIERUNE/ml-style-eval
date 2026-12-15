//! Locale support for `collator`, `resolved-locale` and `number-format`.
//!
//! Search comparisons have special rules for German umlauts and Swedish
//! letter order. `resolved-locale` recognizes English, German and Swedish
//! tags and falls back to `en-US`. Number formatting always uses US grouping
//! and decimal separators, regardless of the requested locale.

mod collator;
mod number;

pub use collator::Collator;
pub use number::{NumberFormatOptions, format_number};
