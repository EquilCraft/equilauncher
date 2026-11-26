#!/bin/sh
# Prints the product version: `version` under [workspace.package] of the
# given Cargo.toml (default: the repository's). Exits 1 when it is absent.
# Usage: release-version.sh [CARGO_TOML]
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
manifest=${1:-$root/Cargo.toml}

if [ ! -f "$manifest" ]; then
    echo "release-version: no such file: $manifest" >&2
    exit 1
fi

version=$(awk '
    /^\[/ { in_section = ($0 ~ /^\[workspace\.package\][ \t\r]*$/); next }
    in_section && /^version[ \t]*=/ {
        v = $0
        sub(/^version[ \t]*=[ \t]*"/, "", v)
        sub(/".*/, "", v)
        print v
        found = 1
        exit
    }
    END { exit !found }
' "$manifest") || {
    echo "release-version: no [workspace.package] version in $manifest" >&2
    exit 1
}

if [ -z "$version" ]; then
    echo "release-version: the version in $manifest is empty" >&2
    exit 1
fi
printf '%s\n' "$version"
