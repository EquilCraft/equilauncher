#!/usr/bin/env bash
# Runs the filesystems test on loop images of ext4, btrfs, xfs, vfat and
# exfat, and on a tmpfs. Needs sudo and mkfs.btrfs, mkfs.xfs, mkfs.vfat and
# mkfs.exfat (btrfs-progs xfsprogs dosfstools exfatprogs). A file system that
# cannot be made is skipped, by name.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$here/../.."

work=$(mktemp -d)
mounts=""
dirs=""

cleanup() {
    status=$?
    for mnt in $mounts; do
        sudo umount "$mnt" 2>/dev/null || sudo umount -l "$mnt" 2>/dev/null || true
    done
    sudo rm -rf "$work"
    exit "$status"
}
trap cleanup EXIT INT TERM

uid=$(id -u)
gid=$(id -g)

# add_image <name> <size> <mkfs command...> -- <mount options>
add_image() {
    name=$1
    size=$2
    shift 2
    mkfs=""
    while [ "$1" != "--" ]; do
        mkfs="$mkfs $1"
        shift
    done
    shift
    opts=$1
    tool=${mkfs# }
    tool=${tool%% *}
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "skipped $name: $tool is not installed"
        return 0
    fi
    img="$work/$name.img"
    mnt="$work/$name"
    mkdir -p "$mnt"
    truncate -s "$size" "$img"
    # shellcheck disable=SC2086
    if ! sudo $mkfs "$img" >/dev/null 2>&1; then
        echo "skipped $name: mkfs failed"
        return 0
    fi
    if ! sudo mount -o "loop,$opts" "$img" "$mnt" 2>/dev/null; then
        echo "skipped $name: cannot mount the image"
        return 0
    fi
    mounts="$mounts $mnt"
    # The mount belongs to root; the test runs as the current user.
    sudo chown "$uid:$gid" "$mnt" 2>/dev/null || true
    sudo chmod 0777 "$mnt" 2>/dev/null || true
    dirs="$dirs:$mnt"
}

add_image ext4 256M "mkfs.ext4 -q -F" -- "rw"
add_image btrfs 256M "mkfs.btrfs -q -f" -- "rw"
add_image xfs 512M "mkfs.xfs -q -f -m reflink=1" -- "rw"
add_image vfat 128M "mkfs.vfat -F 32" -- "uid=$uid,gid=$gid"
add_image exfat 128M "mkfs.exfat" -- "uid=$uid,gid=$gid"

tmpfs="$work/tmpfs"
mkdir -p "$tmpfs"
if sudo mount -t tmpfs -o "size=128M,uid=$uid,gid=$gid" tmpfs "$tmpfs" 2>/dev/null; then
    mounts="$mounts $tmpfs"
    dirs="$dirs:$tmpfs"
else
    echo "skipped tmpfs: cannot mount it"
fi

# The default temp dir is the move source and one of the directories.
EQUIL_FS_DIRS="${TMPDIR:-/tmp}${dirs}"
export EQUIL_FS_DIRS
echo "EQUIL_FS_DIRS=$EQUIL_FS_DIRS"
cargo test -p equil-core --test filesystems -- --nocapture
