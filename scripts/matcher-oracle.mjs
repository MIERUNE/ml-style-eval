// Optional reference for tests/matcher_properties.rs. One invocation per generated case.
import {resolve} from 'node:path';
import {pathToFileURL} from 'node:url';

const [pkg, input] = process.argv.slice(2);
const {featureFilter} = await import(pathToFileURL(resolve(pkg, 'dist/index.mjs')).href);
const {rules, features, zooms} = JSON.parse(input);
const filters = rules.map((rule, i) => featureFilter(rule, `layers[${i}].filter`).filter);
console.log(JSON.stringify(zooms.map(zoom =>
    filters.map(filter => features.map(feature => filter({zoom}, feature))))));
