//! Locale support for `collator`, `resolved-locale` and `number-format`.
//!
//! The default comparison has German and Swedish tailoring. Enable
//! `intl-collator` for ICU4X locale data. Both configurations use US
//! grouping and decimal separators for number formatting.

mod collator;
mod number;

pub use collator::Collator;
pub use number::{NumberFormatOptions, format_number};
