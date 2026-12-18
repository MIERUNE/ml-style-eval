// Extract declaration constraints separately so evaluation alone needs no extra tables.
import {readFileSync} from 'node:fs';
const reference = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const rules: Record<string, unknown> = {};
for (const section of Object.keys(reference).sort()) {
    if (!/^(paint|layout)_/.test(section)) continue;
    const entries = Object.entries(reference[section] as Record<string, Record<string, unknown>>)
        .filter(([, p]) => p.minimum !== undefined || p.maximum !== undefined || p.requires !== undefined || p.transition === true || p['property-type'] === 'constant')
        .map(([key, p]) => {
            const {minimum, maximum, requires, transition} = p;
            const constant = p['property-type'] === 'constant' || undefined;
            return [key, {minimum, maximum, requires, transition, constant}];
        });
    if (entries.length) rules[section] = Object.fromEntries(entries);
}
// Resource shapes, type-specific checks and required fields live in validation.rs.
for (const section of Object.keys(reference).sort()) {
    if (!['$root', 'transition'].includes(section) && !section.startsWith('source_')) continue;
    const fields: Record<string, unknown> = {};
    for (const [key, rule] of Object.entries(reference[section] as Record<string, any>)) {
        const {type, value, minimum, maximum, length, values} = rule;
        if (section === '$root' && ['version', 'layers', 'sources', 'metadata', 'light', 'sky', 'terrain',
            'projection', 'sprite', 'font-faces', 'transition', 'state'].includes(key)) continue;
        if (section.startsWith('source_') && ['type', 'url', 'urls', 'tiles', 'coordinates', 'data',
            'minzoom', 'maxzoom', 'filter', '*', 'clusterProperties'].includes(key)) continue;
        if (!['number', 'string', 'boolean', 'array', 'enum', 'promoteId'].includes(type) ||
            (type === 'array' && value !== 'number')) throw Error(`Unsupported ${section}.${key}`);
        fields[key] = {type, minimum, maximum, length, values: values && Object.keys(values)};
    }
    rules[section] = fields;
}
console.log(JSON.stringify(rules));
