// Run a Rust benchmark in Node. Cargo supplies the exact artifact path.
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {wasmEnv} from '../scripts/wasm-build.ts';

const mode = process.argv[2] === '--simd' ? '+simd128' : '-simd128';
const [flag, ...paths] = process.argv.slice(mode === '+simd128' ? 3 : 2);
const bench = ['--plans', '--styles', '--color', '--zoom', '--global_state', '--line_paint'].includes(flag) ? flag.slice(2) : 'evaluate';
const compare = flag === '--compare';
const usesStyles = bench === 'styles' || bench === 'plans';
const mvt = usesStyles && paths[0] === '--mvt' ? paths.splice(0, 4) : undefined;
if (usesStyles !== (paths.length > 0) || (flag !== undefined && bench === 'evaluate' && !compare)) {
    throw new Error('Usage: node benches/wasm.ts [--simd] [--compare | --color | --zoom | --global_state | --line_paint | (--styles | --plans) [--mvt ZOOM SOURCE TILE] FILE...]');
}
const zoom = mvt ? Number(mvt[1]) : 0;
const source = Buffer.from(mvt?.[2] ?? '');
if (mvt && (!Number.isFinite(zoom) || zoom < 0 || !source.length)) throw new Error('Invalid MVT zoom or source');
const tile = mvt ? readFileSync(mvt[3]) : Buffer.alloc(0);
const args = ['build', '--locked', '--release', '--target', 'wasm32-unknown-unknown', '--bench', bench, '--message-format=json'];
if (bench === 'line_paint' || bench === 'styles') args.push('--features', 'renderer');
if (compare) args.push('--features', 'internal-testing');
const output = execFileSync('cargo', args, {
    cwd: new URL('../', import.meta.url),
    env: wasmEnv(mode),
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
});
let path: string | undefined;
for (const line of output.trim().split('\n')) {
    const event = JSON.parse(line);
    if (event.reason === 'compiler-message') process.stderr.write(event.message.rendered);
    if (event.reason === 'compiler-artifact' && event.target.name === bench && event.target.kind.includes('bench')) {
        path = event.executable;
    }
}
if (!path) throw new Error('Cargo did not report the benchmark');
const binary = readFileSync(path);
console.log(`${bench}.wasm (${mode}): ${binary.length} bytes`);
const module = new WebAssembly.Module(binary);
const decoder = new TextDecoder();
for (const file of paths.length ? paths : [undefined]) {
    const style = file === undefined ? undefined : readFileSync(file);
    const input = style && mvt ? Buffer.concat([style, tile, source]) : style;
    if (file !== undefined) console.log(file);
    const instance = new WebAssembly.Instance(module, {
        bench: {
            now: () => performance.now(),
            read_style(ptr: number, length: number) {
                if (!input || length !== input.length) throw new Error('Unexpected style length');
                const memory = instance.exports.memory as WebAssembly.Memory;
                new Uint8Array(memory.buffer, ptr, length).set(input);
            },
            print_line(ptr: number, length: number) {
                const memory = instance.exports.memory as WebAssembly.Memory;
                console.log(decoder.decode(new Uint8Array(memory.buffer, ptr, length)));
            },
        },
    });
    (instance.exports.run_benchmarks as (...args: number[]) => void)(style?.length ?? 0, tile.length, source.length, zoom);
    if (input) {
        const memory = instance.exports.memory as WebAssembly.Memory;
        console.log('  WASM linear memory: ' + memory.buffer.byteLength / 65536 + ' pages');
    }
}
