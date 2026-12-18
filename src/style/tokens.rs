use crate::{Properties, PropertyRef};
use alloc::borrow::ToOwned;
use alloc::string::String;

// A new opening brace restarts the match, so "{{name}}" has just the key "name".
pub(crate) fn token_ranges(s: &str) -> impl Iterator<Item = core::ops::Range<usize>> {
    let mut start = None;
    // ASCII braces always fall on UTF-8 boundaries.
    s.bytes().enumerate().filter_map(move |(i, byte)| {
        match byte {
            b'{' => start = Some(i + 1),
            b'}' => {
                let begin = start.take()?;
                return (begin < i).then_some(begin..i);
            }
            _ => {}
        }
        None
    })
}

/// Expand brace placeholders using property text. Missing properties contribute an empty string, explicit nulls contribute `"null"`.
pub fn resolve_tokens(props: &Properties, s: &str) -> String {
    let mut keys = token_ranges(s);
    let Some(first) = keys.next() else { return s.to_owned() };
    if first.start == 1 && first.end + 1 == s.len() {
        return match props.get(&s[first]) {
            None => String::new(),
            Some(PropertyRef::Null) => "null".into(),
            Some(value) => value.to_js_string(),
        };
    }
    let mut out = String::with_capacity(s.len());
    let mut offset = 0;
    for key in core::iter::once(first).chain(keys) {
        out.push_str(&s[offset..key.start - 1]);
        offset = key.end + 1;
        match props.get(&s[key]) {
            None => {}
            Some(PropertyRef::Null) => out.push_str("null"),
            Some(v) => v.try_append_text(&mut out, usize::MAX).expect("unbounded text"),
        }
    }
    out.push_str(&s[offset..]);
    out
}
