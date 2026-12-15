// Preserve the original JSON numbers and object order.
import {readFileSync, readdirSync} from 'node:fs';
import {join} from 'node:path';

const root = process.argv[2];
const paths = readdirSync(root, {recursive: true, encoding: 'utf8'})
    .map(path => path.replaceAll('\\', '/'))
    .filter(path => path.endsWith('/test.json')).sort();
if (!paths.length) throw new Error('No expression tests found');
const entries = paths.map(path => {
    const source = readFileSync(join(root, path), 'utf8').trim();
    JSON.parse(source);
    return JSON.stringify(path.slice(0, -'/test.json'.length)) + ': ' + source;
});
console.log('{\n' + entries.join(',\n') + '\n}');
