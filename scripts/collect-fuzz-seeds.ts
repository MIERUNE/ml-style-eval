// Read committed fixtures directly so local edits and the checked-out branch don't affect the corpus.
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';

const fixtures = JSON.parse(readFileSync('tests/expressions.json', 'utf8'));
const existing = new Set(Object.values<{expression: unknown}>(fixtures).map(f => JSON.stringify(f.expression)));
const seeds = new Set<string>();
function add(value: unknown) {
    const input = JSON.stringify(value);
    if (!existing.has(input) && Buffer.byteLength(input) <= 4096) seeds.add(input);
}

function collect(cwd: string, revision: string) {
    const git = (...args: string[]) => execFileSync('git', args, {cwd, encoding: 'utf8'});
    const paths = git('ls-tree', '-r', '--name-only', revision, 'test/integration')
        .split('\n').filter(path => /\/(render|query)\/tests\/.*\/style\.json$/.test(path));
    if (!paths.length) throw Error('No integration styles at ' + revision);
    const batch = execFileSync('git', ['cat-file', '--batch'], {
        cwd, input: paths.map(path => revision + ':' + path + '\n').join(''), maxBuffer: 64 << 20,
    });
    let offset = 0;
    for (const path of paths) {
        const start = batch.indexOf(10, offset) + 1;
        const header = batch.toString('ascii', offset, start - 1);
        const match = / blob (\d+)$/.exec(header);
        if (!match) throw Error('Missing blob for ' + path);
        const end = start + Number(match[1]);
        const style = JSON.parse(batch.toString('utf8', start, end));
        offset = end + 1;
        for (const layer of style.layers ?? []) {
            if (layer.filter != null) add(layer.filter);
            for (const value of [...Object.values(layer.layout ?? {}), ...Object.values(layer.paint ?? {})]) {
                if (Array.isArray(value) && typeof value[0] === 'string') add(value);
                if (value && typeof value === 'object' && 'stops' in value) add(value);
            }
        }
    }
    console.error(revision, paths.length, 'styles');
}

if (process.argv.length !== 4) throw Error('Expected Style Spec and GL JS repository paths');
collect(process.argv[2], 'f8fea9feae04037ae517ef183fad3a6b84a3f424');
collect(process.argv[3], '638b3f9ecab4b743fd4d086d3bfd19bce7b7b032'); // GL JS v6.15.0
console.log('[\n' + [...seeds].sort().join(',\n') + '\n]');
