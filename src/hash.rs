//! FxHash for the short property names and integer IDs used by the evaluator.
//! Its fixed seed makes hashing deterministic and offers no collision protection.

use std::hash::{BuildHasherDefault, Hasher};

pub type HashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<FxHasher>>;
pub type HashSet<K> = std::collections::HashSet<K, BuildHasherDefault<FxHasher>>;
pub type IndexMap<K, V> = indexmap::IndexMap<K, V, BuildHasherDefault<FxHasher>>;

/// Keys for numeric equality only. Bit-exact caches must preserve signed zero.
pub(crate) fn number_key(n: f64) -> u64 {
    if n == 0.0 { 0 } else { n.to_bits() }
}

/// Hash a JSON value so that values equal by `serde_json`, or by stricter syntactic equality,
/// hash equally. Unlike `serde_json`'s own `Hash`, objects are combined without sorting their keys.
pub(crate) fn hash_json<H: Hasher>(value: &serde_json::Value, state: &mut H) {
    use serde_json::Value as J;
    match value {
        J::Null => state.write_u8(0),
        J::Bool(b) => state.write_u8(1 + u8::from(*b)),
        // Integers and floats are never equal in serde_json, and 0 equals -0.
        J::Number(n) => match (n.as_u64(), n.as_i64()) {
            _ if n.is_f64() => state.write_u64(number_key(n.as_f64().unwrap_or_default()) ^ 3),
            (Some(u), _) => state.write_u64(u),
            (None, Some(i)) => state.write_u64(i as u64 ^ 4),
            (None, None) => state.write_u8(5),
        },
        J::String(s) => {
            state.write(s.as_bytes());
            state.write_u8(0xff);
        }
        J::Array(items) => {
            state.write_usize(items.len());
            for item in items {
                hash_json(item, state);
            }
        }
        // Object equality ignores the order of keys, so sum independent entry hashes.
        J::Object(map) => {
            let sum = map.iter().fold(0u64, |sum, (key, value)| {
                let mut entry = FxHasher::default();
                entry.write(key.as_bytes());
                entry.write_u8(0xff);
                hash_json(value, &mut entry);
                sum.wrapping_add(entry.finish())
            });
            state.write_usize(map.len() ^ 6);
            state.write_u64(sum);
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);

impl Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        // Consume 64-bit words, then at most one 32-bit word and three bytes.
        let (words, tail) = bytes.as_chunks::<8>();
        for &word in words {
            self.write_u64(u64::from_le_bytes(word));
        }
        let (halves, tail) = tail.as_chunks::<4>();
        for &half in halves {
            self.write_u32(u32::from_le_bytes(half));
        }
        for &byte in tail {
            self.write_u8(byte);
        }
    }

    #[inline]
    fn write_u64(&mut self, word: u64) {
        const MULTIPLIER: u64 = 0x517c_c1b7_2722_0a95;
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(MULTIPLIER);
    }

    #[inline]
    fn write_u8(&mut self, byte: u8) {
        self.write_u64(u64::from(byte));
    }

    #[inline]
    fn write_u32(&mut self, word: u32) {
        self.write_u64(u64::from(word));
    }

    #[inline]
    fn write_usize(&mut self, word: usize) {
        self.write_u64(word as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::{FxHasher, hash_json};
    use serde_json::json;
    use std::hash::Hasher;

    fn hash(value: &serde_json::Value) -> u64 {
        let mut state = FxHasher::default();
        hash_json(value, &mut state);
        state.finish()
    }

    #[test]
    fn json_values_equal_by_serde_hash_equally() {
        let a: serde_json::Value = serde_json::from_str(r#"{"a": 0.0, "b": [1, "x"]}"#).unwrap();
        let b: serde_json::Value = serde_json::from_str(r#"{"b": [1, "x"], "a": -0.0}"#).unwrap();
        assert_eq!(a, b);
        assert_eq!(hash(&a), hash(&b));
        // Integers and floats differ in serde_json and may hash apart.
        assert_ne!(json!(1), json!(1.0));
    }

    #[test]
    fn json_hash_reads_the_whole_value() {
        let long = |last: u32| json!((0..200).map(|i| if i == 199 { last } else { i }).collect::<Vec<_>>());
        assert_ne!(hash(&long(1)), hash(&long(2)));
        assert_ne!(hash(&json!({"a": 1, "b": 2})), hash(&json!({"a": 2, "b": 1})));
    }
}
