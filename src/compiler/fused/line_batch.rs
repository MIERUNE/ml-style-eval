//! Reuse successful six-output evaluations during a single tile scan.
use super::{LineProgram, LineResults, LineValues};
use crate::{EvalCtx, Properties, TagTable, compiler::tile_inputs, hash::HashMap};
use std::sync::{Arc, Weak};

// Keep the key short and the scratch space bounded on high-cardinality tiles.
type Key = [u32; 6];
const MISSING: u32 = u32::MAX;
const MAX_RESULTS: usize = 64;

/// A fixed-zoom scan of a line program. Each scan owns its cache. Changing
/// MVT dictionaries invalidates the entries without retaining any features.
pub struct LineBatch<'a> {
    program: &'a LineProgram,
    dictionary: tile_inputs::BoundDictionary,
    zoom: f64,
    table: Weak<TagTable>,
    slots: Vec<u8>,
    results: HashMap<Key, LineResults>,
}

impl LineProgram {
    /// Start a new scan. Reuse the returned batch across features of one
    /// source layer. For short scans, using [`Self::evaluate`] directly can be cheaper.
    pub fn batch(&self, zoom: f64) -> LineBatch<'_> {
        LineBatch {
            program: self,
            dictionary: Default::default(),
            zoom,
            table: Weak::new(),
            slots: Vec::new(),
            results: HashMap::default(),
        }
    }
}

impl<'a> LineBatch<'a> {
    /// Equivalent to [`LineProgram::evaluate`] at the batch zoom. Only successful
    /// results with a small set of MVT property inputs are memoized.
    /// Other zooms bypass the batch cache and use the program's zoom guard.
    pub fn evaluate(&mut self, ctx: &EvalCtx) -> Option<LineValues<'a>> {
        let feature = ctx.feature?;
        if ctx.globals.zoom.to_bits() != self.zoom.to_bits() {
            return self.program.evaluate(ctx);
        }
        let Some(key) = self.key(&feature.properties) else {
            return self.program.values(self.program.run(feature, self.zoom, Some(&mut self.dictionary))?);
        };
        if let Some(&values) = self.results.get(&key) {
            return self.program.values(values);
        }
        let values = self.program.run(feature, self.zoom, Some(&mut self.dictionary))?;
        if self.results.len() < MAX_RESULTS {
            self.results.insert(key, values);
        }
        self.program.values(values)
    }

    fn key(&mut self, props: &Properties) -> Option<Key> {
        let Properties::Tags(table, start, end) = props else { return None };
        let schema = &self.program.inputs;
        // Line programs cannot read unbound globals. Zoom is fixed for the
        // batch, but two features with identical tags can have different types.
        if !schema.properties || schema.geometry_slot.is_some() || schema.fields.len() > 6 {
            return None;
        }
        if self.table.as_ptr() != Arc::as_ptr(table) {
            if table.keys.len() > tile_inputs::MAX_KEYS || table.values.len() > MISSING as usize {
                return None;
            }
            self.table = Arc::downgrade(table);
            self.results.clear();
            tile_inputs::property_slots(schema, table, &mut self.slots);
        }
        let mut key = [MISSING; 6];
        for &[k, v] in table.pairs(*start, *end)? {
            let Some(&slot) = self.slots.get(k as usize) else { continue };
            let Some(dst) = key.get_mut(slot as usize) else { continue };
            if *dst != MISSING || v as usize >= table.values.len() {
                // Leave duplicate and malformed tags to the normal evaluator.
                return None;
            }
            *dst = v;
        }
        Some(key)
    }
}
