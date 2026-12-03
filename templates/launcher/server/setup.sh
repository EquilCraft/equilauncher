#!/bin/bash
# Prepares an Arch Linux x86_64 server to build the launcher and the prestarter
# for every platform with server/build.sh. See "Building on a server" in
# RELEASE.md. Run it as root from the build user's checkout of this
# repository. It is safe to run again: after an update of this file, and once
# the macOS SDK is in place.
#
# Settings (environment):
#   BUILD_USER    the user that builds (default: launcher)
#   BUILD_ROOT    where toolchains, sysroots and builds live (default:
#                 /srv/launcher-build)
#   BUILD_CPUS    CPUs a build may use (default: half of them)
#   BUILD_MEMORY  memory a build may use, in GiB (default: a quarter of it)
set -euo pipefail

BUILD_USER=${BUILD_USER:-launcher}
BUILD_ROOT=${BUILD_ROOT:-/srv/launcher-build}
cpus=$(nproc)
mem_gib=$(($(awk '/^MemTotal:/ {print $2}' /proc/meminfo) / 1048576))
BUILD_CPUS=${BUILD_CPUS:-$((cpus > 1 ? cpus / 2 : 1))}
BUILD_MEMORY=${BUILD_MEMORY:-$((mem_gib / 4 > 8 ? mem_gib / 4 : 8))}

here=$(cd "$(dirname "$0")" && pwd)
project=$(dirname "$here")

# Pinned downloads. Bump them here; the hashes are checked on download.
RUSTUP_INIT=https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init
CARGO_XWIN_VERSION=0.24.2
CARGO_ZIGBUILD_VERSION=0.24.1
ZIG_URL=https://ziglang.org/download/0.17.1/zig-x86_64-linux-0.17.1.tar.xz
ZIG_SHA256=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
APPLE_CODESIGN_VERSION=0.29.0
APPIMAGETOOL_URL=https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
APPIMAGETOOL_SHA256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/20251108
RUNTIME_X86_64_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
RUNTIME_AARCH64_SHA256=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
OSXCROSS_REPO=https://github.com/tpoechtrager/osxcross
OSXCROSS_COMMIT=088591f2d9551adb97133a09a37c119eb8ead99d
# The Linux builds link with zig against an old glibc (LINUX_GLIBC in
# build.sh) and take these libraries from the system by soname. They link
# against x86_64 copies from this host's Arch Linux packages, and against arm64
# ones from Arch Linux ARM. The other Arch Linux ARM packages are only for the
# checks, which run the arm64 programs with qemu.
LINUX_LIBS="libxcb.so.1 libxkbcommon.so.0 libxkbcommon-x11.so.0"
ALARM_REPO=http://mirror.archlinuxarm.org/aarch64
ALARM_PACKAGES="extra/libxcb extra/libxkbcommon extra/libxkbcommon-x11 core/glibc core/libgcc extra/libxau extra/libxdmcp"
# "Arch Linux ARM Build System <builder@archlinuxarm.org>", which signs the
# packages of Arch Linux ARM.
ALARM_KEY=68B3537F39A313B3E574D06777193F152BDBE6A6
# FreeBSD: the oldest supported 14.x release, and the libraries the launcher
# links or looks up with pkg-config, from packages.
FREEBSD_RELEASE=14.4-RELEASE
FREEBSD_BASE_SHA256=769f60a6eea2938ad6b7943cfbcc17dfaf7d1f7ba59a32b869a00349302df853
FREEBSD_PKG_REPO=https://pkg.freebsd.org/FreeBSD:14:amd64/quarterly
# The fingerprint of pkg.freebsd.org.2013102301, FreeBSD's package signing key.
FREEBSD_PKG_FINGERPRINT=b0170035af3acc5f3f3ae1859dc717101b4e6c1d0a794ad554928ca0cbb2f438
FREEBSD_LIBS="libfontconfig.so.1 libfreetype.so.6 libxcb.so.1 libxkbcommon.so.0 libxkbcommon-x11.so.0"

PACKAGES=(
    clang lld llvm git curl python libarchive gnupg qemu-user-static wine
    libxcb libxkbcommon libxkbcommon-x11
    cmake make patch cpio bzip2 xz libxml2 openssl zlib
)

log() { printf '== %s\n' "$*"; }
die() {
    printf 'setup.sh: %s\n' "$*" >&2
    exit 1
}

[ "$(id -u)" -eq 0 ] || die "run as root"
[ "$(uname -m)" = x86_64 ] || die "the host must be x86_64"
command -v pacman >/dev/null || die "only Arch Linux is supported (pacman)"

TOOLS="$BUILD_ROOT/toolchains"
SYSROOTS="$BUILD_ROOT/sysroots"
USER_ENV=(
    HOME="$(getent passwd "$BUILD_USER" | cut -d: -f6 || true)"
    RUSTUP_HOME="$BUILD_ROOT/rustup" CARGO_HOME="$BUILD_ROOT/cargo"
    PATH="$BUILD_ROOT/cargo/bin:/usr/local/bin:/usr/bin"
    CARGO_BUILD_JOBS="$BUILD_CPUS" JOBS="$BUILD_CPUS"
)
# The build user's commands run at the lowest CPU and I/O priority, on at most
# BUILD_CPUS CPUs, like the builds.
as_user() { runuser -u "$BUILD_USER" -- nice -n 19 ionice -c 3 env "${USER_ENV[@]}" "$@"; }

# Downloads $1 to $2 unless it is there, and checks its SHA-256 $3.
fetch() {
    local url=$1 dest=$2 sha=$3
    if [ -f "$dest" ] && echo "$sha  $dest" | sha256sum -c --quiet - 2>/dev/null; then
        return
    fi
    as_user curl --proto '=https' --tlsv1.2 -fsSL -o "$dest.part" "$url"
    echo "$sha  $dest.part" | sha256sum -c --quiet - || die "$url does not match its pinned hash"
    mv "$dest.part" "$dest"
}

install_packages() {
    log "system packages"
    pacman -S --needed --noconfirm "${PACKAGES[@]}"
    # Wine's package registers Wine for every Windows executable. The builds
    # call wine explicitly, so this mask keeps it unregistered (systemd-binfmt
    # reads /etc/binfmt.d before /usr/lib/binfmt.d).
    if [ ! -e /etc/binfmt.d/wine.conf ]; then
        ln -s /dev/null /etc/binfmt.d/wine.conf
    fi
    if [ -e /proc/sys/fs/binfmt_misc/DOSWin ]; then
        echo -1 >/proc/sys/fs/binfmt_misc/DOSWin
    fi
}

make_dirs() {
    log "user $BUILD_USER and $BUILD_ROOT"
    if ! id "$BUILD_USER" >/dev/null 2>&1; then
        useradd --create-home --user-group --shell /bin/bash "$BUILD_USER"
        USER_ENV[0]="HOME=$(getent passwd "$BUILD_USER" | cut -d: -f6)"
    fi
    install -d -o "$BUILD_USER" -g "$BUILD_USER" "$BUILD_ROOT"
    local d
    for d in builds src target toolchains toolchains/appimage sdk; do
        install -d -o "$BUILD_USER" -g "$BUILD_USER" "$BUILD_ROOT/$d"
    done
    # The sysroots and libraries are made by root and only read by the builds.
    install -d -o root -g root -m 0755 "$SYSROOTS"
}

install_rust() {
    log "rustup, the toolchain of rust-toolchain.toml, cargo-xwin, cargo-zigbuild, zig, rcodesign"
    if [ ! -x "$BUILD_ROOT/cargo/bin/rustup" ]; then
        local tmp
        tmp=$(as_user mktemp -d "$BUILD_ROOT/toolchains/rustup-init.XXXXXX")
        as_user curl --proto '=https' --tlsv1.2 -fsSL -o "$tmp/rustup-init" "$RUSTUP_INIT"
        local sha
        sha=$(curl --proto '=https' --tlsv1.2 -fsSL "$RUSTUP_INIT.sha256" | cut -d' ' -f1)
        echo "$sha  $tmp/rustup-init" | sha256sum -c --quiet - || die "rustup-init does not match its hash"
        chmod +x "$tmp/rustup-init"
        as_user "$tmp/rustup-init" -y --quiet --no-modify-path --profile minimal --default-toolchain none
        rm -rf "$tmp"
    fi
    # build.sh installs the toolchain and its targets too, after a bump.
    (cd "$project" && as_user rustup toolchain install)
    (cd "$project" && as_user cargo install --locked --quiet --version "$CARGO_XWIN_VERSION" cargo-xwin)
    (cd "$project" && as_user cargo install --locked --quiet --version "$CARGO_ZIGBUILD_VERSION" cargo-zigbuild)
    (cd "$project" && as_user cargo install --locked --quiet --version "$APPLE_CODESIGN_VERSION" apple-codesign)
}

install_zig() {
    local dir="$TOOLS/zig" want="$ZIG_URL $ZIG_SHA256"
    if [ "$(cat "$dir/.zig" 2>/dev/null)" = "$want" ]; then
        return
    fi
    log "zig"
    fetch "$ZIG_URL" "$TOOLS/zig.tar.xz" "$ZIG_SHA256"
    as_user rm -rf "$dir"
    as_user mkdir "$dir"
    as_user tar -xJf "$TOOLS/zig.tar.xz" -C "$dir" --strip-components=1
    rm -f "$TOOLS/zig.tar.xz"
    as_user sh -c "printf '%s\n' '$want' >'$dir/.zig'"
}

install_appimage_tools() {
    log "appimagetool and the AppImage runtimes"
    local dir="$TOOLS/appimage"
    fetch "$APPIMAGETOOL_URL" "$dir/appimagetool-x86_64.AppImage" "$APPIMAGETOOL_SHA256"
    chmod +x "$dir/appimagetool-x86_64.AppImage"
    fetch "$RUNTIME_URL/runtime-x86_64" "$dir/runtime-x86_64" "$RUNTIME_X86_64_SHA256"
    fetch "$RUNTIME_URL/runtime-aarch64" "$dir/runtime-aarch64" "$RUNTIME_AARCH64_SHA256"
}

# Turns the absolute symlinks of a sysroot into relative ones, so that they
# resolve inside it.
relative_links() {
    local root=$1 link target
    find "$root" -type l -lname '/*' -print0 | while IFS= read -r -d '' link; do
        target=$(readlink "$link")
        ln -sfn "$(realpath -m --relative-to="$(dirname "$link")" "$root$target")" "$link"
    done
}

# The libraries LINUX_LIBS for x86_64 in $1/link: copies of this host's.
linux_libs_x86_64() {
    local dir=$1 want
    want="arch $LINUX_LIBS $(pacman -Q libxcb libxkbcommon libxkbcommon-x11 | tr '\n' ' ')"
    if [ "$(cat "$dir/.libs" 2>/dev/null)" = "$want" ]; then
        return
    fi
    log "libraries $dir (Arch Linux x86_64)"
    rm -rf "$dir.tmp"
    mkdir -p "$dir.tmp/link"
    local lib
    for lib in $LINUX_LIBS; do
        cp -L "/usr/lib/$lib" "$dir.tmp/link/$lib"
        ln -s "$lib" "$dir.tmp/link/${lib%%.so*}.so"
    done
    printf '%s\n' "$want" >"$dir.tmp/.libs"
    rm -rf "$dir"
    mv "$dir.tmp" "$dir"
}

# The shared libraries of ALARM_PACKAGES for arm64 in $1/usr/lib, with
# $1/link holding LINUX_LIBS. Every package is checked against the signature
# of Arch Linux ARM's key in the repository database.
linux_libs_arm64() {
    local dir=$1
    local want="alarm $ALARM_REPO $ALARM_PACKAGES $LINUX_LIBS"
    if [ "$(cat "$dir/.libs" 2>/dev/null)" = "$want" ]; then
        return
    fi
    log "libraries $dir (Arch Linux ARM aarch64)"
    local tmp="$SYSROOTS/.alarm-download"
    rm -rf "$tmp" "$dir.tmp"
    mkdir -p "$dir.tmp" "$tmp"
    install -d -m 0700 "$tmp/gnupg"
    curl --proto '=https' --tlsv1.2 -fsSL -o "$tmp/key.asc" \
        "https://keyserver.ubuntu.com/pks/lookup?op=get&options=mr&search=0x$ALARM_KEY"
    gpg --homedir "$tmp/gnupg" --batch --quiet --import "$tmp/key.asc" 2>/dev/null
    gpg --homedir "$tmp/gnupg" --batch --with-colons --list-keys "$ALARM_KEY" |
        grep -q "^fpr:::::::::$ALARM_KEY:$" || die "the key server did not give the key $ALARM_KEY"
    gpg --homedir "$tmp/gnupg" --batch --export "$ALARM_KEY" >"$tmp/alarm.gpg"

    python3 -I - "$tmp" "$dir.tmp" "$ALARM_REPO" "$ALARM_KEY" $ALARM_PACKAGES <<'EOF'
import base64, hashlib, os, subprocess, sys, tarfile, urllib.request

tmp, root, repo, key, *wanted = sys.argv[1:]

def fetch(url):
    with urllib.request.urlopen(url) as response:
        return response.read()

dbs = {}
for item in wanted:
    section, name = item.split("/")
    if section not in dbs:
        path = os.path.join(tmp, section + ".db")
        open(path, "wb").write(fetch(f"{repo}/{section}/{section}.db"))
        entries = {}
        with tarfile.open(path) as db:
            for member in db.getmembers():
                if member.name.endswith("/desc"):
                    fields, field = {}, None
                    for line in db.extractfile(member).read().decode().splitlines():
                        if line.startswith("%") and line.endswith("%"):
                            field = line.strip("%")
                        elif line:
                            fields[field] = line
                    entries[fields["NAME"]] = fields
        dbs[section] = entries
    p = dbs[section].get(name) or sys.exit(f"{item} is not in the repository")
    data = fetch(f"{repo}/{section}/{p['FILENAME']}")
    if hashlib.sha256(data).hexdigest() != p["SHA256SUM"]:
        sys.exit(f"{name}: the package does not match the database")
    pkg = os.path.join(tmp, p["FILENAME"])
    sig = pkg + ".sig"
    open(pkg, "wb").write(data)
    open(sig, "wb").write(base64.b64decode(p["PGPSIG"]))
    # VALIDSIG ends with the fingerprint of the primary key.
    status = subprocess.run(["gpgv", "--keyring", os.path.join(tmp, "alarm.gpg"),
                             "--status-fd", "1", sig, pkg], capture_output=True, text=True).stdout
    if not any(l.startswith("[GNUPG:] VALIDSIG ") and l.split()[-1] == key
               for l in status.splitlines()):
        sys.exit(f"{name}: the package is not signed by Arch Linux ARM")
    listing = subprocess.run(["bsdtar", "-tf", pkg], capture_output=True, text=True,
                             check=True).stdout.splitlines()
    if not any(n.startswith("usr/lib/") and ".so" in n for n in listing):
        sys.exit(f"{name}: the package has no shared library")
    subprocess.run(["bsdtar", "-xf", pkg, "-C", root, "--include", "usr/lib/*.so*"], check=True)
    print(f"   {name} {p['VERSION']}")
EOF
    rm -rf "$tmp"
    ln -s usr/lib "$dir.tmp/lib"
    mkdir "$dir.tmp/link"
    local lib
    for lib in $LINUX_LIBS; do
        [ -e "$dir.tmp/usr/lib/$lib" ] || die "$lib is not in ALARM_PACKAGES"
        ln -s "../usr/lib/$lib" "$dir.tmp/link/${lib%%.so*}.so"
    done
    printf '%s\n' "$want" >"$dir.tmp/.libs"
    rm -rf "$dir"
    mv "$dir.tmp" "$dir"
}

# A FreeBSD sysroot in $1: base.txz of the release and the packages that
# provide FREEBSD_LIBS, with what they need in turn.
freebsd_sysroot() {
    local dir=$1
    local want="freebsd $FREEBSD_RELEASE $FREEBSD_PKG_REPO $FREEBSD_LIBS"
    if [ "$(cat "$dir/.sysroot" 2>/dev/null)" = "$want" ]; then
        return
    fi
    log "sysroot $dir (FreeBSD $FREEBSD_RELEASE)"
    local tmp="$SYSROOTS/.freebsd-download"
    rm -rf "$tmp" "$dir.tmp"
    mkdir -p "$tmp" "$dir.tmp"
    curl --proto '=https' --tlsv1.2 -fsSL -o "$tmp/base.txz" \
        "https://download.freebsd.org/releases/amd64/$FREEBSD_RELEASE/base.txz"
    echo "$FREEBSD_BASE_SHA256  $tmp/base.txz" | sha256sum -c --quiet - ||
        die "base.txz does not match its pinned hash"
    # Without FreeBSD's file flags: Linux would make schg files immutable.
    bsdtar -xf "$tmp/base.txz" -C "$dir.tmp" --no-fflags --no-acls --no-xattrs \
        ./lib ./usr/lib ./usr/include ./usr/libdata ./usr/share/keys/pkg

    # The package catalog is signed with FreeBSD's key, whose fingerprint
    # base.txz carries; every package is checked against the catalog.
    curl --proto '=https' --tlsv1.2 -fsSL -o "$tmp/packagesite.pkg" "$FREEBSD_PKG_REPO/packagesite.pkg"
    bsdtar -xf "$tmp/packagesite.pkg" -C "$tmp"
    local fingerprint
    fingerprint=$(sha256sum "$tmp/packagesite.yaml.pub" | cut -d' ' -f1)
    [ "$fingerprint" = "$FREEBSD_PKG_FINGERPRINT" ] || die "the package catalog has an unknown key"
    grep -qx "fingerprint: \"$fingerprint\"" "$dir.tmp/usr/share/keys/pkg/trusted/"* ||
        die "base.txz does not trust the key of the package catalog"
    sha256sum "$tmp/packagesite.yaml" | cut -d' ' -f1 | tr -d '\n' |
        openssl dgst -sha256 -verify "$tmp/packagesite.yaml.pub" \
            -signature "$tmp/packagesite.yaml.sig" >/dev/null ||
        die "the signature of the package catalog is wrong"

    python3 -I - "$tmp" "$dir.tmp" "$FREEBSD_PKG_REPO" $FREEBSD_LIBS <<'EOF'
import hashlib, json, os, subprocess, sys, urllib.request

tmp, root, repo, *wanted = sys.argv[1:]
packages = [json.loads(line) for line in open(os.path.join(tmp, "packagesite.yaml"))]
provider = {}
for p in packages:
    for lib in p.get("shlibs_provided", []):
        provider.setdefault(lib, p)

def in_base(lib):
    return any(os.path.exists(os.path.join(root, d, lib)) for d in ("lib", "usr/lib"))

# pkg's checksum: BLAKE2b-512 of the file, in its own LSB-first base32.
B32 = "ybndrfg8ejkmcpqxot1uwisza345h769"
def pkg_sum(data):
    n = int.from_bytes(hashlib.blake2b(data).digest(), "little")
    return "2$" + "".join(B32[(n >> i) & 31] for i in range(0, 512, 5))

chosen, queue = {}, list(wanted)
while queue:
    lib = queue.pop()
    if in_base(lib):
        continue
    if lib not in provider:
        sys.exit(f"no package provides {lib}")
    p = provider[lib]
    if p["name"] in chosen:
        continue
    chosen[p["name"]] = p
    queue.extend(p.get("shlibs_required", []))

for name, p in sorted(chosen.items()):
    path = os.path.join(tmp, name + ".pkg")
    with urllib.request.urlopen(f"{repo}/{p['repopath']}") as response:
        data = response.read()
    if pkg_sum(data) != p["sum"]:
        sys.exit(f"{name}: the package does not match the catalog")
    open(path, "wb").write(data)
    # Only the libraries, headers and pkg-config files. Package paths are
    # absolute; bsdtar makes them relative to the root.
    listing = subprocess.run(["bsdtar", "-tf", path], capture_output=True, text=True,
                             check=True).stdout.splitlines()
    prefixes = [d for d in ("/usr/local/lib/", "/usr/local/include/", "/usr/local/libdata/")
                if any(n.startswith(d) for n in listing)]
    if prefixes:
        includes = [arg for d in prefixes for arg in ("--include", d + "*")]
        done = subprocess.run(["bsdtar", "-xf", path, "-C", root, "--no-fflags", "--no-acls",
                               "--no-xattrs", *includes], stderr=subprocess.PIPE, text=True)
        errors = [l for l in done.stderr.splitlines() if "Removing leading '/'" not in l]
        if done.returncode != 0 or errors:
            sys.exit(f"{name}: " + "\n".join(errors))
    print(f"   {name} {p['version']}")
EOF
    rm -rf "$tmp"
    relative_links "$dir.tmp"
    printf '%s\n' "$want" >"$dir.tmp/.sysroot"
    rm -rf "$dir"
    mv "$dir.tmp" "$dir"
}

make_sysroots() {
    linux_libs_x86_64 "$SYSROOTS/linux-x86_64-libs"
    linux_libs_arm64 "$SYSROOTS/linux-arm64-libs"
    freebsd_sysroot "$SYSROOTS/bsd-x86_64"
}

# osxcross with the LLVM tools and ld64.lld, once an SDK is in $BUILD_ROOT/sdk.
install_osxcross() {
    local src="$TOOLS/osxcross-src" target="$TOOLS/osxcross"
    log "osxcross"
    if [ ! -d "$src/.git" ]; then
        as_user git clone --quiet "$OSXCROSS_REPO" "$src"
    fi
    if [ "$(as_user git -C "$src" rev-parse HEAD)" != "$OSXCROSS_COMMIT" ]; then
        as_user git -C "$src" fetch --quiet origin
        as_user git -C "$src" checkout --quiet --detach "$OSXCROSS_COMMIT"
    fi

    local sdk
    sdk=$(find "$BUILD_ROOT/sdk" -maxdepth 1 -name 'MacOSX*.sdk.tar.*' | sort -V | tail -n 1)
    if [ -z "$sdk" ]; then
        local image
        image=$(find "$BUILD_ROOT/sdk" -maxdepth 1 \( -name '*.xip' -o -name '*.dmg' \) | sort | tail -n 1)
        if [ -n "$image" ]; then
            log "packaging the SDK of $(basename "$image")"
            local script=gen_sdk_package_tools_dmg.sh
            case $image in *.xip) script=gen_sdk_package_pbzx.sh ;; esac
            (cd "$src" && as_user "./tools/$script" "$image")
            as_user sh -c "mv '$src'/MacOSX*.sdk.tar.* '$BUILD_ROOT/sdk/'"
            sdk=$(find "$BUILD_ROOT/sdk" -maxdepth 1 -name 'MacOSX*.sdk.tar.*' | sort -V | tail -n 1)
        fi
    fi
    if [ -z "$sdk" ]; then
        echo "   no macOS SDK in $BUILD_ROOT/sdk: macOS is skipped until one is there (see RELEASE.md)"
        return
    fi

    local want
    want="$OSXCROSS_COMMIT $(basename "$sdk") $(sha256sum "$sdk" | cut -d' ' -f1)"
    if [ "$(cat "$target/.osxcross" 2>/dev/null)" = "$want" ]; then
        return
    fi
    log "building osxcross with $(basename "$sdk")"
    as_user sh -c "rm -f '$src'/tarballs/MacOSX*.sdk.tar.* && cp '$sdk' '$src/tarballs/'"
    as_user rm -rf "$target"
    (cd "$src" && as_user env UNATTENDED=1 BUILD_FLAVOR=llvm TARGET_DIR="$target" \
        ENABLE_ARCHS="arm64 x86_64" ./build.sh)
    as_user sh -c "printf '%s\n' '$want' > '$target/.osxcross'"
}

# A root command that starts a build as $BUILD_USER, at the lowest priority
# and within the CPU and memory limits, so that the services of the server
# always come first.
install_command() {
    log "/usr/local/sbin/launcher-build ($BUILD_CPUS CPUs, $BUILD_MEMORY GiB)"
    cat >/usr/local/sbin/launcher-build <<EOF
#!/bin/sh
# Made by $here/setup.sh. Starts $project/server/build.sh as $BUILD_USER.
# Stop a running build with: systemctl stop launcher-build
exec systemd-run --quiet --wait --pipe --collect --unit=launcher-build \\
    --uid=$BUILD_USER --gid=$BUILD_USER --working-directory=$project \\
    --property=Nice=19 --property=CPUSchedulingPolicy=batch \\
    --property=IOSchedulingClass=idle --property=CPUWeight=idle \\
    --property=CPUQuota=$((BUILD_CPUS * 100))% --property=IOWeight=10 \\
    --property=MemoryHigh=$((BUILD_MEMORY * 9 / 10))G --property=MemoryMax=${BUILD_MEMORY}G \\
    --property=MemorySwapMax=0 \\
    --setenv=HOME=$(getent passwd "$BUILD_USER" | cut -d: -f6) --setenv=USER=$BUILD_USER \\
    --setenv=BUILD_ROOT=$BUILD_ROOT \\
    -- $project/server/build.sh "\$@"
EOF
    chmod 0755 /usr/local/sbin/launcher-build
}

install_packages
make_dirs
install_rust
install_zig
install_appimage_tools
make_sysroots
install_osxcross
install_command

log "done"
du -sh "$BUILD_ROOT"/{rustup,cargo,toolchains,sysroots} 2>/dev/null || true
