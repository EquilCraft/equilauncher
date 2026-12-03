# Releasing the launcher

Every push to `main` (and every manual run, `workflow_dispatch`) builds the launcher and the prestarter for each target, packages them, signs them when signing secrets exist, and publishes the release to your storage with `equil-publisher publish-launcher`. The workflow is `.github/workflows/release.yml` for GitHub and `.gitea/workflows/release.yml` for Gitea. They have the same jobs and steps and differ in the versions of the `actions/*` actions, in one extra Gitea-only step, "Install rustup", which installs rustup when the runner image lacks it, and in how FreeBSD is built (see below).

Instead of the workflows, one Linux server of your own can build all six platforms by cross-compiling: see [Building on a server](#building-on-a-server).

## The workflow

The `build` job runs once per target, on its own runner, and the `build-freebsd` job builds FreeBSD:

| Runner label | Target | Platform (`os`/`arch`) |
| --- | --- | --- |
| `windows-latest` | `x86_64-pc-windows-msvc` | `windows`/`x86_64` |
| `macos-latest` | `aarch64-apple-darwin` | `macos`/`arm64` |
| `macos-latest` | `x86_64-apple-darwin` | `macos`/`x86_64` |
| `ubuntu-22.04` | `x86_64-unknown-linux-gnu` | `linux`/`x86_64` |
| `ubuntu-22.04-arm` | `aarch64-unknown-linux-gnu` | `linux`/`arm64` |
| `ubuntu-latest` (GitHub), `freebsd` (Gitea) | the host target of FreeBSD, `x86_64-unknown-freebsd` | `bsd`/`x86_64` |

On GitHub, `build-freebsd` (shown as `build (bsd-x86_64)`) runs on `ubuntu-latest` and builds inside a FreeBSD 14.3 virtual machine with `vmactions/freebsd-vm`. It installs the system libraries with `pkg` and rustup with its installer, builds both programs with `cargo build --release` for the host target, and uploads `release-bsd-x86_64`. It does not package anything: FreeBSD gets the plain binaries. On Gitea there is no such action, so the same job runs on your own runner with the label `freebsd`.

Each run of `build` does this:

1. Checks out the repository with its submodules (`equilauncher/`) and installs the toolchain from `rust-toolchain.toml`.
2. Builds the launcher (`cargo build --release --target <target>`) and the prestarter (the same, with `--manifest-path prestarter/Cargo.toml`).
3. On Linux, packages both programs as AppImages (`launcher.AppImage`, `prestarter.AppImage`) with `linuxdeploy`, which bundles their non-system libraries. The icon is `branding/tray.png`.
4. On macOS, wraps the prestarter in `prestarter.app` (`Contents/MacOS` and an `Info.plist`) and zips it as `prestarter.app.zip`.
5. Signs, as described below, only the steps whose secrets are set.
6. On macOS, checks the signatures: `codesign --verify --strict --verbose=2` on the launcher and the prestarter in `dist/`. The `arm64` build is always checked, because an arm64 binary will not run without a signature; the `x86_64` build only when it was signed.
7. Uploads the files as the workflow artifact `release-<os>-<arch>`.

The `publish` job waits for all `build` jobs and for `build-freebsd`, runs on `ubuntu-22.04`, installs `equil-publisher` from `equilauncher/crates/equil-publisher`, downloads the `release-*` artifacts and calls `publish-launcher` once, with `--build` set to the run number and one `--artifact KIND:OS:ARCH=PATH` for each file. Then it uploads the artifact `prestarter-downloads`.

The names of the programs and the bundle identifier are set in the `env` block at the top of the workflow:

| Variable | Default | Meaning |
| --- | --- | --- |
| `EQUIL_BUILD` | the run number | The build number of the release. The launcher and the prestarter embed it at build time, and `publish-launcher` signs it into the release manifest. It must grow with each run. |
| `LAUNCHER_BIN` | `launcher` | The name of the launcher binary, the `[[bin]]` of the root package. |
| `PRESTARTER_BIN` | `prestarter` | The name of the prestarter binary, the `[[bin]]` of `prestarter/`. |
| `BUNDLE_ID` | `com.example.launcher` | The `CFBundleIdentifier` of the macOS app. Change it to an identifier of your own. |

If you rename a binary, change the variable too.

## Secrets and variables

Set them in the settings of the repository (GitHub: Settings, Secrets and variables, Actions; Gitea: Settings, Actions).

Publishing, required:

| Name | Kind | Meaning |
| --- | --- | --- |
| `EQUIL_STORAGE` | variable | Where to publish: a local directory, or `s3://bucket[/prefix]`. |
| `EQUIL_SIGNING_KEY` | secret | The secret Ed25519 key of the project (made by `equil-publisher keygen`). Its public key goes to `public_keys` of `launcher.toml`. |

Only when `EQUIL_STORAGE` is an `s3://` target. The publisher reads the `AWS_*` values only then; leave them unset for a local directory.

| Name | Kind | Meaning |
| --- | --- | --- |
| `AWS_ACCESS_KEY_ID` | secret | The access key of the S3 storage. |
| `AWS_SECRET_ACCESS_KEY` | secret | The secret key of the S3 storage. |
| `AWS_REGION` | secret | The region of the bucket. Many S3-compatible services want `auto` or any fixed value. |
| `AWS_ENDPOINT` | secret | The endpoint URL of the storage, for S3-compatible services. |

Signing, all optional. A step runs only when its secrets are set; a build without them is unsigned, and the release still succeeds.

| Name | Kind | Used by |
| --- | --- | --- |
| `WINDOWS_CERTIFICATE` | secret | signtool: the code signing certificate as a PFX file, base64-encoded. |
| `WINDOWS_CERTIFICATE_PASSWORD` | secret | signtool: the password of the PFX. |
| `MACOS_CERTIFICATE` | secret | codesign: the Developer ID certificate as a P12 file, base64-encoded. |
| `MACOS_CERTIFICATE_PASSWORD` | secret | codesign: the password of the P12. |
| `MACOS_SIGNING_IDENTITY` | secret | codesign: the identity, for example `Developer ID Application: Name (TEAMID)`. |
| `APPLE_ID` | secret | notarytool: the Apple ID. |
| `APPLE_TEAM_ID` | secret | notarytool: the team ID. |
| `APPLE_APP_PASSWORD` | secret | notarytool: an app-specific password of the Apple ID. |

- Windows: with `WINDOWS_CERTIFICATE`, signtool signs `launcher.exe` and `prestarter.exe` before they are published.
- macOS: with `MACOS_CERTIFICATE` and `MACOS_SIGNING_IDENTITY`, codesign signs the launcher, the prestarter and `prestarter.app` with the hardened runtime. With all of the `APPLE_*` secrets too, the app is notarized with notarytool and stapled before it is zipped. Notarization covers the app only; the bare binaries are signed but cannot be stapled.
- Linux and FreeBSD: nothing is signed. The trust of the launcher rests on the signed release manifest.

What signing buys the player:

- The launcher that the prestarter installs and updates is not downloaded by a browser, so it carries no Mark-of-the-Web (Windows) and no quarantine attribute (macOS). SmartScreen and Gatekeeper therefore check only the prestarter that the player downloads. Sign at least the prestarter; signing the launcher too is still advisable.
- Windows 11 with Smart App Control checks every program it starts, the launcher included, and blocks an unsigned or unknown one. Sign both.
- macOS arm64 binaries do not run without a signature. The linker adds an ad-hoc signature, which is enough to run the launcher the prestarter installs, but not to pass Gatekeeper for the prestarter. The workflow checks the signatures of the arm64 binaries on every run, so a missing one fails the build instead of the player's start.

Never commit a secret. The workflow reads each of them from the secrets store only.

## Runner labels

GitHub provides all the labels of the table. For Gitea, register runners (`act_runner`) with these labels: `ubuntu-22.04`, `ubuntu-22.04-arm`, `windows-latest`, `macos-latest` and `freebsd`. The Windows, macOS and FreeBSD runners must run on the host (not in a container). The Windows runner always needs Git Bash and the MSVC Build Tools with the Windows SDK: they link `x86_64-pc-windows-msvc`, not only provide signtool when you sign. The macOS runner needs Xcode or its command line tools (`xcode-select --install`). The Gitea jobs install rustup when the runner image lacks it. Gitea must support the version 4 artifact actions that its workflow uses.

The `freebsd` runner is an x86_64 FreeBSD machine (14.3 is the tested release) that runs `act_runner` in host mode. Install what the build needs with `pkg`:

```sh
pkg install -y alsa-lib bash cmake curl fontconfig freetype2 git glib libX11 libxcb libxkbcommon pkgconf vulkan-loader wayland zstd
```

The JavaScript actions (`actions/checkout`, `actions/upload-artifact`) need `node` on the runner, so install it too (`pkg install -y node`). Rustup is installed by the workflow when it is missing.

## What is published and where

`publish-launcher` uploads these files to `EQUIL_STORAGE` and signs the release manifest at `launcher/current.json` (see the release manifest in the spec). The artifact kinds are:

| Kind | Platforms | File |
| --- | --- | --- |
| `launcher` | all six | `launcher` (`launcher.exe` on Windows) |
| `launcher_appimage` | linux `x86_64`, `arm64` | `launcher.AppImage` |
| `prestarter` | all six | `prestarter` (`prestarter.exe` on Windows) |
| `prestarter_appimage` | linux `x86_64`, `arm64` | `prestarter.AppImage` |

That makes 16 artifacts. The prestarter of a player reads this release to update itself and the launcher.

## Player downloads

A new player installs the project with the prestarter. The workflow artifact `prestarter-downloads` of the run holds the files to give them. Put them on your site; the launcher never looks for them.

| File | For |
| --- | --- |
| `prestarter-windows-x86_64.exe` | Windows |
| `prestarter-macos-arm64.app.zip`, `prestarter-macos-x86_64.app.zip` | macOS, as an app (unzip and open) |
| `prestarter-macos-arm64`, `prestarter-macos-x86_64` | macOS, the plain binary |
| `prestarter-bsd-x86_64` | FreeBSD, the plain binary |
| `prestarter-linux-x86_64.AppImage`, `prestarter-linux-arm64.AppImage` | Linux, as an AppImage |
| `prestarter-linux-x86_64`, `prestarter-linux-arm64` | Linux, the plain binary |

The names follow `PRESTARTER_BIN`. Workflow artifacts do not keep the executable bit, so tell Linux, macOS and FreeBSD players to run `chmod +x` on the AppImage or the plain binary. The `.app.zip` keeps it.

## Building on a server

`server/setup.sh` prepares an x86_64 Arch Linux server once, and `server/build.sh` then builds the launcher and the prestarter for all six platforms there: no Windows, macOS or FreeBSD machine and no hosted runner. The files are the same kinds as those of the workflows, and the build prints the `publish-launcher` command for them. It signs nothing and publishes nothing by itself.

| Platform | How it is built |
| --- | --- |
| `linux`/`x86_64`, `linux`/`arm64` | `cargo zigbuild`: zig compiles the C code and links against the symbols of glibc 2.17, so the programs run on any glibc from 2.17 on (see [Linux libraries](#linux-libraries)). The AppImages are made with `appimagetool` and the type 2 runtime. |
| `windows`/`x86_64` | `cargo xwin` (clang-cl, lld-link, and the MSVC CRT and Windows SDK that it downloads from Microsoft). GPUI's shaders come precompiled from `equilauncher/cross/gpui-windows`. |
| `bsd`/`x86_64` | clang and lld against `base.txz` of FreeBSD 14.4 and the `pkg` packages of the libraries. |
| `macos`/`arm64`, `macos`/`x86_64` | osxcross (its LLVM flavor, with `ld64.lld`) and Apple's SDK, which you provide. The linker signs the binaries ad hoc, which arm64 needs to run. The launcher compiles its Metal shaders when it starts (on every build of it, not only these), because Xcode's `metal` tool does not run on Linux. |

Every download of the setup is checked: the Arch Linux packages by `pacman`, the Arch Linux ARM packages against the signatures of their build key, whose fingerprint `setup.sh` pins, the FreeBSD packages against their signed catalog, rustup against its published hash, the crates by Cargo, osxcross by its pinned commit, and the rest (zig among them) against a SHA-256 in `setup.sh`.

### Setting up

As root, with a user that builds (`BUILD_USER`, default `launcher`) and a directory for toolchains, sysroots and builds (`BUILD_ROOT`, default `/srv/launcher-build`):

```sh
useradd --create-home --user-group launcher
install -d -o launcher -g launcher /srv/launcher-build /srv/launcher-build/src
su - launcher -c 'git clone --recurse-submodules <your repository> /srv/launcher-build/src/launcher'
BUILD_ROOT=/srv/launcher-build /srv/launcher-build/src/launcher/server/setup.sh
```

`setup.sh` runs as root code from the build user's checkout, so read it first. It is safe to run again, and you run it again after an update of the file and after you add the macOS SDK. It:

- installs the system packages it needs with `pacman` (clang, lld, llvm, git, curl, python, libarchive, gnupg, qemu-user-static, wine, libxcb, libxkbcommon, libxkbcommon-x11, cmake and the build tools of osxcross) and keeps Wine from registering itself for all Windows executables: `/etc/binfmt.d/wine.conf` masks the package's registration, and the builds call `wine` by name;
- installs rustup in `BUILD_ROOT` for the build user, the toolchain of `rust-toolchain.toml`, `cargo-xwin`, `cargo-zigbuild`, zig and `rcodesign`;
- puts the libraries and the FreeBSD sysroot in `BUILD_ROOT/sysroots`, downloads `appimagetool` and the AppImage runtimes, and checks out osxcross;
- builds osxcross when an SDK is in `BUILD_ROOT/sdk`;
- installs `/usr/local/sbin/launcher-build`, the command that starts a build.

Set `BUILD_CPUS` and `BUILD_MEMORY` (GiB) for `setup.sh` to change the limits of a build: by default half of the CPUs and a quarter of the memory.

### The macOS SDK

The SDK comes only from Apple, with an Apple ID, and under the Xcode license: read [its terms](https://www.apple.com/legal/sla/docs/xcode.pdf) before you use it on a machine that is not a Mac. Until an SDK is there, the build skips macOS and says so.

1. Sign in at [developer.apple.com/download/all](https://developer.apple.com/download/all/) and download "Command Line Tools for Xcode" (a `.dmg`) or Xcode (a `.xip`).
2. Copy the file to `BUILD_ROOT/sdk/` on the server.
3. Run `setup.sh` again. It packages the SDK with osxcross (`tools/gen_sdk_package_tools_dmg.sh` or `tools/gen_sdk_package_pbzx.sh`) into `MacOSX<version>.sdk.tar.xz` and builds osxcross with it.

On a Mac, osxcross's `tools/gen_sdk_package.sh` makes the same `MacOSX<version>.sdk.tar.xz`; put that file in `BUILD_ROOT/sdk/` instead.

### Building

Update the checkout as the build user, then start the build as root:

```sh
su - launcher -c 'git -C /srv/launcher-build/src/launcher pull --recurse-submodules'
launcher-build
```

`launcher-build` runs `server/build.sh` as the build user in the systemd unit `launcher-build`, with the lowest CPU and I/O priority and within the CPU and memory limits, so the services of the server always come first. Its output is shown and kept in `build.log`. One build runs at a time; stop one with `systemctl stop launcher-build`.

| Option | Meaning |
| --- | --- |
| `--only linux-x86_64,windows-x86_64` | Builds only these platforms. The names are `linux-x86_64`, `linux-arm64`, `windows-x86_64`, `bsd-x86_64`, `macos-arm64` and `macos-x86_64`. |
| `--build N` | The build number, `EQUIL_BUILD`. By default it is the last one plus one, kept in `BUILD_ROOT/build-number`; a number you give must be larger than the last one. If you published from the workflows before, give the first build a number above their last run number. |

`LAUNCHER_BIN`, `PRESTARTER_BIN` and `BUNDLE_ID` are at the top of `server/build.sh`, as in the workflows. Change them in both.

Each build goes to `BUILD_ROOT/builds/<N>/`:

| Path | Content |
| --- | --- |
| `release-<os>-<arch>/` | The files of a platform, named as in the workflow artifacts. |
| `downloads/` | The files for players to download, named as in [Player downloads](#player-downloads). |
| `publish.sh` | The `publish-launcher` command with an `--artifact` for each file. Nothing runs it. |
| `equil-publisher` | The publisher of the same `equilauncher`, which `publish.sh` calls. |
| `BUILD-INFO`, `SHA256SUMS`, `build.log` | The commits and the toolchain, the platforms built, skipped or failed, the hashes of the files, and the output. |

Before a platform counts as built, the build checks its programs. The Linux programs must need no library but glibc and the three of [Linux libraries](#linux-libraries), and no glibc symbol newer than 2.17; they must load with every symbol resolved, and the launcher must start and stop because no prestarter is installed (`x86_64` with the libraries of the server, through its AppImage; `arm64` through `qemu-aarch64-static` with those of Arch Linux ARM). The Windows launcher must do the same under Wine. The macOS signatures must verify with `rcodesign`.

To publish a build, set `EQUIL_STORAGE` and `EQUIL_SIGNING_KEY` as for the workflows (see [Secrets and variables](#secrets-and-variables)), with the `AWS_*` variables for an `s3://` storage, and run `sh BUILD_ROOT/builds/<N>/publish.sh`; the arguments of `publish.sh` go to the publisher, so `--key-file <file>` can stand for `EQUIL_SIGNING_KEY`. Only this command needs the signing key: do not leave it on the server. A release without some platforms leaves their players without that update; the build warns about it.

The server build signs nothing but the ad-hoc signatures of macOS. For signed Windows and macOS files, sign the files of the build before you publish them, or use the workflows.

### Linux libraries

The Linux launcher needs glibc 2.17 or newer and three libraries of the system: `libxcb.so.1`, `libxkbcommon.so.0` and `libxkbcommon-x11.so.0`. It opens the others, such as Wayland, X11, Vulkan and fontconfig, only when it runs. The prestarter needs only glibc. glibc 2.17 is the oldest that Rust supports, so it is also the oldest the programs can target.

The build links the three libraries by soname: on `x86_64` against copies of the server's Arch Linux packages, on `arm64` against the Arch Linux ARM packages. A program linked this way records only the soname, such as `libxkbcommon.so.0`, and a library keeps its soname as long as it keeps its ABI, so any later release works. What the launcher needs of them is old:

- libxkbcommon and libxkbcommon-x11 version their symbols, and the launcher needs only `V_0.5.0`, so release 0.5.0 (2014) or later; the build prints the newest symbol version a program needs of each library;
- libxcb has no symbol versions; the newest function the launcher calls, `xcb_send_request_with_fds64`, came with release 1.12 (2016).

So the launcher runs on, for example, Debian 9, Ubuntu 18.04, RHEL 8 and everything newer, and so on any desktop of a maintained distribution. The libraries were built for Arch's newer glibc; the link leaves what they need themselves to the system's copies (`--allow-shlib-undefined`), and checks every symbol of the programs. No other library of the server goes into the programs, and the AppImages carry none: Arch's copies would need Arch's glibc.

The release workflows build on Ubuntu 22.04, so their programs need its glibc 2.35, and their AppImages carry `libxkbcommon` and `libxkbcommon-x11`. Programs from the server build run on older systems.

### Windows shaders

GPUI compiles its Windows shaders with `fxc.exe`, which only runs on Windows, so the server build passes GPUI the file `equilauncher/cross/gpui-windows/shaders_bytes.rs`, made from the same shader sources with Microsoft's `fxc.exe` under Wine. A build for Windows stops if the file was made from other sources than those of the GPUI in use; an `equilauncher` release brings the matching file.
