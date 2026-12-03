#!/bin/bash
# The HLSL shaders of GPUI's Windows renderer, precompiled for cross-compiled
# release builds.
#
# On Windows, gpui_windows/build.rs compiles its shaders with fxc.exe, which
# only runs on Windows. A release build for Windows on another host instead
# takes the result from GPUI_SHADERS_BYTES. This directory keeps that result,
# shaders_bytes.rs, for the Zed rev of this repository, and sources.sha256,
# the hashes of the gpui_windows files it was made from.
#
#   shaders.sh check <Cargo.toml>  Checks that shaders_bytes.rs fits the
#                                  gpui_windows of that manifest's dependency
#                                  graph and prints its path. Fails otherwise.
#   shaders.sh generate            Makes both files again for the gpui_windows
#                                  of this repository: fxc.exe of the Windows
#                                  SDK under Wine, the arguments and the Rust
#                                  output of gpui_windows/build.rs. Needs wine,
#                                  bsdtar, curl and python3. Run it after every
#                                  bump of the Zed rev and commit the result.
#
# GPUI_FXC_CACHE (default ~/.cache/equil-fxc) keeps the SDK package and the
# Wine prefix.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
bytes="$here/shaders_bytes.rs"
sums="$here/sources.sha256"

# fxc.exe and d3dcompiler_47.dll from Microsoft's NuGet package of the
# Windows SDK. The hash is the one nuget.org lists for the package.
sdk_package=microsoft.windows.sdk.cpp
sdk_version=10.0.28000.3231
sdk_sha256=bd4d044d4ebde9841fcb89572f803ecf617f13740c433a87a5c1bab6e275fece
sdk_bin=c/bin/10.0.28000.0/x64

die() {
    echo "shaders.sh: $*" >&2
    exit 1
}

# The source directory of gpui_windows in the dependency graph of $1.
gpui_windows_dir() {
    cargo metadata --format-version 1 --filter-platform x86_64-pc-windows-msvc \
        --manifest-path "$1" |
        python3 -I -c '
import json, os, sys
dirs = {os.path.dirname(p["manifest_path"])
        for p in json.load(sys.stdin)["packages"] if p["name"] == "gpui_windows"}
if len(dirs) != 1:
    sys.exit(f"expected one gpui_windows in the graph, found {len(dirs)}")
print(dirs.pop())
'
}

# The hashes of everything fxc reads, in the format of sources.sha256.
source_hashes() {
    (cd "$1" && sha256sum build.rs src/*.hlsl)
}

check() {
    [ $# -eq 1 ] || die "usage: shaders.sh check <Cargo.toml>"
    local dir
    dir=$(gpui_windows_dir "$1")
    [ -f "$bytes" ] && [ -f "$sums" ] || die "$bytes is missing; run shaders.sh generate"
    if ! diff <(grep -v '^#' "$sums") <(source_hashes "$dir") >&2; then
        die "shaders_bytes.rs was made from other gpui_windows sources than $dir;" \
            "run equilauncher/cross/gpui-windows/shaders.sh generate"
    fi
    echo "$bytes"
}

# The modules of `let modules = [...]` in gpui_windows/build.rs, in order.
modules() {
    python3 -I -c '
import re, sys
text = open(sys.argv[1]).read()
match = re.search(r"let modules = \[(.*?)\];", text, re.S)
if not match:
    sys.exit("cannot find the shader modules in gpui_windows/build.rs")
print(" ".join(re.findall(r"\"(\w+)\"", match.group(1))))
' "$1"
}

# Appends the binding of one fxc header to the Rust file, as
# generate_rust_binding in gpui_windows/build.rs does.
append_binding() {
    python3 -I -c '
import sys
const, header, out = sys.argv[1:]
text = open(header, encoding="utf-8", newline="").read()
var = text[text.index("const BYTE"):]
definition = var[var.index("=") + 1:].strip()
with open(out, "a", encoding="utf-8", newline="") as f:
    f.write(f"const {const}: &[u8] = &{definition.replace(chr(123), chr(91)).replace(chr(125), chr(93))}\n")
' "$@"
}

fetch_fxc() {
    local dir="$1"
    [ -f "$dir/fxc.exe" ] && [ -f "$dir/d3dcompiler_47.dll" ] && return
    local tmp
    tmp=$(mktemp -d "$cache/download.XXXXXX")
    curl --proto '=https' --tlsv1.2 -fsSL -o "$tmp/sdk.nupkg" \
        "https://api.nuget.org/v3-flatcontainer/$sdk_package/$sdk_version/$sdk_package.$sdk_version.nupkg"
    echo "$sdk_sha256  $tmp/sdk.nupkg" | sha256sum -c --quiet - ||
        die "the SDK package does not match its pinned hash"
    bsdtar -xf "$tmp/sdk.nupkg" -C "$tmp" "$sdk_bin/fxc.exe" "$sdk_bin/d3dcompiler_47.dll"
    mkdir -p "$dir"
    mv "$tmp/$sdk_bin/fxc.exe" "$tmp/$sdk_bin/d3dcompiler_47.dll" "$dir/"
    rm -rf "$tmp"
}

generate() {
    [ $# -eq 0 ] || die "usage: shaders.sh generate"
    command -v wine >/dev/null || die "wine is not installed"
    cache=${GPUI_FXC_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/equil-fxc}
    mkdir -p "$cache"
    local fxc_dir="$cache/$sdk_version"
    fetch_fxc "$fxc_dir"

    local dir
    dir=$(gpui_windows_dir "$repo/Cargo.toml")
    local mods
    mods=$(modules "$dir/build.rs")
    [ -n "$mods" ] || die "no shader modules in $dir/build.rs"

    # A Wine prefix of our own, no desktop, and Microsoft's d3dcompiler_47.dll
    # next to fxc.exe instead of Wine's own.
    export WINEPREFIX="$cache/wineprefix" WINEDEBUG=-all
    export WINEDLLOVERRIDES="mscoree,mshtml=;d3dcompiler_47=n"
    unset DISPLAY WAYLAND_DISPLAY

    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    local out="$work/shaders_bytes.rs"
    # fxc.exe takes arguments that start with `/` for options: Windows paths.
    local shader
    shader=$(winepath -w "$dir/src/shaders.hlsl")
    local module stage target suffix header const
    for module in $mods; do
        for stage in vertex fragment; do
            if [ "$stage" = vertex ]; then
                target=vs_4_1 suffix=vs
            else
                target=ps_4_1 suffix=ps
            fi
            header="$work/${module}_$suffix.h"
            const="$(echo "$module" | tr '[:lower:]' '[:upper:]')_$(echo "$stage" | tr '[:lower:]' '[:upper:]')_BYTES"
            if ! wine "$fxc_dir/fxc.exe" /T "$target" /E "${module}_$stage" \
                /Fh "$(winepath -w "$header")" /Vn "$const" /O3 "$shader" >"$work/fxc.log" 2>&1; then
                cat "$work/fxc.log" >&2
                die "fxc failed for ${module}_$stage"
            fi
            append_binding "$const" "$header" "$out"
        done
    done
    wineserver -w

    mv "$out" "$bytes"
    {
        echo "# The gpui_windows files that shaders_bytes.rs was made from, with fxc.exe"
        echo "# and d3dcompiler_47.dll of Microsoft.Windows.SDK.CPP $sdk_version."
        source_hashes "$dir"
    } >"$sums"
    echo "wrote $bytes"
}

case "${1:-}" in
check)
    shift
    check "$@"
    ;;
generate)
    shift
    generate "$@"
    ;;
*) die "usage: shaders.sh check <Cargo.toml> | shaders.sh generate" ;;
esac
