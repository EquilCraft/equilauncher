# Deps

Rules:
- Use the latest stable version of every library.
- On an update, change every occurrence in one commit: root `[workspace.dependencies]`, `prestarter/Cargo.toml`, both `Cargo.lock` files (the root one and `prestarter/Cargo.lock`, both tracked) and this file.
- Libraries marked P are also used in prestarter/. They must have the same version and features in both workspaces.
- After an update, run the checks in both workspaces.
- Only well-established crates: high download counts, or a major official maintainer.
- The Zed crates share one rev. On a bump:
  - re-copy Zed's `[patch.crates-io]` entries for crates that are in our graph, into the root `Cargo.toml` and into `templates/launcher/Cargo.toml`;
  - keep the toolchain at or above Zed's, in the root `rust-toolchain.toml` and in `templates/launcher/rust-toolchain.toml`;
  - if `gpui_windows`'s `build.rs` or shaders changed, regenerate `cross/gpui-windows` with `cross/gpui-windows/shaders.sh generate` on Linux with Wine (the test `server_build` fails until then).
- `url` reaches the prestarter through equil-format, so it is not a direct dependency there.
- The launcher template (`templates/launcher`) takes this repository's crates only by path (`equilauncher/crates/...`); it pins no crate version of its own.
- The prestarter stays a separate workspace, because GPUI's pins (e.g. `unicode-properties =0.1.3`) conflict with egui.

Rust 1.100.0 (Zed needs ≥1.100.0)

Zed `github.com/EquilCraft/zed`, rev `65f07878a6d3f381b36384d7633f833acf2be54f`: gpui, gpui_platform, gpui_tokio. The rev is the fork's branch `equilcraft`: upstream `main` at `0ad6d70f1b` (2026-12-03) plus two commits, each also on a branch of its own for an upstream pull request: `gpui-apple-cross-compile` (`gpui_apple` builds for macOS on a Linux host with `runtime_shaders`) and `gpui-freebsd` (gpui exports the priority queue and the Wayland layer-shell types on FreeBSD, which `gpui_linux` needs to compile there). Go back to `github.com/zed-industries/zed` once upstream has both. equil-ui turns on gpui_platform's `runtime_shaders` for macOS only: the launcher compiles its Metal shaders when it starts, because Xcode's `metal` tool does not run on the Linux build server.

gpui's `test-support` feature is an equil-ui dev-dependency only (`#[gpui::test]`, `TestAppContext`); normal and release builds do not enable it. It adds, on every platform, atomic, convert_case 0.11.0 (a second version, next to 0.10.0), fixedbitset, futures-concurrency, pollster 0.2.5 (a second version, next to 0.4.0), postage and proptest (with proptest-macro, quick-error, rand_xorshift, rusty-fork, unarray and wait-timeout). It also adds core_detect everywhere but on x86_64 Linux and x86_64 FreeBSD; bit-set, bit-vec, crossbeam-queue, futures-lite and thiserror 1.0.69 with thiserror-impl (a second version, next to 2.0.21) on Windows and macOS; and static_assertions on macOS. proptest's chacha20, rand 0.10 and rand_core 0.10 are not new: object_store (equil-publisher) brings them on every platform.

Patches, `github.com/zed-industries/<name>` unless noted:
- async-task `github.com/smol-rs/async-task` 41fd3359c75e221bd8b187a8ee361aa309c1714c
- async-process 0b6d6713570af61806e1e5cb40e0f757cb93fd9d
- calloop 3759371fee14c40066d64777e2a36b6ffcc22590
- khronos-egl 42214b36347b108fd9630ca6254b96dde59e04fe

crates.io:
```
anyhow 1.0.104 P
axum 0.8.9
base64 0.23.1
blake3 1.8.7 P
clap 4.6.8 P
dirs 7.0.0 P
ed25519-dalek 3.0.0
eframe 0.37.0 (prestarter only)
fluent-bundle 0.16.0
futures 0.3.34
getrandom 0.4.3
image 0.25.10
keyring 4.2.0
ksni 0.3.7 (linux, freebsd)
notify 8.2.2
object_store 0.14.2
open 5.4.5
rayon 1.12.0
reflink-copy 0.1.33
reqwest 0.13.5 P
serde 1.0.229
serde_json 1.0.154
sysinfo 0.40.4
thiserror 2.0.21 P
time 0.3.55
tokio 1.54.1 P
toml 1.2.1
tower-http 0.7.1
tracing 0.1.44 P
tracing-appender 0.2.5 P
tracing-subscriber 0.3.23 P
tray-icon 0.26.1 (windows, macos)
unic-langid 0.9.6
url 2.5.8
uuid 1.29.3
walkdir 2.5.0
insta 1.49.0 (dev)
tempfile 3.27.0 (dev) P
```

CI tools (GitHub Actions):
```
actions/checkout v5
Swatinem/rust-cache v2
vmactions/freebsd-vm v1
@redocly/cli 2.79.0 (npx, OpenAPI lint)
```

CI tools of the launcher template (`templates/launcher` release workflows):
```
actions/checkout v5 (GitHub), v4 (Gitea)
actions/upload-artifact v7 (GitHub), v4 (Gitea)
actions/download-artifact v8 (GitHub), v4 (Gitea)
Swatinem/rust-cache v2
vmactions/freebsd-vm v1 (GitHub)
linuxdeploy continuous (AppImage, from GitHub releases)
linuxdeploy-plugin-appimage continuous (AppImage, from GitHub releases)
```

Server build of the launcher template (`templates/launcher/server`), set in `setup.sh`:
```
rustup-init, current (static.rust-lang.org, checked against its published sha256)
cargo-xwin 0.24.2 (MSVC CRT and Windows SDK from Microsoft at build time)
cargo-zigbuild 0.24.1 (Linux x86_64 and arm64, glibc 2.17 set in build.sh)
zig 0.17.1 (ziglang.org tarball, sha256 pinned)
apple-codesign 0.29.0 (rcodesign)
appimagetool 1.9.1 (AppImage/appimagetool releases)
type2-runtime 20251108 (AppImage/type2-runtime releases, x86_64 and aarch64)
osxcross 088591f2d9551adb97133a09a37c119eb8ead99d (BUILD_FLAVOR=llvm)
libxcb, libxkbcommon, libxkbcommon-x11 (Linux link libraries: the host's Arch packages for x86_64; Arch Linux ARM aarch64 packages, with glibc, libgcc, libxau and libxdmcp for the qemu checks, signed by key 68B3537F39A313B3E574D06777193F152BDBE6A6)
FreeBSD 14.4-RELEASE base.txz and pkg FreeBSD:14:amd64/quarterly (sysroot of bsd-x86_64)
```

Windows shaders (`cross/gpui-windows/shaders.sh`):
```
Microsoft.Windows.SDK.CPP 10.0.28000.3231 (NuGet; fxc.exe and d3dcompiler_47.dll, run with Wine)
```
