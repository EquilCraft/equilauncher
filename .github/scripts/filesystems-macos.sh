#!/bin/sh
# Runs the filesystems test on disk images of HFS+, FAT32 and ExFAT. A
# file system that cannot be made is skipped, by name.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$here/../.."

work=$(mktemp -d)
mounts=""
dirs=""

cleanup() {
    status=$?
    for mnt in $mounts; do
        hdiutil detach "$mnt" -force >/dev/null 2>&1 || true
    done
    rm -rf "$work"
    exit "$status"
}
trap cleanup EXIT INT TERM

# add_image <name> <size> <hdiutil file system>
add_image() {
    name=$1
    size=$2
    fstype=$3
    img="$work/$name.dmg"
    mnt="$work/$name"
    mkdir -p "$mnt"
    if ! hdiutil create -size "$size" -fs "$fstype" -volname "EQUIL$name" \
        -ov "$img" >/dev/null 2>&1; then
        echo "skipped $name: cannot create the image"
        return 0
    fi
    if ! hdiutil attach "$img" -mountpoint "$mnt" -nobrowse >/dev/null 2>&1; then
        echo "skipped $name: cannot mount the image"
        return 0
    fi
    mounts="$mounts $mnt"
    dirs="$dirs:$mnt"
}

add_image hfs 256m "HFS+"
add_image fat32 128m "MS-DOS FAT32"
add_image exfat 128m "ExFAT"

EQUIL_FS_DIRS="${TMPDIR:-/tmp}${dirs}"
export EQUIL_FS_DIRS
echo "EQUIL_FS_DIRS=$EQUIL_FS_DIRS"
cargo test -p equil-core --test filesystems -- --nocapture
