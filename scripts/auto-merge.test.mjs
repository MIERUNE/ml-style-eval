import assert from 'node:assert/strict';
import {test} from 'node:test';
import {autoMerge} from './auto-merge.mjs';

function fixture() {
    const repo = {owner: 'MIERUNE', repo: 'ml-style-vm'};
    const pr = {
        number: 1, commits: 1, state: 'open', draft: false, labels: [], changed_files: 1,
        base: {ref: 'main', sha: 'base'}, head: {ref: 'fix', sha: 'head', repo: {full_name: 'MIERUNE/ml-style-vm'}},
        user: {id: 1, type: 'User', login: 'contributor'}, mergeable: true, mergeable_state: 'clean',
    };
    const run = {id: 1, head_sha: 'head', conclusion: 'success', pull_requests: [structuredClone(pr)]};
    const context = {repo, payload: {workflow_run: structuredClone(run)}};
    const f = {
        commits: [{sha: 'head', parents: [{sha: 'base'}], author: pr.user, committer: pr.user,
            commit: {verification: {verified: true}}}],
        pr, run, permission: 'write', comparison: 'ahead', statuses: {total_count: 0, state: 'pending'},
        reviews: [], checks: [], files: [{filename: 'src/lib.rs', status: 'modified'}],
        ci: ['msrv', 'no-std', 'check', 'coverage', 'codecov', 'semver', ...Array.from({length: 8}, (_, i) => 'test (' + i + ')')],
        bench: ['WASM evaluation', 'measure', 'performance'], merged: [],
    };
    let reads = 0;
    const github = {
        paginate: (fn, args) => fn(args),
        rest: {
            pulls: {
                get: () => ({data: ++reads === 1 ? pr : f.latest ?? pr}),
                listCommits: () => f.commits,
                listFiles: () => f.files,
                listReviews: () => f.reviews,
                merge: args => { f.merged.push(args); return {data: {message: 'merged'}}; },
            },
            actions: {
                listWorkflowRuns: ({workflow_id}) => ({data: {workflow_runs: [
                    {...run, id: workflow_id, conclusion: f[workflow_id] ?? run.conclusion},
                ]}}),
                listJobsForWorkflowRun: ({run_id}) => (run_id === 'ci.yml' ? f.ci : f.bench)
                    .map(name => ({name, conclusion: name === f.skip ? 'skipped' : 'success'})),
            },
            repos: {
                getCollaboratorPermissionLevel: ({username}) => ({data: {permission: username === 'contributor' ? f.permission : 'read'}}),
                compareCommitsWithBasehead: () => ({data: {status: f.comparison}}),
                getCombinedStatusForRef: () => ({data: f.statuses}),
            },
            checks: {listForRef: () => f.checks},
        },
    };
    return Object.assign(f, {check: () => autoMerge(github, context)});
}

test('merge exactly the tested head for a trusted author', async () => {
    const f = fixture();
    await f.check();
    assert.deepEqual(f.merged, [{
        owner: 'MIERUNE', repo: 'ml-style-vm', pull_number: 1, sha: 'head', merge_method: 'merge',
    }]);
});

test('only designated bots with the expected branch and files qualify', async () => {
    for (const [login, ref, filename] of [
        ['dependabot[bot]', 'dependabot/cargo/foo', 'Cargo.lock'],
        ['github-actions[bot]', 'automation/style-spec-' + '0'.repeat(40), 'reference/style-spec.json'],
    ]) {
        const f = fixture();
        f.pr.user = {id: 2, type: 'Bot', login};
        f.commits[0].author = f.pr.user;
        f.pr.head.ref = ref;
        await f.check();
        assert.equal(f.merged.length, 0);
        f.files[0].filename = filename;
        await f.check();
        assert.equal(f.merged.length, 0);
        f.bench.push('verify-bot');
        await f.check();
        assert.equal(f.merged.length, 1);
    }
});

for (const [name, change] of Object.entries({
    fork: f => f.pr.head.repo.full_name = 'elsewhere/fork',
    draft: f => f.pr.draft = true,
    'held by label': f => f.pr.labels.push({name: 'no-auto-merge'}),
    'unsigned commit': f => f.commits[0].commit.verification.verified = false,
    'untrusted committer': f => f.commits[0].committer = {login: 'outside'},
    'missing commit': f => f.pr.commits++,
    'read-only author': f => f.permission = 'read',
    'other bot': f => f.pr.user.type = 'Bot',
    'workflow edit': f => f.files[0].filename = '.github/workflows/ci.yml',
    'renamed benchmark': f => f.files[0].previous_filename = 'scripts/bench.ts',
    'incomplete file list': f => f.pr.changed_files++,
    'failed CI': f => f['ci.yml'] = 'failure',
    'cancelled benchmark': f => f['bench.yml'] = 'cancelled',
    'missing performance gate': f => f.bench.pop(),
    'skipped performance gate': f => f.skip = 'performance',
    'incomplete CI matrix': f => f.ci.pop(),
    'skipped CI test': f => f.skip = f.ci.at(-1),
    'stale run': f => f.run.pull_requests[0].base.sha = 'old',
    'outdated branch': f => f.comparison = 'diverged',
    'changes requested': f => f.reviews.push({user: {id: 2}, state: 'CHANGES_REQUESTED'}),
    'external failure': f => f.statuses = {state: 'failure', total_count: 1},
    'pending check': f => f.checks.push({conclusion: null}),
    'new commit': f => f.latest = {...f.pr, head: {...f.pr.head, sha: 'new'}},
    'protected branch': f => f.pr.mergeable_state = 'blocked',
})) {
    test('hold for ' + name, async () => {
        const f = fixture();
        change(f);
        await f.check();
        assert.deepEqual(f.merged, []);
    });
}
