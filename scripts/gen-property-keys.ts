// Build the Rust property registry and lookup tables from the MapLibre style reference.
// node scripts/gen-property-keys.ts reference/v8.json > src/keys.rs
import {readFileSync} from 'node:fs';

interface Property {
    type: string;
    value?: string;
    length?: number;
    default?: unknown;
    values?: string[];
    'property-type'?: string;
    required?: boolean;
    tokens?: boolean;
    minimum?: number;
    maximum?: number;
    transition?: boolean;
    expression?: {parameters?: string[]; interpolated?: boolean};
}
type Reference = Record<string, Record<string, Property & {values?: string[] | Record<string, unknown>}>>;
// Preserve existing slot indices and require a deliberate decision about new layer kinds.
const layerTypes = ['background', 'fill', 'line', 'circle', 'raster', 'symbol', 'hillshade', 'color-relief', 'heatmap', 'fill-extrusion'];
const reference: Reference = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const declared = Object.keys(reference.layer.type.values!);
for (const type of declared) {
    if (!layerTypes.includes(type)) throw Error(`Unhandled layer type: ${type}`);
}
for (const section of Object.keys(reference)) {
    const match = /^(?:layout|paint)_(.+)$/.exec(section);
    if (match && !declared.includes(match[1])) throw Error(`Unexpected section: ${section}`);
}
if (layerTypes.length > 16) throw Error('Layer masks no longer fit in u16');
const spec: Record<string, Record<string, Property>> = {};
for (const layer of layerTypes) {
    if (!declared.includes(layer)) throw Error(`Missing layer type: ${layer}`);
    for (const kind of ['layout', 'paint']) {
        const section = `${kind}_${layer}`;
        spec[section] = Object.fromEntries(
            Object.entries(reference[section]).map(([name, p]) => [
                name,
                {...p, values: p.values && (Array.isArray(p.values) ? p.values : Object.keys(p.values))},
            ]),
        );
    }
}
const types = Object.keys(spec).filter(k => k.startsWith('paint_')).map(k => k.slice('paint_'.length));
const camel = (name: string) => name.split(/[-_]/).map(w => w[0].toUpperCase() + w.slice(1)).join('');

const out: string[] = [
    '// Regenerate this module with scripts/gen-property-keys.ts and reference/v8.json.',
    '',
    '//! Layer and property identifiers, slot assignments, and metadata for the bundled style reference.',
    '',
    'use crate::spec::{DefaultValue, Spec, Values};',
    'use crate::style::Key;',
    'use alloc::string::String;',
    'use alloc::string::ToString;',
    '',
    '/// Kind of layer declared by the style.',
    '#[non_exhaustive]',
    '#[derive(Debug, Clone, PartialEq, Eq, Hash)]',
    'pub enum LayerType {',
    ...types.flatMap(t => [`    /// \`${t}\``, `    ${camel(t)},`]),
    '    /// Preserve the source name of a layer kind outside the bundled reference.',
    '    Unsupported(String),',
    '}',
    '',
    'impl LayerType {',
    '    /// Parse a layer type, preserving unknown names in `Unsupported`.',
    '    pub fn parse(ty: &str) -> LayerType {',
    '        match ty {',
    ...types.map(t => `            "${t}" => LayerType::${camel(t)},`),
    '            _ => LayerType::Unsupported(ty.to_string()),',
    '        }',
    '    }',
    '',
    '    /// The string accepted in a layer declaration.',
    '    pub fn name(&self) -> &str {',
    '        match self {',
    ...types.map(t => `            LayerType::${camel(t)} => "${t}",`),
    '            LayerType::Unsupported(ty) => ty,',
    '        }',
    '    }',
    '',
    '    /// Row in the layout and paint slot tables, if present.',
    '    pub(crate) fn index(&self) -> Option<usize> {',
    '        match self {',
    ...types.map((t, i) => `            LayerType::${camel(t)} => Some(${i}),`),
    '            LayerType::Unsupported(_) => None,',
    '        }',
    '    }',
    '}',
];

for (const suffix of ['layer-opacity', 'layer-blend']) {
    out.push('', 'impl LayerType {',
        `    /// The built-in \`<type>-${suffix}\` property, when available.`,
        `    pub fn ${suffix.replaceAll('-', '_')}_key(&self) -> Option<Paint> {`,
        '        match self {',
        ...types.filter(t => spec[`paint_${t}`][`${t}-${suffix}`]).map(t =>
            `            Self::${camel(t)} => Some(Paint::${camel(t + '-' + suffix)}),`),
        '            _ => None,', '        }', '    }', '}');
}

// Share semantic types only where the declarations agree, including array element enums.
const enums = new Map<string, string[]>();
function enumName(name: string) {
    if (name.endsWith('-layer-blend')) return 'LayerBlend';
    if (name.endsWith('-translate-anchor')) return 'TranslateAnchor';
    if (['text-anchor', 'icon-anchor', 'text-variable-anchor'].includes(name)) return 'Anchor';
    if (['text-overlap', 'icon-overlap'].includes(name)) return 'Overlap';
    return camel(name);
}
for (const props of Object.values(spec)) {
    for (const [name, p] of Object.entries(props)) {
        if (!p.values) continue;
        const key = enumName(name);
        const prior = enums.get(key);
        if (prior && JSON.stringify(prior) !== JSON.stringify(p.values)) throw Error(`Inconsistent ${key}`);
        enums.set(key, p.values);
    }
}
out.push('', '/// Enumerated property values, including element types of arrays.', 'pub mod values {');
for (const [name, values] of enums) {
    out.push('    property_enum! {', `        ${name} {`,
        ...values.map(v => `            ${camel(v)} => "${v}",`),
        '        }', '    }');
}
out.push('}');

// Definitions follow the key slots. A hole in a shared slot has no declaration.
const definitions = new Map<string, number>();
const defaults = new Map<string, number>();
function intern(table: Map<string, number>, value: string) {
    if (!table.has(value)) table.set(value, table.size);
    return table.get(value)!;
}

// Share exactly the fields represented by Spec. Upstream metadata can differ
// even when the evaluator receives the same declaration.
function definition(p: Property): string {
    const d = p.default === undefined ? 'Json(None)' : `Builtin(${intern(defaults, JSON.stringify(p.default))})`;
    const driven = ['data-driven', 'cross-faded-data-driven'].includes(p['property-type'] ?? '');
    return ['    Spec {',
        `        ty: "${p.type}", item: "${p.value ?? ''}", length: ${p.length === undefined ? 'None' : `Some(${p.length})`}, default: DefaultValue::${d},`,
        `        values: Values::Static(&${JSON.stringify(p.values ?? [])}),`,
        `        data_driven: ${driven}, zoom: ${!!p.expression?.parameters?.includes('zoom')}, interpolated: ${!!p.expression?.interpolated},`,
        '    },'].join('\n');
}

// Place the largest buckets first. XOR moves a whole bucket without changing
// the order of the enum or the property slots. The generator fails on collisions.
function nameLookup(keys: string[]) {
    const size = 2 ** Math.ceil(Math.log2(keys.length));
    if (keys.length > 255) throw Error('Property indices must fit below the u8 sentinel');
    const buckets = Array.from({length: 32}, (_, id) => ({id, entries: new Map<number, number>()}));
    const lengths = keys.map(key => Buffer.byteLength(key));
    if (Math.min(...lengths) < 2) throw Error('Property names need at least two bytes');
    keys.forEach((key, index) => {
        const b = Buffer.from(key);
        const n = b.length;
        // Sample the middle too: line-miter-limit and line-round-limit share both ends.
        const sample = b[0] | b[n >> 1] << 8 | b[n - 2] << 16 | b[n - 1] << 24;
        const hash = Math.imul(sample ^ Math.imul(n, 0x9e3779b9), 0x9e3779b1);
        const bucket = buckets[hash >>> 27].entries;
        const slot = (hash >>> 16) & (size - 1);
        if (bucket.has(slot)) throw Error(`Property hash collision: ${keys[bucket.get(slot)!]} and ${key}`);
        bucket.set(slot, index);
    });
    const displacement = new Array<number>(buckets.length);
    const indices = new Array<number>(size).fill(255);
    for (const {id, entries} of buckets.sort((a, b) => b.entries.size - a.entries.size)) {
        const slots = [...entries.keys()];
        let d = 0;
        while (d < size && slots.some(slot => indices[slot ^ d] !== 255)) d++;
        if (d === size) throw Error(`Cannot place property hash bucket ${id}`);
        displacement[id] = d;
        for (const [slot, index] of entries) indices[slot ^ d] = index;
    }
    const table = (name: string, values: number[]) => [
        '        #[rustfmt::skip]',
        `        const ${name}: [u8; ${values.length}] = [`,
        ...Array.from({length: Math.ceil(values.length / 16)}, (_, i) =>
            `            ${values.slice(16 * i, 16 * (i + 1)).join(', ')},`),
        '        ];',
    ];
    return [
        ...table('DISPLACEMENT', displacement),
        ...table('INDICES', indices),
        '        let b = name.as_bytes();',
        '        let n = b.len();',
        `        if !(${Math.min(...lengths)}..=${Math.max(...lengths)}).contains(&n) {`,
        '            return None;',
        '        }',
        '        let sample = u32::from_le_bytes([b[0], b[n / 2], b[n - 2], b[n - 1]]);',
        '        let hash = (sample ^ (n as u32).wrapping_mul(0x9e37_79b9)).wrapping_mul(0x9e37_79b1);',
        `        let slot = ((hash >> 16) as u8 & ${size - 1}) ^ DISPLACEMENT[(hash >> 27) as usize];`,
        '        // Unregistered names can land on an occupied slot.',
        '        let key = *Self::ALL.get(INDICES[slot as usize] as usize)?;',
        '        (key.name() == name).then_some(key)',
    ];
}

function keyEnum(kind: string, keys: string[]) {
    const Kind = camel(kind);
    out.push(
        '',
        `/// Typed identifier for a bundled ${kind} property.`,
        '#[non_exhaustive]',
        '#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]',
        `pub enum ${Kind} {`,
        ...keys.flatMap(n => [`    /// \`${n}\``, `    ${camel(n)},`]),
        '}',
        '',
        `impl ${Kind} {`,
        '    /// Property identifiers indexed by their enum discriminant.',
        '    #[rustfmt::skip]',
        `    pub const ALL: [${Kind}; ${keys.length}] = [`,
        ...keys.map(n => `        ${Kind}::${camel(n)},`),
        '    ];',
        '}',
    );
}

for (const kind of ['layout', 'paint']) {
    const Kind = camel(kind);
    const lists = types.map(t => Object.keys(spec[`${kind}_${t}`] ?? {}));
    const owners = new Map<string, number[]>();
    lists.forEach((names, i) => names.forEach(n => owners.set(n, [...(owners.get(n) ?? []), i])));
    // Reserve the same location in each layer for a property shared across layer kinds.
    const shared = [...owners.keys()].filter(n => owners.get(n)!.length > 1);
    const keys = [...shared, ...[...owners.keys()].filter(n => !shared.includes(n))];
    const slots = lists.map(names => [...shared.map(n => (names.includes(n) ? n : null)), ...names.filter(n => !shared.includes(n))]);
    const slotOf = (n: string) => slots[owners.get(n)![0]].indexOf(n);
    const variant = (n: string) => `${Kind}::${camel(n)}`;
    const tokenKeys = keys.filter(name => {
        const flags = owners.get(name)!.map(i => spec[`${kind}_${types[i]}`][name].tokens === true);
        if (flags.some(flag => flag !== flags[0])) throw Error(`Inconsistent token support for ${name}`);
        return flags[0];
    });
    const prefix = kind.toUpperCase();
    keyEnum(kind, keys);
    out.push(
        '',
        '/// JSON names indexed by discriminant.',
        `const ${prefix}_NAMES: [&str; ${keys.length}] = [`,
        ...keys.map(n => `    "${n}",`),
        '];',
        '',
        `/// Map each layer kind's ${kind} slots back to property identifiers.`,
        '#[rustfmt::skip]',
        `const ${kind.toUpperCase()}_SLOTS: [&[Option<${Kind}>]; ${types.length}] = [`,
        ...slots.flatMap((list, i) => [
            `    // ${types[i]}`,
            '    &[',
            ...list.map(n => `        ${n === null ? 'None' : `Some(${variant(n)})`},`),
            '    ],',
        ]),
        '];',
        '',
        `impl Key for ${Kind} {`,
        '    fn name(self) -> &\'static str {',
        `        ${kind.toUpperCase()}_NAMES[self as usize]`,
        '    }',
        '',
        `    fn from_name(name: &str) -> Option<${Kind}> {`,
        ...nameLookup(keys),
        '    }',
        '}',
        '',
        `impl crate::style::properties::Storage for ${Kind} {`,
        '    fn slot(self) -> usize {',
        '        match self {',
        ...keys.map(n => `            ${variant(n)} => ${slotOf(n)},`),
        '        }',
        '    }',
        '',
        '    fn supports_tokens(self) -> bool {',
        tokenKeys.length ? `        matches!(self, ${tokenKeys.map(variant).join(' | ')})` : '        false',
        '    }',
        '',
        '    fn types(self) -> u16 {',
        '        match self {',
        ...keys.map(n => `            ${variant(n)} => 0b${owners.get(n)!.reduce((bits, i) => bits | (1 << i), 0).toString(2).padStart(types.length, '0')},`),
        '        }',
        '    }',
        '',
        `    fn slots(ty: usize) -> &'static [Option<${Kind}>] {`,
        `        ${kind.toUpperCase()}_SLOTS[ty]`,
        '    }',
        '}',
    );
    out.push('', '#[rustfmt::skip]', `impl crate::style::Builtin for ${Kind} {`,
        `    const KIND: &'static str = "${kind}";`,
        "    const IDS: &'static [&'static [u8]] = &[");
    slots.forEach((names, i) => {
        const props = spec[`${kind}_${types[i]}`];
        const ids = names.map(n => n === null ? 'u8::MAX' : intern(definitions, definition(props[n])));
        out.push(`        &[${ids.join(', ')}], // ${types[i]}`);
    });
    out.push('    ];', '}');
}
const limit = (n?: number) => n === undefined ? 'None' : `Some(${n}_f64)`;
for (const section of ['light', 'sky', 'terrain', 'projection']) {
    if (reference.$root[section].type !== section) throw Error(`Missing root declaration: ${section}`);
    const kind = camel(section);
    keyEnum(section, Object.keys(reference[section]));
    out.push('', `impl crate::style::root::Section for ${kind} {`,
        `    const NAME: &'static str = "${section}";`,
        `    const FIELDS: &'static [crate::style::root::Field] = ${section.toUpperCase()};`,
        '    fn slot(self) -> usize {',
        '        self as usize',
        '    }',
        '}', '',
        `impl crate::style::RootKey for ${kind} {`,
        '    fn from_name(name: &str) -> Option<Self> {',
        `        ${section.toUpperCase()}.iter().position(|field| field.name == name).map(|i| Self::ALL[i])`,
        '    }',
        '}', '',
        `impl<'a> crate::style::PropertyName<'a, ${kind}> for ${kind} {`,
        `    fn resolve(self) -> Result<${kind}, &'a str> {`,
        '        Ok(self)',
        '    }',
        '}');
    out.push('', '#[rustfmt::skip]', `pub(crate) static ${section.toUpperCase()}: &[crate::style::root::Field] = &[`);
    for (const [name, p] of Object.entries(reference[section])) {
        if (!['string', 'number', 'enum', 'color', 'projectionDefinition', 'array'].includes(p.type)
            || (p.type === 'array' && p.value !== 'number')
            || (p.expression && p.expression.parameters?.join(',') !== 'zoom')) {
            throw Error(`Unsupported root declaration: ${section}.${name}`);
        }
        const id = intern(definitions, definition({...p, values: p.values && Object.keys(p.values)}));
        out.push('    crate::style::root::Field {',
            `        name: "${name}", spec: &SPECS[${id}], required: ${!!p.required}, transition: ${!!p.transition},`,
            `        min: ${limit(p.minimum)}, max: ${limit(p.maximum)},`,
            '    },');
    }
    out.push('];');
}
if (definitions.size > 255) throw Error('Too many definitions for u8 indices');
out.push('', '#[rustfmt::skip]', `pub(crate) static SPECS: [Spec<'static>; ${definitions.size}] = [`);
out.push(...definitions.keys());
out.push('];', '', '#[rustfmt::skip]',
    `pub(crate) static DEFAULTS: crate::sync::LazyLock<[serde_json::Value; ${defaults.size}]> = crate::sync::LazyLock::new(|| [`,
    ...[...defaults.keys()].map(d => `    serde_json::json!(${d}),`), ']);');
process.stdout.write(`${out.join('\n')}\n`);
