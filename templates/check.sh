#!/bin/sh
# Checks the launcher template: formatting, clippy and the tests of the
# template and of its prestarter, built against this repository.
#
# The template expects this repository as its `equilauncher/` submodule, so the
# script copies it to a temporary directory and links the repository in.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(dirname "$here")

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT INT TERM

cp -R "$here/launcher" "$work/launcher"
ln -s "$repo" "$work/launcher/equilauncher"
# Resolve to the versions the repository is tested with.
if [ -f "$repo/Cargo.lock" ]; then
    cp "$repo/Cargo.lock" "$work/launcher/Cargo.lock"
fi
if [ -f "$repo/prestarter/Cargo.lock" ]; then
    cp "$repo/prestarter/Cargo.lock" "$work/launcher/prestarter/Cargo.lock"
fi

# Share the build of GPUI with the repository's own checks.
CARGO_TARGET_DIR="$repo/target"
export CARGO_TARGET_DIR

cd "$work/launcher"
echo "== template: fmt"
cargo fmt --all --check
echo "== template: clippy"
cargo clippy --workspace --all-targets -- -D warnings
echo "== template: test"
cargo test --workspace

cd prestarter
echo "== template prestarter: fmt"
cargo fmt --all --check
echo "== template prestarter: clippy"
cargo clippy --all-targets -- -D warnings
echo "== template prestarter: test"
cargo test
