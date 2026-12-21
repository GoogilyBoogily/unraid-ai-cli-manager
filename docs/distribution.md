# Distribution and promotion

The plugin has one identity, one release version and one archive per release. Development is a private draft created by GitHub Actions. Beta and Stable use the same archive with separate update URLs. Never rebuild to promote a candidate.

## Version ordering

Starting with 0.10.1, both manifests use four digits per component in the plugin version. Unraid displays `0000.0010.0001` for 0.10.1. [Plugin Manager](https://raw.githubusercontent.com/unraid/webgui/master/emhttp/plugins/dynamix.plugin.manager/scripts/plugin) compares these strings with PHP `strcmp` during installation and bulk updates. Padding the major component puts the new series after both `0.9.6` and `0.10.0`. Keep each release component within 0–9999. Never republish a legacy version with a padded manifest.

Set the release version in Cargo as usual. The package filename, GitHub tag, CLI preflight and Settings script URL still use that version. For automation comparing installed versions, match the manifest against `plugin_version` in `provenance.json` and the manager against `version`. Use the original manifest and verifier from the matching source commit for older bundles.

## Development

1. Complete independent review before merging to main. The workflow accepts dispatch and reruns only from the repository owner on main. The release environment has no additional protection by default. Restrict deployment branches to main in repository settings. When another maintainer can review releases, add required reviewers and disable self-approval.
2. Dispatch **Release candidate → development** on main. Public push and pull request checks retain no downloadable bundle. The manual workflow verifies the package and repeats the build in another checkout. It stages a [draft prerelease](https://cli.github.com/manual/gh_release_create) targeting the exact commit. Keep credentials on the desktop.
3. Record the successful run URL, full source SHA and the printed SHA256SUMS digest independently of the download. Download all five assets from the draft into a new private directory. Compare the digest with the trusted record before checking individual files. From the clean source checkout, run the following with the recorded digest and absolute download path.

```bash
set -eu
printf '%s  %s\n' "$DIGEST" "$BUNDLE/SHA256SUMS" | sha256sum --check -
python3 packaging/release.py verify "$BUNDLE"
(cd "$BUNDLE" && sha256sum --check SHA256SUMS)
```

Use only the matching archive and manifest for [supervised server checks](server-validation.md). Keep Development drafts private. A failed or partial draft needs manual review. Never overwrite an existing tag or replace an asset already used in a pilot.

The build pins Rust, the Cargo dependency graph, the musl target and the CI musl-tools package. It remaps source paths, fixes tar metadata to the commit timestamp, normalizes permissions and uses single-threaded xz. The provenance file records the tool versions and build run. The runner image and native tool patches can change. Compare builds within the same toolchain. The archive can match across runs even when the run ID changes the provenance digest. This record is unsigned. Verify it against the trusted Actions run.

## Beta

Complete the server gates and review the evidence before publication. Dispatch **beta** with the original Development commit and SHA256SUMS digest. The workflow verifies the private draft, exact asset set, source, build run, manifests and absence of a conflicting tag. It has no publish step.

After explicit publication approval, publish the verified draft as a prerelease. Confirm the resulting tag resolves to the reviewed commit. Download again and verify the same digest before opening a PR that copies the unchanged `ai-cli-manager-beta.plg` to `beta/ai-cli-manager.plg` on main. Use the raw URL for that path. Pilot on BadDong and record redacted results in a repository issue or PR.

## Stable

Dispatch **stable** with the same source and digest plus the BadDong evidence URL. Reviewers must verify the results and open gates. URL validation alone cannot establish a passing pilot. The workflow checks the published prerelease and its tag against the original candidate, even after main advances.

After approval, promote the same release by clearing its prerelease flag. Copy the verified `ai-cli-manager.plg` to the root of main by PR. Verify the raw manifest and release download again. Complete Community Applications Validate, Scan and manual submission. Confirm the Stable installation separately on DongDaDong after approval.

Switching channels at the same version requires a supervised manifest change or waiting for the next version. Never install both copies. Preserve the previous package, matching manifest, settings and private journals before upgrading. If validation fails, stop promotion and follow the [recovery guide](recovery.md).
