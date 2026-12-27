# Releases

For maintainers. Versions follow [Semantic Versioning](https://semver.org); the number lives in `Cargo.toml`.

1. On a new branch, set the version. This updates `Cargo.toml`, `Cargo.lock` and the changelog together:

   ```sh
   node packaging/version.mjs bump minor    # or patch, major, or a number such as 0.1.0
   ```

2. Open a pull request, have it reviewed, and merge it when CI is green.
3. Tag the merged commit and push the tag:

   ```sh
   git tag "v$(node packaging/version.mjs show)" && git push origin --tags
   ```

4. The release workflow checks the tag, runs CI again, builds for four systems, and installs the results on each of them. Then it waits. Look at the run, and approve it to publish.

The text of the release is that version's part of the changelog. A version such as `0.2.0-beta.1` becomes a preview: npm gives it only to people who ask for `@next`, and Homebrew does not get it. If a step fails after publishing began, choose "Re-run failed jobs"; npm packages that are already there are skipped.

## Settings, once

- **Approval**: Settings > Environments > `release` > Required reviewers. Without this, a pushed tag publishes with no further question.
- **npm**: the packages must exist before npm accepts a trusted publisher. For the first release, download `packages` from the workflow run, unpack it, `npm login`, and run `out/publish.sh out/npm`. Then set this repository and `release.yml` as trusted publisher for all five packages, and add the variable `NPM_PACKAGE`.
- **Homebrew**: a public repository named `homebrew-tap`, the variable `HOMEBREW_TAP` (such as `owner/homebrew-tap`), and the secret `HOMEBREW_TAP_KEY`, a deploy key of that repository that can write.
