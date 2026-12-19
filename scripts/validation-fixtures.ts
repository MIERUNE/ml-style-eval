// Regenerate with a local installation. No style or resource is fetched.
import {readFileSync, readdirSync} from 'node:fs';
import {resolve} from 'node:path';
import {createRequire} from 'node:module';
const dir = resolve(process.argv[2]);
const read = (name: string) => readFileSync(resolve(dir, name));
if (!read('src/reference/v8.json').equals(readFileSync('reference/v8.json'))) {
    throw Error('The validator must use the bundled reference');
}
const {validateStyleMin} = createRequire(import.meta.url)(dir);
const version = JSON.parse(read('package.json').toString()).version;
const geojson = {map: {type: 'geojson', data: {type: 'FeatureCollection', features: []}}};
const cases = [
    {name: 42}, {center: 'bad'}, {center: [0]}, {center: [1, '2']}, {zoom: false},
    {bearing: null}, {pitch: []}, {roll: {}}, {centerAltitude: false},
    {state: 42}, {state: {selected: {default: true}}}, {glyphs: 1}, {glyphs: 'local'},
    {glyphs: '/{fontstack}/{range}.pbf'}, {sprite: 42}, {sprite: ['a']},
    {sprite: [{id:'a'}]}, {sprite: [{id:'a',url:'a'},{id:'a',url:'b'}]},
    {sprite: [{id:'a',url:'a'},{id:'b',url:'a'}]},
    {transition: {duration: -5}}, {transition: {delay: '2'}},
    {'font-faces': {A: false}}, {'font-faces': {A: [{url:'a','unicode-range':['U+4??','U+020-0FFF']}]}},
    ...['u+0100-20','U+110000','U+AAA???0'].map(range => ({
        'font-faces': {A: [{url:'a','unicode-range':[range]}]}
    })),
    ...[{bounds:[0,1]}, {scheme:'other'},{encoding:'bad'},{volatile: 1}].map(props => ({
        sources:{map:{type:'vector',tiles:['local'],...props}}
    })),
    ...[{buffer:513},{cluster:'yes'},{clusterRadius:-1}].map(props => ({
        sources:{map:{type:'geojson',data:{},...props}}
    })),
    {state: {a: 5}}, {state: {a: null}},
    ...[{promoteId:42}, {promoteId:null}, {minzoom:10,maxzoom:2}].map(props => ({
        sources:{map:{type:'vector',tiles:['local'],...props}}
    })),
    ...['vector', 'raster', 'raster-dem'].flatMap(type => [
        {sources: {map: {type}}},
        {sources: {map: {type, tiles: []}}},
    ]),
    ...[{minzoom: 8, maxzoom: 8}, {minzoom: 9, maxzoom: 8}, {'source-layer': 'roads'}, {type: 'raster'}]
        .map(props => ({sources: geojson, layers: [{id: 'road', type: 'line', source: 'map', ...props}]})),
    {terrain: {}},
    {terrain: {source: 'missing'}},
    {sources: geojson, terrain: {source: 'map'}},
];
// The integration documents also cover warnings. Only errors block loading.
const validStyle = (style: unknown) =>
    !validateStyleMin(style).some((issue: {severity: string}) => issue.severity === 'error');
const documents = resolve(process.argv[3], 'test/integration/style-spec/tests');
const upstream = readdirSync(documents).filter(name => name.endsWith('.input.json')).sort().map(name => {
    const style = JSON.parse(readFileSync(resolve(documents, name), 'utf8'));
    return {name, valid: validStyle(style), style};
});
if (!upstream.length) throw Error('Missing Style Spec integration documents');

// One invalid field can mask an unrelated regression in the same document.
// Keep each layer's source and supply resources for otherwise standalone symbols.
const isolated: string[] = [];
for (const {name, style} of upstream) {
    const add = (path: string, fields: object) => {
        const input = {version: 8, sources: {}, layers: [], ...fields};
        isolated.push(JSON.stringify({name: name + '/' + path, valid: validStyle(input), style: input}));
    };
    for (const [key, value] of Object.entries(style ?? {})) {
        if (key !== 'sources' && key !== 'layers') add(key, {[key]: value});
    }
    for (const [id, source] of Object.entries(style?.sources ?? {})) {
        add('sources.' + id, {sources: {[id]: source}});
    }
    if (!Array.isArray(style?.layers)) continue;
    for (const [i, layer] of style.layers.entries()) {
        const id = layer?.source;
        const sources = typeof id === 'string' && Object.hasOwn(style.sources ?? {}, id)
            ? {[id]: style.sources[id]} : {};
        const context = {sources, glyphs: 'local://{fontstack}/{range}.pbf', sprite: 'local://s'};
        const path = 'layers[' + i + ']';
        add(path, {...context, layers: [layer]});
        const {paint, layout, filter, ...base} = layer ?? {};
        for (const [section, properties] of Object.entries({paint, layout})) {
            for (const [key, value] of Object.entries(properties ?? {})) {
                add(path + '.' + section + '.' + key, {...context, layers: [{...base, [section]: {[key]: value}}]});
            }
        }
    }
}
const fixture = JSON.stringify({version, cases: cases.map(fields => ({
    fields, errors: validateStyleMin({version:8,sources:{},layers:[],...fields}).map((e:Error) => e.message)
})), upstream},null,2);
// Keep each derived case on one line so that upstream changes produce small diffs.
console.log(fixture.slice(0, -2) + ',\n  "isolated": [\n    ' + isolated.join(',\n    ') + '\n  ]\n}');
