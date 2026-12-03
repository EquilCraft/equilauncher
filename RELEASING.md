# Releasing equilauncher

How the author cuts a release. The repository prepares everything; the tag, the push and the publishing of the draft are yours. The release workflow is `.github/workflows/release.yml`, and its helper scripts are `.github/scripts/release-*.sh`.

## Versions

One version covers the launcher library, the publisher and the prestarter. It is `version` in `[workspace.package]` of `Cargo.toml`, which every crate of the workspace inherits, and `version` in `[package]` of `prestarter/Cargo.toml`. The crates of the templates keep their own version (0.1.0). The test `crates/equil-publisher/tests/one_version.rs` fails when they disagree, when `CHANGELOG.md` has no section for the version or when `README.md` states another version.

The policy is Semantic Versioning:

- major: a new spec version or format version, or a breaking change of the plugin API;
- minor: compatible additions;
- patch: fixes.

The spec version (`SPEC_VERSION` in `equil-api`) and the format version (`FORMAT_VERSION` in `equil-format`) are 1 and frozen: every 1.x release speaks spec version 1. The tag of a release is `v<version>`, for example `v1.0.0`.

## Prepare

1. Set the version in `Cargo.toml` (`[workspace.package]`) and in `prestarter/Cargo.toml`. Then run `cargo check --offline` in the root and in `prestarter/` so that both `Cargo.lock` files take the new version, and commit both: they are tracked, and the release builds use `--locked`.
2. In `CHANGELOG.md` turn `## [Unreleased]` into `## [<version>] - YYYY-MM-DD` with the date of the cut (or write the section if there is none), and under it keep or write `### Added`, `### Changed`, `### Fixed` or `### Removed` as needed. The workflow takes the text of this section as the notes of the release, so write it for the people who read the release page.
3. Update `### Known limitations` of the section: drop what is fixed, add what is new.
4. Update the status table and the entry of the release's milestone in `ROADMAP.md`.
5. Set the line `Version <version>.` in the Status section of `README.md` (the test `one_version.rs` checks it).
6. Commit all of it on `master`.

## Verify locally

Run the checks in the root and in `prestarter/` (the prestarter has no `--workspace`):

In the root:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p equil-format --features embed --all-targets -- -D warnings
cargo test --workspace
sh templates/check.sh
```

In `prestarter/`:

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Then build the release binaries, run the smoke test on the publisher and look at the notes the workflow will publish:

```sh
cargo build --release --locked -p equil-publisher -p equilauncher
sh .github/scripts/release-smoke.sh target/release/equil-publisher
sh .github/scripts/release-notes.sh "$(sh .github/scripts/release-version.sh)"
```

The smoke test needs `curl`. It checks `equil-publisher --version`, then makes a key, publishes a one-profile repository, serves it with `serve --memory` and asks `/meta`; it ends with `smoke: ok`. The notes script prints the body of the section of the version and exits with 1 when the section is missing or empty.

## Dry run

Push `master`, then open Actions, choose Release and press Run workflow on `master`. A manual run builds and packages the five runner targets and FreeBSD and checks the notes, but never creates a release: the release job runs only on a push of a tag, so a manual run started on a tag makes no release either. Download the artifacts of the run if you want to try a binary. Fix what fails on `master` and run it again.

## Cut

When the dry run is green, tag the commit and push the tag:

```sh
git tag -a v<version> -m "equilauncher <version>"
git push origin v<version>
```

The tag run checks that the tag is `v` plus the version of `Cargo.toml`, builds everything, adds the two template archives and creates a draft release with the notes.

## Publish

The release is a draft, so nobody sees it yet. Open it on GitHub and check:

- the 14 files: `equil-publisher-<version>-<os>-<arch>` and `equilauncher-demo-<version>-<os>-<arch>` for the six platforms, and the two template archives (`equilauncher-launcher-template-<version>.zip`, `equilauncher-client-template-<version>.zip`);

  | Platform | Archive |
  | --- | --- |
  | `windows-x86_64` | `.zip` |
  | `macos-arm64`, `macos-x86_64`, `linux-x86_64`, `linux-arm64`, `bsd-x86_64` | `.tar.gz` |

- the notes are the section of `CHANGELOG.md`.

The Windows binaries link the C runtime statically (`.cargo/config.toml` in the root), so they run on a Windows without the Visual C++ Redistributable.

Then publish it:

```sh
gh release edit v<version> --draft=false
```

## After

Add an empty `## [Unreleased]` section above the new version in `CHANGELOG.md` and commit it. Changes that follow go there until the next release.

## When a tagged run fails

Never move or delete a tag that is pushed: someone may have fetched it. Fix the problem on `master`, raise the patch version (`1.0.0` becomes `1.0.1`, with its own section in `CHANGELOG.md`) and tag that. Delete the draft of the failed run, if one was created, on the releases page.
