// Usage: node scripts/filter-syntax.ts <style-spec package> <render tests directory>
import {readFileSync, readdirSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';

const [pkg, root] = process.argv.slice(2);
const {expression} = await import(pathToFileURL(resolve(pkg, 'dist/index.mjs')).href);
const version = JSON.parse(readFileSync(join(pkg, 'package.json'), 'utf8')).version;
const inputs = new Set<string>();
const add = (filter: unknown) => inputs.add(JSON.stringify(filter));

// Include invalid syntax as well as operands that can belong to either language.
const leaves = [
    true, false, null, 1, 'a', {}, [], [1], ['a'], [null],
    ['has'], ['has', 'a'], ['has', '$id'], ['has', '$type'], ['has', 'a', {}], ['has', 1], ['has', ['get', 'a']],
    ['!has', 'a'], ['!has'], ['in'], ['in', 'a'], ['in', 'a', 1], ['in', 'a', [1]], ['in', 1, [1]], ['in', ['get', 'a'], 'ab'],
    ['in', 'a', 'b', 'c'], ['!in', 'a', 1], ['!in', 'a'], ['none'], ['none', ['==', 'a', 1]],
    ['==', 'a', 1], ['==', 'a'], ['==', 'a', 1, 2], ['==', ['get', 'a'], 1], ['==', 'a', [1]], ['==', 1, 1], ['==', '$type', 'Point'],
    ['!=', 'a', 1], ['>', 'a', 1], ['>=', 'a', 1], ['<', 'a', 1], ['<=', 'a', 1], ['<', '$type', 'Point'],
    ['get', 'a'], ['!', ['has', 'a']], ['any'], ['all'], ['zoom'], [1, 2], [null, 1], [['get', 'a']], ['case', true, true, false],
];
leaves.forEach(add);
for (const op of ['any', 'all']) {
    for (const a of leaves) {
        add([op, a]);
        for (const b of leaves.slice(0, 40)) add([op, a, b]);
    }
    add([op, ['any', ['has', 'a']], ['==', 'a', 1]]);
    add([op, ['all', ['has', 'a'], true], ['==', ['get', 'a'], 1]]);
}

const files = readdirSync(root, {recursive: true, encoding: 'utf8'})
    .map(p => p.replaceAll('\\', '/')).filter(p => p.endsWith('/style.json')).sort();
if (!files.length) throw new Error('No render style fixtures found');
for (const file of files) {
    const style = JSON.parse(readFileSync(join(root, file), 'utf8'));
    for (const layer of style.layers ?? []) {
        if (Object.hasOwn(layer, 'filter')) add(layer.filter);
    }
}

// Group by the upstream decision. Each input remains individually diffable.
const groups = {expression: [] as string[], legacy: [] as string[]};
for (const input of inputs) {
    const key = expression.isExpressionFilter(JSON.parse(input)) ? 'expression' : 'legacy';
    groups[key].push(input);
}
console.log('{');
console.log('  "version": ' + JSON.stringify(version) + ',');
console.log('  "expression": [\n    ' + groups.expression.join(',\n    ') + '\n  ],');
console.log('  "legacy": [\n    ' + groups.legacy.join(',\n    ') + '\n  ]');
console.log('}');
