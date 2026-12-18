// Called only from the default branch. No PR checkout or artifact is needed.
const specFiles = new Set([
    'reference/style-spec.json', 'reference/v8.json', 'tests/expressions.json',
    'tests/compatibility/validation.json', 'tests/compatibility/named-colors.json',
    'src/keys.rs', 'src/style/rules.json', 'src/style/compatibility.rs',
    'docs/development.md', 'docs/compatibility.md',
]);

function allowed(path) {
    return !/^(?:\.github|\.cargo|benches|scripts|fuzz)(?:\/|$)/.test(path) &&
        !/(^|\/)(?:build\.rs|release-plz\.toml|rust-toolchain(?:\.toml)?)$/.test(path);
}

async function trusted(github, repo, pr, files) {
    const user = pr.user;
    if (user.type === 'Bot') {
        if (user.login === 'dependabot[bot]') return pr.head.ref.startsWith('dependabot/') &&
            files.every(f => /^(?:cli\/)?Cargo\.(toml|lock)$/.test(f.filename) && f.status === 'modified');
        return user.login === 'github-actions[bot]' &&
            /^automation\/style-spec-[0-9a-f]{40}$/.test(pr.head.ref) &&
            files.some(f => f.filename === 'reference/style-spec.json') &&
            files.every(f => specFiles.has(f.filename) && f.status === 'modified');
    }
    if (user.type !== 'User') return false;
    const {data} = await github.rest.repos.getCollaboratorPermissionLevel({...repo, username: user.login});
    return ['write', 'maintain', 'admin'].includes(data.permission);
}

function sameRevision(pr, ref) {
    return ref.number === pr.number && ref.head.sha === pr.head.sha && ref.base.sha === pr.base.sha;
}

function eligible(pr, repository, sha) {
    return pr.state === 'open' && pr.draft === false && pr.base.ref === 'main' &&
        pr.head.repo?.full_name === repository && pr.head.sha === sha &&
        !pr.labels.some(label => label.name.toLowerCase() === 'no-auto-merge');
}

export async function autoMerge(github, context) {
    const trigger = context.payload.workflow_run;
    const repo = context.repo;
    const repository = repo.owner + '/' + repo.repo;
    if (trigger.pull_requests.length !== 1) return 'No unique PR for this run.';
    const [ref] = trigger.pull_requests;
    const {actions, pulls, repos, checks} = github.rest;
    const params = {...repo, pull_number: ref.number};
    const getPr = async () => (await pulls.get(params)).data;
    const pr = await getPr();
    if (!eligible(pr, repository, trigger.head_sha) || !sameRevision(pr, ref)) return 'PR is ineligible or stale.';
    const sha = pr.head.sha;
    const files = await github.paginate(pulls.listFiles, {...params, per_page: 100});
    if (!files.length || files.length !== pr.changed_files || files.some(file =>
        !allowed(file.filename) || (file.previous_filename && !allowed(file.previous_filename)))) {
        return 'Manual review required for these paths.';
    }
    if (!await trusted(github, repo, pr, files)) return 'Author requires manual review.';

    // Require both workflows for this PR and base. A green workflow can still
    // contain skipped jobs, including the explicit performance signal.
    for (const workflow_id of ['ci.yml', 'bench.yml']) {
        const {data} = await actions.listWorkflowRuns({
            ...repo, workflow_id, event: 'pull_request', head_sha: sha, per_page: 100,
        });
        const run = data.workflow_runs.find(r => r.pull_requests.some(p => p.number === pr.number));
        if (!run || run.conclusion !== 'success' || run.head_sha !== sha ||
            !run.pull_requests.some(p => sameRevision(pr, p))) return workflow_id + ' pending or stale.';
        const jobs = await github.paginate(actions.listJobsForWorkflowRun, {...repo, run_id: run.id, per_page: 100});
        const required = workflow_id === 'bench.yml' ? ['measure', 'WASM evaluation', 'performance'] :
            ['msrv', 'no-std', 'check', 'coverage', 'codecov', 'semver'];
        if ((workflow_id === 'ci.yml' && jobs.filter(j => j.name.startsWith('test (')).length < 8) ||
            !required.every(name => jobs.some(j => j.name === name && j.conclusion === 'success')) ||
            jobs.some(j => j.name !== 'comment' && j.conclusion !== 'success')) return workflow_id + ' incomplete.';
    }

    const {data: comparison} = await repos.compareCommitsWithBasehead({
        ...repo, basehead: pr.base.sha + '...' + sha, per_page: 1,
    });
    if (comparison.status !== 'ahead') return 'Update the branch to include the current main.';
    const reviews = await github.paginate(pulls.listReviews, {...params, per_page: 100});
    const decisions = new Map();
    for (const review of reviews) {
        if (['APPROVED', 'CHANGES_REQUESTED', 'DISMISSED'].includes(review.state)) {
            decisions.set(review.user.id, review.state);
        }
    }
    if ([...decisions.values()].includes('CHANGES_REQUESTED')) return 'Changes requested.';
    const runs = await github.paginate(checks.listForRef, {...repo, ref: sha, per_page: 100});
    const status = (await repos.getCombinedStatusForRef({...repo, ref: sha})).data;
    if (runs.some(r => !['success', 'skipped', 'neutral'].includes(r.conclusion)) ||
        (status.total_count > 0 && status.state !== 'success')) return 'Additional checks pending or failed.';

    const current = await getPr();
    if (!eligible(current, repository, sha) || !sameRevision(current, ref) ||
        current.mergeable !== true || current.mergeable_state !== 'clean') return 'PR changed or merge blocked.';
    const result = await pulls.merge({...params, sha, merge_method: 'merge'});
    return result.data.message;
}
