// Run after cargo package. Use the unpacked crate and a separate dependency graph
// so the consumer's serde_json features do not affect the normal test suite.
import {execFileSync} from 'node:child_process';
import {copyFileSync, mkdirSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';

const metadata = JSON.parse(execFileSync('cargo', [
    'metadata', '--no-deps', '--format-version', '1', '--locked',
], {encoding: 'utf8'}));
const {name, version} = metadata.packages.find(p => p.name === 'ml-style-eval');
const dir = join(metadata.target_directory, 'package-consumer');
mkdirSync(dir, {recursive: true});
copyFileSync(new URL('package-tests.rs', import.meta.url), join(dir, 'tests.rs'));
writeFileSync(join(dir, 'Cargo.toml'), `
[workspace]
[package]
name = "package-consumer"
version = "0.0.0"
edition = "2024"
publish = false

[[test]]
name = "consumer"
path = "tests.rs"

[dependencies]
ml-style-eval = { path = "../package/${name}-${version}" }
serde_json = { version = "1", features = ["arbitrary_precision"] }
`);
execFileSync('cargo', ['test', '--offline'], {cwd: dir, stdio: 'inherit'});
