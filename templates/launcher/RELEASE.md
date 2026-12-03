# Releasing the launcher

Every push to `main` (and every manual run, `workflow_dispatch`) builds the launcher and the prestarter for each target, packages them, signs them when signing secrets exist, and publishes the release to your storage with `equil-publisher publish-launcher`. Without the variable `EQUIL_STORAGE` it publishes nothing, and a server of yours can publish the run instead: see [Publishing from your own server](#publishing-from-your-own-server). The workflow is `.github/workflows/release.yml` for GitHub and `.gitea/workflows/release.yml` for Gitea. They have the same jobs and steps and differ in the versions of the `actions/*` actions, in one extra Gitea-only step, "Install rustup", which installs rustup when the runner image lacks it, and in how FreeBSD is built (see below).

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

On GitHub, `build-freebsd` (shown as `build (bsd-x86_64)`) runs on `ubuntu-latest` and builds inside a FreeBSD 14.5 virtual machine with `vmactions/freebsd-vm`. It installs the system libraries with `pkg` and rustup with its installer, builds both programs with `cargo build --release` for the host target, and uploads `release-bsd-x86_64`. It does not package anything: FreeBSD gets the plain binaries. On Gitea there is no such action, so the same job runs on your own runner with the label `freebsd`.

Each run of `build` does this:

1. Checks out the repository, then its submodules (`equilauncher/`), with the deploy key `EQUILAUNCHER_SSH_KEY` when that secret is set (see [A private equilauncher](#a-private-equilauncher)), and installs the toolchain from `rust-toolchain.toml`.
2. Builds the launcher (`cargo build --release --target <target>`) and the prestarter (the same, with `--manifest-path prestarter/Cargo.toml`). On Windows both link the C runtime statically: see [Windows C runtime](#windows-c-runtime).
3. On Linux, packages both programs as AppImages (`launcher.AppImage`, `prestarter.AppImage`) with `linuxdeploy`, which bundles their non-system libraries. The icon is `branding/tray.png`.
4. On macOS, wraps the prestarter in `prestarter.app` (`Contents/MacOS` and an `Info.plist`) and zips it as `prestarter.app.zip`.
5. Signs, as described below, only the steps whose secrets are set.
6. On macOS, checks the signatures: `codesign --verify --strict --verbose=2` on the launcher and the prestarter in `dist/`. The `arm64` build is always checked, because an arm64 binary will not run without a signature; the `x86_64` build only when it was signed.
7. Uploads the files as the workflow artifact `release-<os>-<arch>`.

The `publish` job waits for all `build` jobs and for `build-freebsd` and runs on `ubuntu-22.04`. It downloads the `release-*` artifacts, each into a folder named after it, and writes `artifacts.txt`: one line `KIND:OS:ARCH=PATH` for each file, the path within the folder of its artifact, such as `launcher:windows:x86_64=release-windows-x86_64/launcher.exe`. When `EQUIL_STORAGE` is set, it installs `equil-publisher` from `equilauncher/crates/equil-publisher` and calls `publish-launcher` once, with `--build` set to the run number and one `--artifact` for each line of `artifacts.txt`. In every run it uploads the artifacts `prestarter-downloads` and `release-artifacts`, which holds `artifacts.txt`.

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

Publishing from the workflow. With `EQUIL_STORAGE` unset the workflow publishes nothing and needs none of these (see [Publishing from your own server](#publishing-from-your-own-server)):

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

Checkout, optional:

| Name | Kind | Meaning |
| --- | --- | --- |
| `EQUILAUNCHER_SSH_KEY` | secret | The private key of a read-only deploy key of a private `equilauncher` repository. See [A private equilauncher](#a-private-equilauncher). |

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

## A private equilauncher

The token of the workflow reads only your repository, so it cannot fetch a private `equilauncher` submodule. Give the jobs a read-only deploy key of that repository:

1. Make a key pair without a passphrase: `ssh-keygen -t ed25519 -N '' -C release -f equilauncher-deploy`.
2. Add `equilauncher-deploy.pub` to the `equilauncher` repository as a deploy key without write access (GitHub: Settings, Deploy keys; Gitea: Settings, Deploy Keys).
3. Put the content of the file `equilauncher-deploy` into the secret `EQUILAUNCHER_SSH_KEY` of your repository, then delete the file.
4. Point the submodule at the SSH URL of the repository and commit `.gitmodules`, for example `git submodule set-url equilauncher git@github.com:<owner>/equilauncher.git`.

Every job that needs `equilauncher/` checks the submodules out itself with `git submodule update --init --recursive`. With the secret set, git connects over SSH with that key, which lives in a temporary file during the step only. The host key of the server is accepted on first sight: git checks the commit that your repository pins by its hash. Without the secret, git fetches the submodules from their URLs as they are, which suits a public `equilauncher` over HTTPS.

## Runner labels

GitHub provides all the labels of the table. For Gitea, register runners (`act_runner`) with these labels: `ubuntu-22.04`, `ubuntu-22.04-arm`, `windows-latest`, `macos-latest` and `freebsd`. The Windows, macOS and FreeBSD runners must run on the host (not in a container). The Windows runner always needs Git Bash and the MSVC Build Tools with the Windows SDK: they link `x86_64-pc-windows-msvc`, not only provide signtool when you sign. The macOS runner needs Xcode, not only its command line tools: GPUI compiles its Metal shaders at build time with Xcode's `metal` tool. Xcode 26 and later install that tool as a separate component (`xcodebuild -downloadComponent MetalToolchain`). The Gitea jobs install rustup when the runner image lacks it. Gitea must support the version 4 artifact actions that its workflow uses.

The `freebsd` runner is an x86_64 FreeBSD machine (14.5 is the tested release) that runs `act_runner` in host mode. Install what the build needs with `pkg`:

```sh
pkg install -y alsa-lib bash cmake curl fontconfig freetype2 git glib libX11 libxcb libxkbcommon pkgconf vulkan-loader wayland zstd
```

Keep the runner on a supported release: `pkg` installs packages built for the oldest supported release of the branch, and an older base system can lack files they expect. On 14.3, `freetype2` asks pkg-config for `bzip2.pc`, which the base system ships from 14.4 on, so the build stops in `yeslogic-fontconfig-sys`.

The JavaScript actions (`actions/checkout`, `actions/upload-artifact`) need `node` on the runner, so install it too (`pkg install -y node`). Rustup is installed by the workflow when it is missing.

## Windows C runtime

`.cargo/config.toml` in the root of the repository links the C runtime of Windows (the MSVC runtime and the Universal CRT) into `launcher.exe` and `prestarter.exe`: it gives `-C target-feature=+crt-static` to every build for `x86_64-pc-windows-msvc`, and the `cc` crate then builds the C code of the dependencies for the static runtime too (`/MT`). So the programs need only DLLs that come with Windows and start on a Windows without the Visual C++ Redistributable. That matters most for the prestarter, the first program a new player runs.

Cargo reads the file when it runs in the root or in a folder below it, so it covers both builds of the workflow (the prestarter's `--manifest-path prestarter/Cargo.toml` included) and a build of your own in `prestarter/`. Keep the file. `RUSTFLAGS` and `CARGO_ENCODED_RUSTFLAGS` take the place of its flags: if you set either for a Windows build, add `-C target-feature=+crt-static` to it.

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

## Publishing from your own server

To keep the signing key and the keys of the storage away from the CI, leave `EQUIL_STORAGE` unset: the workflow then only builds. Every run still uploads the six `release-<os>-<arch>` artifacts, `prestarter-downloads` and `release-artifacts`. A server of yours publishes a run whose jobs all succeeded:

1. It lists the artifacts of the run with the API of your host (on GitHub, `GET /repos/{owner}/{repo}/actions/runs/{run_id}/artifacts`) and downloads them.
2. It extracts each artifact into a folder named after it, all in one directory, so that the directory holds `release-windows-x86_64/launcher.exe`, `release-artifacts/artifacts.txt` and so on.
3. In that directory it runs `equil-publisher publish-launcher` with `--build` set to the run number of the run (`run_number` in the API) and one `--artifact` for each line of `release-artifacts/artifacts.txt`. The programs embed the run number as `EQUIL_BUILD`, so the build must be that number.

```sh
args=()
while IFS= read -r line; do
  args+=(--artifact "$line")
done < release-artifacts/artifacts.txt
equil-publisher publish-launcher --storage "$EQUIL_STORAGE" --build "$RUN_NUMBER" "${args[@]}"
```

The publisher needs the signing key there, in `EQUIL_SIGNING_KEY` or with `--key-file <file>`, and for an `s3://` storage the `AWS_*` variables. Use the publisher of the `equilauncher` that the run was built with. Each line of `artifacts.txt` is `KIND:OS:ARCH=FOLDER/FILE`, the value of one `--artifact`; the files are named after `LAUNCHER_BIN` and `PRESTARTER_BIN`. Workflow artifacts expire (on GitHub after 90 days unless the repository sets another retention), so publish soon after the run.
