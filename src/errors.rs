//! Keep the individual diagnostics accessible when propagating a failure with `?`.
use crate::{ParseError, RuntimeError, style::Diagnostic};
use alloc::vec::Vec;
use core::{fmt, ops::Deref};

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_message(f, &self.path, &self.message)
    }
}
impl core::error::Error for ParseError {}
impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_message(f, &self.path, &self.message)
    }
}
impl core::error::Error for RuntimeError {}
impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_message(f, &self.path, &self.message)
    }
}
fn write_message(f: &mut fmt::Formatter<'_>, path: &str, message: &str) -> fmt::Result {
    if !path.is_empty() {
        write!(f, "{path}: ")?;
    }
    f.write_str(message)
}

/// All diagnostics for a failed compile or validation, in reporting order.
#[derive(Debug, Clone, PartialEq)]
pub struct Errors<T>(Vec<T>);

impl<T> From<Vec<T>> for Errors<T> {
    fn from(items: Vec<T>) -> Self {
        Self(items)
    }
}
impl<T> From<Errors<T>> for Vec<T> {
    fn from(errors: Errors<T>) -> Self {
        errors.0
    }
}
impl<T> Deref for Errors<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}
impl<T> IntoIterator for Errors<T> {
    type Item = T;
    type IntoIter = alloc::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}
impl<'a, T> IntoIterator for &'a Errors<T> {
    type Item = &'a T;
    type IntoIter = core::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<T: fmt::Display> fmt::Display for Errors<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, issue) in self.iter().enumerate() {
            if i != 0 {
                writeln!(f)?;
            }
            issue.fmt(f)?;
        }
        Ok(())
    }
}
impl<T: fmt::Debug + fmt::Display> core::error::Error for Errors<T> {}

/// Expression compilation failures.
pub type ParseErrors = Errors<ParseError>;
