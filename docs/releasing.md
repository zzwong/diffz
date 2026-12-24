# Releases

The version in the Cargo workspace's `[workspace.package]` section is the
source of truth for every release.

## Release-preparation PR

The release-preparation PR updates the Cargo workspace version in `Cargo.toml`
and moves the release entries in `CHANGELOG.md` under a dated
`## [<version>] - YYYY-MM-DD` section, leaving `## [Unreleased]` empty. Wait
for its required checks to pass, review it, and merge it before preparing the
Arch pin.

After that PR merges, compute the source archive from its tested merge commit
with the same Arch Linux Git tooling used by CI and record its SHA-256. A
macOS-generated Git archive can have a different checksum, so run
`scripts/arch-source-sha256.sh <commit> <version>`. It builds the archive in a
`linux/amd64` Arch container, since the Arch image has no arm64 variant and an
unchecked pipeline in an arm64 container hashes an empty archive, and it refuses
implausibly small output. Then open a small
Arch-pin PR that sets
`pkgver`, `pkgrel`, `_commit`, and `sha256sums` in
`packaging/arch/PKGBUILD`; `_commit` must point to the tested release-preparation
merge commit, not to the Arch-pin PR's own merge commit, while `sha256sums`
verifies the generated source archive. Wait for the Arch-pin PR's required
checks to pass and merge it.

## Check macOS

Public pull requests and pushes to main run Linux CI. Before tagging, run the
native macOS suite on the tested commit. The maintainer can request it from
the private build repository. Set `MAC_REPO` to its `owner/repository` name.

```sh
git fetch origin main
gh workflow run diffz-macos.yml -R "$MAC_REPO" --ref main \
  -f source=main -f commit="$(git rev-parse origin/main)" -f task=native
```

For an open owner PR from this repository, use `source=pr/NUMBER`, its exact
head SHA and `task=test`. Forks and other authors’ PRs cannot use the private
runner. For the hosted fallback, run **CI** manually on the intended branch.
The hosted fallback runs `bash scripts/check.sh native`. The private workflow
runs the same checks in two fresh guests. The first runs `core-release` for
formatting, core checks and the release build. The second runs `workspace`
for all-feature tests, Clippy and the debug build. Both must pass.

## Build and publish

Push the immutable `v<version>` tag at the tested Arch-pin merge commit. The
tag must match the workspace version. The tag push starts the Linux packages
and installation tests. The public workflows have read-only access.

Use Python 3.11 or newer and a current GitHub CLI signed in as the owner.
Run the release helper from a trusted checkout. It starts a private Mac build,
waits for both builds and verifies all eight packages. The first command
prints the Mac run ID. Substitute that number for `ID` in the second command.

```sh
python3 scripts/release.py vX.Y.Z --mac-repo "$MAC_REPO"
python3 scripts/release.py vX.Y.Z --mac-repo "$MAC_REPO" --mac-run ID --publish
```

Only `--publish` creates the release. It repeats verification and publishes
the packages with generated notes and one `SHA256SUMS` file. The maintainer’s
local GitHub CLI is the only step with access to both repositories. No
publishing credentials go to the Mac guest.

- For a GitHub-hosted Apple Silicon build, replace `--mac-repo "$MAC_REPO"`
  with `--hosted` in both commands. This dispatches **Package macOS on GitHub**
  on the tag. The hosted job is manual only.
- If the helper is interrupted, pass the printed `--mac-run ID` to reuse that
  build. For a failed private build, omit the ID to request a fresh guest.
  Re-run failed Linux jobs on the original tag run. Artifacts expire after
  three days. Never move a published tag.

## Verification

The helper requires the Linux tag run, including the Fedora smoke test, and
a successful Mac package run for the same commit. It checks every file
against its builder’s SHA-256 before assembling the public manifest. A
missing, extra or mismatched package stops publication. Checksums detect
transfer errors. They do not authenticate a compromised builder.

The release includes an x86_64 RPM, portable archive, Arch package, four
amd64 DEBs (Debian 12 and 13, Ubuntu 24.04 and 26.04), and an Apple Silicon
DMG. Keep the expected names in [the helper](../scripts/release.py) and
[the installer](../scripts/install.sh) in sync with the package recipes.

The DMG requires macOS 15 or newer. `scripts/package-macos.sh` verifies the
app’s ad hoc signature and architecture. The app has no Developer ID
signature or notarization.
