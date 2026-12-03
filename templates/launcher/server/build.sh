#!/bin/bash
# Builds the launcher and the prestarter for every platform on a Linux server
# prepared by server/setup.sh, packages them like the release workflows do and
# prints the `equil-publisher publish-launcher` command for the result. See
# "Building on a server" in RELEASE.md.
#
# Run it as the build user, usually through `launcher-build` as root, which
# caps its CPU and memory use:
#
#   launcher-build [--only PLATFORM,...] [--build N]
#
# --only    build only these platforms (default: all of them)
# --build   the build number, EQUIL_BUILD; it must be larger than the last
#           one (default: the last one plus one)
set -euo pipefail

# As in the env block of the release workflows. If you rename a binary,
# change the variable too.
LAUNCHER_BIN=launcher
PRESTARTER_BIN=prestarter
# The bundle identifier of the macOS app. Change it to your own.
BUNDLE_ID=com.example.launcher

PLATFORMS="linux-x86_64 linux-arm64 windows-x86_64 bsd-x86_64 macos-arm64 macos-x86_64"

# The oldest glibc the Linux programs run on: zig links them against the
# symbols of this version. 2.17 is the oldest that Rust supports.
LINUX_GLIBC=2.17

BUILD_ROOT=${BUILD_ROOT:-/srv/launcher-build}
here=$(cd "$(dirname "$0")" && pwd)
project=$(dirname "$here")

die() {
    printf 'build.sh: %s\n' "$*" >&2
    exit 1
}
log() { printf '\n== %s\n' "$*"; }

only=$PLATFORMS
number=
while [ $# -gt 0 ]; do
    case $1 in
    --only)
        only=${2:?--only needs a list}
        only=${only//,/ }
        shift 2
        ;;
    --build)
        number=${2:?--build needs a number}
        shift 2
        ;;
    -h | --help)
        sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'
        exit 0
        ;;
    *) die "unknown argument: $1" ;;
    esac
done
for p in $only; do
    case " $PLATFORMS " in *" $p "*) ;; *) die "unknown platform: $p (known: $PLATFORMS)" ;; esac
done

[ "$(id -u)" -ne 0 ] || die "do not build as root; run launcher-build, or this script as the build user"
[ -d "$BUILD_ROOT/sysroots" ] || die "$BUILD_ROOT is not set up; run server/setup.sh as root first"

export RUSTUP_HOME="$BUILD_ROOT/rustup" CARGO_HOME="$BUILD_ROOT/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
export CARGO_TERM_COLOR=never
TOOLS="$BUILD_ROOT/toolchains"
SYSROOTS="$BUILD_ROOT/sysroots"
name=$(basename "$project")

# One build at a time; the number only grows.
exec 9>"$BUILD_ROOT/build.lock"
flock -n 9 || die "another build is running"
last=$(cat "$BUILD_ROOT/build-number" 2>/dev/null || echo 0)
number=${number:-$((last + 1))}
case $number in '' | *[!0-9]*) die "the build number must be a whole number" ;; esac
[ "$number" -gt "$last" ] || die "the build number must be larger than the last one, $last"
out="$BUILD_ROOT/builds/$number"
[ ! -e "$out" ] || die "$out exists already"
mkdir -p "$out"
echo "$number" >"$BUILD_ROOT/build-number"
export EQUIL_BUILD=$number

exec > >(tee -a "$out/build.log") 2>&1
log "build $number of $project into $out"
cd "$project"
{
    echo "build: $number"
    echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "project: $project $(git rev-parse HEAD 2>/dev/null || echo '(not git)')"
    echo "equilauncher: $(git -C equilauncher rev-parse HEAD 2>/dev/null || echo '(not git)')"
    echo "toolchain: $(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)"
} >"$out/BUILD-INFO"

# Wrappers that point clang at the FreeBSD sysroot; cc, cmake and rustc call
# them. The names end in -clang: rustc picks the arguments it passes by the name.
wrappers="$TOOLS/wrappers"
mkdir -p "$wrappers"
wrapper() {
    local file="$wrappers/$1" body=$2
    printf '#!/bin/sh\nexec %s "$@"\n' "$body" >"$file.tmp"
    chmod +x "$file.tmp"
    mv "$file.tmp" "$file"
}

triple_of() {
    case $1 in
    linux-x86_64) echo x86_64-unknown-linux-gnu ;;
    linux-arm64) echo aarch64-unknown-linux-gnu ;;
    windows-x86_64) echo x86_64-pc-windows-msvc ;;
    bsd-x86_64) echo x86_64-unknown-freebsd ;;
    macos-arm64) echo aarch64-apple-darwin ;;
    macos-x86_64) echo x86_64-apple-darwin ;;
    esac
}

# The cargo environment of a platform, in the current (sub)shell.
setup_env() {
    local platform=$1 triple=$2
    local t=${triple//-/_}
    local T=${t^^}
    case $platform in
    linux-*)
        # cargo-zigbuild compiles C with zig and links with it against the
        # glibc LINUX_GLIBC; the libraries of LINUX_LIBS (setup.sh) are linked
        # by soname. These copies were built for a newer glibc than the
        # programs: what they need themselves is left to the system's copies
        # (--allow-shlib-undefined), and the programs' own symbols are still
        # checked. The other libraries of this host stay out: pkg-config finds
        # nothing, so freetype is built from source, and fontconfig is opened
        # at run time, as the launcher does with the other libraries.
        export PATH="$TOOLS/zig:$PATH" ZIG_GLOBAL_CACHE_DIR="$BUILD_ROOT/target/zig-cache"
        export "CARGO_TARGET_${T}_RUSTFLAGS=-L native=$SYSROOTS/$platform-libs/link -C link-arg=-Wl,--allow-shlib-undefined"
        export "PKG_CONFIG_LIBDIR_$t=$SYSROOTS/$platform-libs/pkgconfig" RUST_FONTCONFIG_DLOPEN=1
        ;;
    bsd-*)
        local sysroot="$SYSROOTS/$platform" bsd=x86_64-unknown-freebsd14
        wrapper "$bsd-clang" "clang --target=$bsd --sysroot=$sysroot -I$sysroot/usr/local/include"
        wrapper "$bsd-clang++" "clang++ --target=$bsd --sysroot=$sysroot -I$sysroot/usr/local/include"
        wrapper "$bsd-lld-clang" "clang --target=$bsd --sysroot=$sysroot -fuse-ld=lld -L$sysroot/usr/local/lib"
        export "CC_$t=$wrappers/$bsd-clang" "CXX_$t=$wrappers/$bsd-clang++" "AR_$t=llvm-ar"
        export "CARGO_TARGET_${T}_LINKER=$wrappers/$bsd-lld-clang"
        export "PKG_CONFIG_SYSROOT_DIR_$t=$sysroot"
        export "PKG_CONFIG_LIBDIR_$t=$sysroot/usr/local/libdata/pkgconfig:$sysroot/usr/libdata/pkgconfig"
        ;;
    windows-*)
        export XWIN_CACHE_DIR="$TOOLS/xwin"
        # gpui_windows takes its shaders precompiled: fxc.exe only runs on Windows.
        GPUI_SHADERS_BYTES=$(equilauncher/cross/gpui-windows/shaders.sh check "$project/Cargo.toml")
        export GPUI_SHADERS_BYTES
        ;;
    macos-*)
        export PATH="$TOOLS/osxcross/bin:$PATH"
        local arch=${triple%%-*} cc
        cc=$(cd "$TOOLS/osxcross/bin" && ls "$arch"-apple-darwin*-clang arm64-apple-darwin*-clang 2>/dev/null |
            grep "^${arch/aarch64/arm64}-\|^$arch-" | head -n 1 || true)
        [ -n "$cc" ] || die "osxcross has no clang for $arch"
        export "CC_$t=$cc" "CXX_$t=${cc}++" "AR_$t=llvm-ar"
        export "CARGO_TARGET_${T}_LINKER=$cc"
        ;;
    esac
}

# Why a platform cannot be built here, if it cannot.
missing() {
    case $1 in
    linux-*)
        if [ ! -f "$SYSROOTS/$1-libs/.libs" ] || [ ! -x "$TOOLS/zig/zig" ] || ! command -v cargo-zigbuild >/dev/null; then
            echo "zig, cargo-zigbuild or $SYSROOTS/$1-libs is missing; run server/setup.sh"
        fi
        ;;
    bsd-*) [ -f "$SYSROOTS/$1/.sysroot" ] || echo "no sysroot in $SYSROOTS/$1; run server/setup.sh" ;;
    windows-*) command -v cargo-xwin >/dev/null || echo "cargo-xwin is missing; run server/setup.sh" ;;
    macos-*) [ -f "$TOOLS/osxcross/.osxcross" ] || echo "no macOS SDK yet; see RELEASE.md, then run server/setup.sh" ;;
    esac
}

cargo_build() {
    local platform=$1 triple=$2 manifest=$3 dir=$4
    local cmd=(cargo build)
    case $platform in
    windows-*) cmd=(cargo xwin build) ;;
    linux-*)
        cmd=(cargo zigbuild)
        triple="$triple.$LINUX_GLIBC"
        ;;
    esac
    "${cmd[@]}" --release --target "$triple" --manifest-path "$manifest" --target-dir "$dir"
}

needed() { llvm-readelf -d "$1" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p'; }

# The newest symbol version that $1 needs of each library, such as
# "libc.so.6 GLIBC_2.17": the oldest release of the library it runs with.
newest_versions() {
    llvm-readelf -V "$1" | awk '/ File: / { f = $5 } / Name: / && f { print f, $3 }' |
        sort -k1,1 -k2,2V | awk '{ v[$1] = $2 } END { for (f in v) printf "%s %s, ", f, v[f] }' |
        sed 's/, $//'
}

# An AppImage of $1 (the program in $dist) for the arch $2. It carries no
# libraries: the program needs only glibc and LINUX_LIBS of the system, and
# copies of this host's libraries would need this host's newer glibc.
appimage() {
    local bin=$1 arch=$2 work
    work=$(mktemp -d "$BUILD_ROOT/target/appimage.XXXXXX")
    local app="$work/AppDir"
    mkdir -p "$app/usr/bin" "$app/usr/share/applications"
    cp "$dist/$bin" "$app/usr/bin/$bin"
    printf '%s\n' '[Desktop Entry]' 'Type=Application' "Name=$bin" "Exec=$bin" \
        "Icon=$bin" 'Categories=Game;' >"$app/usr/share/applications/$bin.desktop"
    ln -s "usr/share/applications/$bin.desktop" "$app/$bin.desktop"
    cp branding/tray.png "$app/$bin.png"
    ln -s "$bin.png" "$app/.DirIcon"
    ln -s "usr/bin/$bin" "$app/AppRun"
    # appimagetool is an AppImage too; it unpacks itself into TMPDIR.
    ARCH=$arch APPIMAGE_EXTRACT_AND_RUN=1 NO_APPSTREAM=1 TMPDIR="$work" \
        "$TOOLS/appimage/appimagetool-x86_64.AppImage" --no-appstream \
        --runtime-file "$TOOLS/appimage/runtime-$arch" "$app" "$dist/$bin.AppImage" >"$work/appimagetool.log" 2>&1 ||
        {
            cat "$work/appimagetool.log"
            die "appimagetool failed for $bin"
        }
    rm -rf "$work"
}

# The prestarter as a macOS app, zipped (the app keeps the executable bit).
macos_app() {
    local work
    work=$(mktemp -d "$BUILD_ROOT/target/app.XXXXXX")
    local app="$work/$PRESTARTER_BIN.app"
    mkdir -p "$app/Contents/MacOS"
    cp "$dist/$PRESTARTER_BIN" "$app/Contents/MacOS/$PRESTARTER_BIN"
    cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>$PRESTARTER_BIN</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleName</key><string>$PRESTARTER_BIN</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$EQUIL_BUILD</string>
  <key>CFBundleShortVersionString</key><string>$EQUIL_BUILD</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
    (cd "$work" && bsdtar --format zip -cf "$dist/$PRESTARTER_BIN.app.zip" "$PRESTARTER_BIN.app")
    rm -rf "$work"
}

# Checks a Linux program: it needs nothing but glibc and LINUX_LIBS, no glibc
# newer than LINUX_GLIBC, and it loads with every symbol resolved, as `ldd -r`
# checks: x86_64 with the libraries of this host, arm64 with those of Arch
# Linux ARM under qemu.
check_linux() {
    local file=$1 platform=$2 libs="$SYSROOTS/$2-libs" lib
    local allowed=" ld-linux-x86-64.so.2 ld-linux-aarch64.so.1 libc.so.6 libm.so.6 libdl.so.2
        libpthread.so.0 librt.so.1 libutil.so.1 libgcc_s.so.1 "
    for lib in "$libs"/link/*.so; do
        allowed+="$(llvm-readelf -d "$lib" | sed -n 's/.*(SONAME).*\[\(.*\)\]/\1/p') "
    done
    for lib in $(needed "$file"); do
        case "${allowed//$'\n'/ }" in *" $lib "*) ;; *) die "$(basename "$file") needs $lib" ;; esac
    done
    local glibc
    glibc=$(llvm-readelf -V "$file" | grep -o 'GLIBC_[0-9][0-9.]*' | sort -uV | tail -n 1)
    [ "$(printf '%s\n' "$glibc" "GLIBC_$LINUX_GLIBC" | sort -V | tail -n 1)" = "GLIBC_$LINUX_GLIBC" ] ||
        die "$(basename "$file") needs $glibc, newer than $LINUX_GLIBC"
    local report
    case $platform in
    linux-x86_64)
        report=$(env -i LD_TRACE_LOADED_OBJECTS=1 LD_WARN=yes LD_BIND_NOW=yes \
            /usr/lib/ld-linux-x86-64.so.2 "$file" 2>&1) || true
        ;;
    linux-arm64)
        report=$(env -i qemu-aarch64-static -L "$libs" -E LD_TRACE_LOADED_OBJECTS=1 -E LD_WARN=yes \
            -E LD_BIND_NOW=yes "$libs/usr/lib/ld-linux-aarch64.so.1" "$file" 2>&1) || true
        ;;
    esac
    if grep -E 'not found|undefined symbol|error while loading' <<<"$report"; then
        die "$(basename "$file") does not load"
    fi
    echo "   $(basename "$file") loads; needs $(needed "$file" | tr '\n' ' ')"
    echo "   newest symbol versions: $(newest_versions "$file")"
}

# Starts the Linux launcher: it must get as far as looking for the
# prestarter, which is not installed.
run_linux() {
    local platform=$1 libs="$SYSROOTS/$1-libs" home status=0
    home=$(mktemp -d "$BUILD_ROOT/target/linux-home.XXXXXX")
    case $platform in
    linux-x86_64)
        env -i HOME="$home" TMPDIR="$home" APPIMAGE_EXTRACT_AND_RUN=1 \
            timeout 120 "$dist/$LAUNCHER_BIN.AppImage" >"$home/run.log" 2>&1 || status=$?
        ;;
    linux-arm64)
        env -i HOME="$home" timeout 120 qemu-aarch64-static -L "$libs" \
            "$dist/$LAUNCHER_BIN" >"$home/run.log" 2>&1 || status=$?
        ;;
    esac
    rm -rf "$home"
    # 1: the launcher ran and stopped without a prestarter to start.
    case $status in
    0 | 1) echo "   $LAUNCHER_BIN runs (exit $status)" ;;
    *) die "$LAUNCHER_BIN failed to run (exit $status)" ;;
    esac
}

# Starts the Windows launcher under Wine: it must get as far as looking for
# the prestarter, which is not installed.
check_windows() {
    command -v wine >/dev/null || return 0
    local prefix="$TOOLS/wineprefix" home
    home=$(mktemp -d "$BUILD_ROOT/target/wine-home.XXXXXX")
    local status=0
    timeout 120 env -u DISPLAY -u WAYLAND_DISPLAY WINEPREFIX="$prefix" WINEDEBUG=-all \
        WINEDLLOVERRIDES="mscoree,mshtml=" HOME="$home" \
        wine "$dist/$LAUNCHER_BIN.exe" >"$home/wine.log" 2>&1 || status=$?
    WINEPREFIX="$prefix" wineserver -k 2>/dev/null || true
    rm -rf "$home"
    # 1: the launcher ran and stopped without a prestarter to start.
    case $status in
    0 | 1) echo "   $LAUNCHER_BIN.exe runs under Wine (exit $status)" ;;
    *) die "$LAUNCHER_BIN.exe failed under Wine (exit $status)" ;;
    esac
}

# arm64 binaries do not run without a signature; the linker adds an ad-hoc one.
check_macos() {
    local file
    for file in "$dist/$LAUNCHER_BIN" "$dist/$PRESTARTER_BIN"; do
        rcodesign verify "$file" >/dev/null 2>&1 || die "$(basename "$file") has no valid signature"
    done
    echo "   the code signatures verify"
}

build_platform() {
    local platform=$1 triple
    triple=$(triple_of "$platform")
    local os=${platform%-*} arch=${platform#*-}
    local exe=
    [ "$os" = windows ] && exe=.exe
    dist="$out/release-$platform"
    mkdir -p "$dist"
    local dir="$BUILD_ROOT/target/$name/$platform"

    log "$platform: rust target $triple"
    rustup target add "$triple" >/dev/null
    setup_env "$platform" "$triple"
    cargo_build "$platform" "$triple" Cargo.toml "$dir/launcher"
    cargo_build "$platform" "$triple" prestarter/Cargo.toml "$dir/prestarter"
    cp "$dir/launcher/$triple/release/$LAUNCHER_BIN$exe" "$dist/"
    cp "$dir/prestarter/$triple/release/$PRESTARTER_BIN$exe" "$dist/"

    case $os in
    linux)
        local appimage_arch=$arch
        [ "$arch" = arm64 ] && appimage_arch=aarch64
        check_linux "$dist/$LAUNCHER_BIN" "$platform"
        check_linux "$dist/$PRESTARTER_BIN" "$platform"
        appimage "$LAUNCHER_BIN" "$appimage_arch"
        appimage "$PRESTARTER_BIN" "$appimage_arch"
        run_linux "$platform"
        ;;
    windows) check_windows ;;
    bsd) echo "   needs: $(needed "$dist/$LAUNCHER_BIN" | tr '\n' ' ')" ;;
    macos)
        check_macos
        macos_app
        ;;
    esac
    (cd "$dist" && file -- *)
}

rustup toolchain install >/dev/null
built=
skipped=
failed=
for platform in $only; do
    reason=$(missing "$platform")
    if [ -n "$reason" ]; then
        log "$platform: skipped, $reason"
        skipped="$skipped $platform"
        rm -rf "$out/release-$platform"
        continue
    fi
    # A subshell of its own, with errexit (an `if` would turn it off).
    set +e
    (
        set -e
        build_platform "$platform"
    )
    status=$?
    set -e
    if [ "$status" -eq 0 ]; then
        built="$built $platform"
    else
        log "$platform: FAILED"
        failed="$failed $platform"
        rm -rf "$out/release-$platform"
    fi
done

# The files that players download to install the project.
downloads="$out/downloads"
mkdir -p "$downloads"
for platform in $built; do
    d="$out/release-$platform"
    for f in "$d/$PRESTARTER_BIN" "$d/$PRESTARTER_BIN.exe" "$d/$PRESTARTER_BIN.AppImage" "$d/$PRESTARTER_BIN.app.zip"; do
        [ -f "$f" ] || continue
        base=$(basename "$f")
        cp "$f" "$downloads/$PRESTARTER_BIN-$platform${base#"$PRESTARTER_BIN"}"
    done
done

# The publisher of the same equilauncher, for the command below.
publisher=
if [ -n "$built" ]; then
    log "equil-publisher"
    if cargo install --locked --quiet --path equilauncher/crates/equil-publisher \
        --root "$BUILD_ROOT/target/$name/publisher" --target-dir "$BUILD_ROOT/target/$name/publisher-build"; then
        cp "$BUILD_ROOT/target/$name/publisher/bin/equil-publisher" "$out/equil-publisher"
        publisher="$out/equil-publisher"
    fi
fi

{
    echo "built:${built:- none}"
    echo "skipped:${skipped:- none}"
    echo "failed:${failed:- none}"
} | tee -a "$out/BUILD-INFO"
(cd "$out" && find . -type f ! -name build.log ! -name SHA256SUMS ! -name publish.sh -print0 |
    sort -z | xargs -0 sha256sum >SHA256SUMS)

if [ -n "$built" ]; then
    {
        echo '#!/bin/sh'
        echo "# Publishes build $number. Needs EQUIL_STORAGE, EQUIL_SIGNING_KEY (or the argument"
        echo "# --key-file <file>) and, for an s3:// storage, the AWS_* variables. Nothing"
        echo "# runs this script by itself."
        echo 'set -eu'
        echo "\"${publisher:-equil-publisher}\" publish-launcher \\"
        echo '    --storage "$EQUIL_STORAGE" \'
        echo "    --build $number \\"
        for platform in $built; do
            d="$out/release-$platform"
            os=${platform%-*} arch=${platform#*-}
            for f in "$d"/*; do
                base=$(basename "$f")
                case $base in
                "$LAUNCHER_BIN" | "$LAUNCHER_BIN.exe") kind=launcher ;;
                "$LAUNCHER_BIN.AppImage") kind=launcher_appimage ;;
                "$PRESTARTER_BIN" | "$PRESTARTER_BIN.exe") kind=prestarter ;;
                "$PRESTARTER_BIN.AppImage") kind=prestarter_appimage ;;
                *) continue ;;
                esac
                echo "    --artifact \"$kind:$os:$arch=$f\" \\"
            done
        done
        echo '    "$@"'
    } >"$out/publish.sh"
    chmod +x "$out/publish.sh"
    log "to publish build $number (not done by this script):"
    echo "EQUIL_STORAGE=... EQUIL_SIGNING_KEY=... sh $out/publish.sh"
    echo
    sed -n '/publish-launcher/,$p' "$out/publish.sh"
    if [ -n "$skipped$failed" ]; then
        echo
        echo "WARNING: this release lacks${skipped}${failed}; players there get no update from it."
    fi
fi

[ -z "$failed" ] || die "failed:$failed"
