# Releasing ml-style-vm

The [Release workflow](../.github/workflows/release-plz.yml) runs on pushes to
`main` in `MIERUNE/ml-style-vm`. The library is the only publishable workspace
member. The CLI uses the same lockfile and has `publish = false`.

## First release

1. Allow GitHub Actions to create pull requests in the repository's **Settings →
   Actions → General**. The workflow uses the built-in GitHub token.
2. Review the initial release PR. Confirm the package name, version and changelog.
   The initial version comes from the root `Cargo.toml`.
3. Before merging that PR, configure a short-lived crates.io API token with
   `publish-new` permission as the repository Actions secret
   `CARGO_REGISTRY_TOKEN`. A new crate cannot register a trusted publisher yet.
4. Merge the release PR and check the Release workflow, the published crate,
   the version tag and the GitHub release.
5. In the crate's settings on crates.io, add a GitHub trusted publisher for
   `MIERUNE/ml-style-vm`, workflow `release-plz.yml`, with no environment.
   Remove the bootstrap secret and revoke the temporary token.
   [Release-plz obtains short-lived credentials directly](https://release-plz.dev/docs/github/quickstart)
   when the action's token input is empty.

## Subsequent releases

Ordinary pushes update the release PR. Review its version and changelog before
merging. Only a merged release PR triggers publication under
[`release_always = false`](https://release-plz.dev/docs/config#the-release_always-field).
Reserve the `release-plz-` branch prefix for release PRs.

A PR opened with the built-in GitHub token may require manual approval to run
CI. The Release workflow also checks the merged commit before publishing.
To repeat those checks locally from a clean checkout, run

```sh
cargo test --workspace --all-features --locked
cargo publish -p ml-style-vm --locked --dry-run
```

If publishing fails, check crates.io and the Git tag before retrying the
failed workflow run. A published version cannot be overwritten.
