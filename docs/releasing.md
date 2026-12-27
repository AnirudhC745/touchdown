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
- **Dev container feature**: run the workflow "Dev container feature" on `main`. It tests and publishes `ghcr.io/deepvariance/features`. The first time, make both packages (`features` and `features/touchdown`) public in their settings on GitHub. Then send `packaging/registries/containers.dev` as a pull request to [devcontainers/devcontainers.github.io](https://github.com/devcontainers/devcontainers.github.io), at the end of `_data/collection-index.yml`.
- **aqua**: `packaging/registries/aqua` shows what to expect. For the pull request itself, [aqua-registry](https://github.com/aquaproj/aqua-registry/blob/main/docs/add_package.md) asks you to run `argd s deepvariance/touchdown`, which needs Docker, and to sign the commits. New versions are found from then on.
- **conda-forge**: put your GitHub name into `packaging/registries/conda-forge/recipe.yaml` and send it to [staged-recipes](https://github.com/conda-forge/staged-recipes) as `recipes/touchdown/recipe.yaml`.

These projects have their own rules on AI help and ask you to say so. Read them before you send something.
