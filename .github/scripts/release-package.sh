#!/bin/sh
# Packs the release binaries of one platform into two archives in OUT_DIR:
#   equil-publisher-VERSION-OS-ARCH     (equil-publisher)
#   equilauncher-demo-VERSION-OS-ARCH   (equilauncher)
# `.zip` (made with 7z) for windows, `.tar.gz` otherwise; an existing archive
# of the name is replaced. Each archive holds one folder named as the archive
# without its extension, with the binary (`.exe` on windows) and LICENSE.
# Usage: release-package.sh VERSION OS ARCH BIN_DIR OUT_DIR
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)

if [ $# -ne 5 ]; then
    echo "usage: release-package.sh VERSION OS ARCH BIN_DIR OUT_DIR" >&2
    exit 2
fi
version=$1
os=$2
arch=$3
bin_dir=$4

if [ "$os" = windows ]; then
    exe=.exe
else
    exe=
fi

if [ ! -f "$root/LICENSE" ]; then
    echo "package: no LICENSE in $root" >&2
    exit 1
fi
for bin in equil-publisher equilauncher; do
    if [ ! -f "$bin_dir/$bin$exe" ]; then
        echo "package: missing binary $bin_dir/$bin$exe" >&2
        exit 1
    fi
done

mkdir -p "$5"
out=$(CDPATH= cd -- "$5" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
trap 'exit 1' HUP INT TERM

pack() {
    bin=$1
    name=$2
    mkdir "$stage/$name"
    cp "$bin_dir/$bin$exe" "$stage/$name/$bin$exe"
    cp "$root/LICENSE" "$stage/$name/LICENSE"
    if [ "$os" = windows ]; then
        rm -f "$out/$name.zip"
        (cd "$stage" && 7z a -tzip "$out/$name.zip" "$name" >/dev/null)
    else
        rm -f "$out/$name.tar.gz"
        tar -czf "$out/$name.tar.gz" -C "$stage" "$name"
    fi
}

pack equil-publisher "equil-publisher-$version-$os-$arch"
pack equilauncher "equilauncher-demo-$version-$os-$arch"
