// Usage: node scripts/named-colors.mjs <built Style Spec package>
import {readFileSync} from 'node:fs';
import {resolve} from 'node:path';
import {pathToFileURL} from 'node:url';

const pkg = resolve(process.argv[2]);
const {version} = JSON.parse(readFileSync(resolve(pkg, 'package.json'), 'utf8'));
const parser = resolve(pkg, 'dist/expression/types/parse_css_color.mjs');
const {parseCssColor} = await import(pathToFileURL(parser).href);
// The parser exports no list of names. Extract only the keys from its private table.
const table = readFileSync(parser, 'utf8').match(/const namedColors = \{([\s\S]*?)\n\};/);
if (!table) throw new Error('Cannot locate the Style Spec color table');
const names = [...table[1].matchAll(/^(?:\s*)([a-z]+):\s*\[/gm)].map(m => m[1]);
if (new Set(names).size !== 148 || names.length !== 148) throw new Error('Review the upstream CSS keyword set');
const rows = [...names, 'transparent'].sort().map(name => {
    const rgba = parseCssColor(name).map(channel => Math.round(channel * 255));
    return `    "${name}": ${JSON.stringify(rgba)}`;
});
console.log(`{
  "version": ${JSON.stringify(version)},
  "colors": {
${rows.join(',\n')}
  }
}`);
