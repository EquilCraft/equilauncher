# Launcher guide

This guide is for the admin and the developer of a project who build their own branded launcher from `templates/launcher`. It explains the settings file `launcher.toml`, the branding, the build number, the releases and what happens on the machine of a player. The step-by-step walkthrough from a copy of the template to a running launcher is [the template README](../../../templates/launcher/README.md), and it is not repeated here. The plugins are described in [plugins.md](plugins.md), and the files of the game in [publishing.md](publishing.md).

Russian version: [Руководство по лаунчеру](../../ru/guides/launcher.md).

## A project build

A project does not download a ready launcher. It builds its own from the repository of the launcher, which it keeps as the submodule `equilauncher/`. The template is a Cargo workspace with one binary, and the whole program is one expression:

```rust
Launcher::new(equilauncher::project!()).run()
```

`equilauncher::project!()` is the configuration of the project, compiled in. The template's `build.rs` reads `launcher.toml` and the files it names (the logo, the backlight, the tray icon, the fonts), checks them, and writes them into the build. The same `launcher.toml` is read by the build of the prestarter, which lives in `prestarter/`, a Cargo workspace of its own, because GPUI and the toolkit of the prestarter pin conflicting versions of the same crates. So the launcher and the prestarter of one release always carry the same settings, and a change of a setting is a new build of both.

The launcher knows only one URL: the `backend_url` of `launcher.toml`. Every other URL comes from the backend. The public keys of `launcher.toml` are the only keys that the launcher and the prestarter trust, so no manifest and no release is accepted that they did not sign.

The walkthrough in [the template README](../../../templates/launcher/README.md) takes these steps in order: add the submodule, make the signing key, edit `launcher.toml`, build both programs, publish, try them against the demo backend.

## launcher.toml

`launcher.toml` is in the root of the project repository. Paths in it are relative to the file. Every value is checked by one function, `ProjectToml::parse` of the crate `equil-format`, at build time and again when the launcher and the prestarter start. The file has the keys of the root, the table `[branding]` and the table `[fonts]`.

### Root keys

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `backend_url` | string | required | The one URL that the launcher and the prestarter know. It must be an absolute URL with the scheme `http` or `https`. |
| `project_name` | string | `"equilauncher"` | Names the data directory of the project: `~/.<project_name>` on Linux, macOS and FreeBSD, `%APPDATA%\<project_name>` on Windows. It is 1 to 64 characters of `A-Z`, `a-z`, `0-9`, `.`, `_` and `-`, and does not start with a dot. |
| `public_keys` | array of strings | empty | The Ed25519 public keys, in base64, that sign the releases and the manifests of the project. Each is the base64 of 32 bytes. With no key nothing verifies, and the prestarter installs nothing. |
| `max_accounts` | integer | `3` | How many accounts a player may add. From 1 to 4294967295. |
| `parallel_downloads` | integer | `10` | How many files download at the same time. From 1 to 4294967295. |
| `ram_cap_gb` | integer | `16` | The upper bound of the memory slider in the settings, in GB. From 1 to 4194303. |
| `ram_share_percent` | integer | `60` | The slider is also bounded by this share of the physical memory of the computer. From 1 to 100. The smaller of the two bounds applies. |
| `language` | string | unset | The language of the interface, `"en"` or `"ru"`. It wins over `default_language`. |
| `default_language` | string | `"en"` | The language of the interface when `language` is unset, `"en"` or `"ru"`. |
| `branding` | table | empty | The name, the colour and the pictures of the project, see below. |
| `fonts` | table | empty | The fonts of the interface, see below. |

### Keys of the branding table

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `name` | string | unset | The name of the project in the window title and on the login screen. Unset, the launcher shows the `project.name` of the backend, and before the backend answers, `project_name`. |
| `gold` | string | `"#f0bb3b"` | The accent colour, written as `"#rrggbb"` (six hex digits). |
| `logo` | string | unset | The path of the logo, an SVG file. It is also the app icon. Unset, the launcher shows the name only, and the app icon is the launcher's own. |
| `backlight` | string | unset | The path of the glow behind the logo, a PNG file. It is used only with a `logo`. |
| `tray_icon` | string | the launcher's own | The path of the icon of the tray, a PNG file. |

A path may be any non-empty string.

### Keys of the fonts table

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `ui` | string or array of strings | the launcher's own | One TTF or OTF file, or a list of files of one family, for the text of the interface. |
| `mono` | string or array of strings | the launcher's own | The same, for the monospaced text. |

### An example

This file sets every key. The values are made up.

```toml launcher
backend_url = "https://play.example.org/"
project_name = "my-project"
public_keys = ["AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA="]
max_accounts = 3
parallel_downloads = 10
ram_cap_gb = 16
ram_share_percent = 60
language = "ru"
default_language = "en"

[branding]
name = "My Project"
gold = "#2fb7a5"
logo = "branding/logo.svg"
backlight = "branding/backlight.png"
tray_icon = "branding/tray.png"

[fonts]
ui = ["fonts/Main-Regular.ttf", "fonts/Main-Bold.ttf"]
mono = "fonts/Mono-Regular.ttf"
```

The template's own `launcher.toml` has the same keys with a comment for each of them.

### Mistakes and warnings

The build tells a bad file from an odd one:

- A key that this version does not know is a warning (`unknown key`), and the build goes on. It is usually a typo, so read the warnings of the build. The key is named with its table, for example `fonts.body`.
- A value that is not allowed stops the build, and the message names the key and the reason, for example `` `ram_share_percent`: must be from 1 to 100, not 0 ``. A missing required key, a wrong type, a wrong colour and a language other than `en` or `ru` are all of this kind.
- A file that the toml names and that cannot be read or used stops the build too: the message names the key and the path. This covers a logo with no usable size or that is not a valid SVG, a backlight or a tray icon that is not a PNG, and a font that is not a TTF or OTF file.
- An empty `public_keys` is a warning, because the launcher built from it trusts nothing.
- A `backlight` without a `logo` is a warning, and the backlight is not embedded.
- A logo with text or raster images is a warning: the app icon leaves them out.

The launcher and the prestarter check the compiled-in text again at start. A build that came out of the build script passes, so this matters only if somebody replaced the embedded text.

## Branding

Branding is a few values and files in `launcher.toml`. All of them are optional. The sample files of the template are made up: replace them with your own.

### Name and accent colour

`name` is what the player sees as the name of the project. `gold` is the accent colour of buttons, marks and highlights.

### Logo

The logo is an SVG file. The build needs its size, and takes it from the `viewBox` of the root `<svg>` element, for example `viewBox="0 0 240 64"`. Without a `viewBox` it takes a numeric `width` and `height` (a `px` unit is allowed). If the file has neither, the build stops. The launcher draws the logo at fixed heights, so the size only fixes its proportions.

### App icon

The build draws the logo as the app icon of the launcher and of the prestarter. The whole logo is centred on a transparent square, so a wide logo gets empty space above and below it, and a square logo makes the best icon. The icon is drawn without fonts and without raster pictures: the text and the `<image>` elements of the logo are left out of it, and the build warns. Convert text to paths. Without a `logo` the app icon is the launcher's own "eq" tile.

Where the icon shows:

- Windows: the build puts it into both `.exe` files, so it shows in the taskbar, in Alt+Tab, in Explorer and on shortcuts. Only an MSVC build does this, and the template builds Windows with MSVC. A GNU build for Windows warns and has no icon.
- Linux on X11: the icon of both windows, for the taskbar and the window switcher. Under Wayland the desktop takes the icon from the application's `.desktop` file, which the launcher cannot set.
- macOS: the icon of the prestarter in the Dock. The launcher on macOS has the system's default icon.
- The prestarter's window: the icon is the mark above the name, 48 px tall, in place of the "eq" tile.

### Backlight

The backlight is the glow behind the logo. It is a PNG that is square, at least 400 px on a side, and better 800 px. The build scales it to each size that the launcher draws, for a normal and a dense screen. The largest of them is about 400 px, so a file of 800 px is only scaled down and stays sharp. The build does not refuse a bad file but warns:

- A picture that is not square is stretched to a square.
- A picture under 400 px on its shorter side is scaled up for the largest size and may look soft.

A file that is not a PNG stops the build. A backlight needs a `logo`; without one it is not embedded.

### Tray icon

The tray icon is a PNG, and 64 px is enough. Unset, the launcher uses its own. The Linux AppImage of the template does not read this key: the workflow always packs the file `branding/tray.png` as the icon of the application. Keep your icon at that path, or change the workflow.

### Fonts

`[fonts]` replaces the fonts of the interface. A family is one or several TTF or OTF files, one for each weight; the build reads the family name and the weight from the files. If the files of one key belong to different families, only the first family is used and the build warns. The family of `ui` is used for the interface and the family of `mono` for the monospaced text. Without `[fonts]` the launcher uses its own fonts.

## Language

`language` fixes the language of the interface, `"en"` or `"ru"`. When it is unset, `default_language` applies, and it is `"en"` unless you set it. The launcher never follows the language of the operating system, and the player cannot change it: the language is a decision of the project. A project for Russian-speaking players sets `language = "ru"` and has one language for every player.

## Builds and releases

### The build number

The build number is the environment variable `EQUIL_BUILD`. It is an integer that you raise with every release; the CI uses its run number. The launcher and the prestarter embed it at build time, and `publish-launcher` signs it into the release manifest, so the number tells an old build from a new one. Unset, it is `0`; a value that is not an integer stops the build.

```sh
EQUIL_BUILD=7 cargo build --release
```

### Publishing a release

`equil-publisher publish-launcher` writes a release: it takes the storage, the signing key, the build number and one `--artifact <kind>:<os>:<arch>=<path>` for each file, uploads the files, and signs the release manifest. The kinds, systems and architectures, the order of writing and the rule of the sequence number are in [the release spec](../spec/release.md#publishing). A full release has sixteen artifacts: the launcher and the prestarter for six platforms, and the AppImage of each for Linux.

```sh
equil-publisher publish-launcher --storage ./storage --key-file project.key \
  --build 7 \
  --artifact launcher:linux:x86_64=target/release/launcher \
  --artifact prestarter:linux:x86_64=prestarter/target/release/prestarter
```

You rarely run it by hand: the workflow of the template does.

### The requirement of the backend

A release is announced by the backend, not by the publisher. In the answer of `GET /meta` the object `launcher` carries `required_build` and `release_url`, as defined in [the release spec](../spec/release.md#build-and-the-launcher-requirement) and [the API spec](../spec/api.md#get-meta). After you publish a release, set `required_build` to its `build` and `release_url` to the signed ref `launcher/current.json` of your storage. A launcher with a lower build is out of date.

### The CI

The template brings the workflows for GitHub and for Gitea. Every push to `main` builds the launcher and the prestarter for each target, packages them, signs them when the signing secrets exist, and publishes the release with `publish-launcher`. Without the variable `EQUIL_STORAGE` it only builds, and a server of yours can publish the run from its artifacts, so the signing key never goes to the CI. The jobs, the runner labels (the Windows runner always needs the MSVC Build Tools with the Windows SDK, and the macOS runner needs Xcode), the secrets and the variables, a private `equilauncher` and publishing from your own server are in [RELEASE.md](../../../templates/launcher/RELEASE.md).

### Code signing

Signing is optional, and it is done by the workflow when you give it the secrets. What it buys the player:

- The launcher that the prestarter installs is not downloaded by a browser, so Windows SmartScreen and macOS Gatekeeper check only the prestarter. Sign at least the prestarter.
- Windows 11 with Smart App Control blocks an unsigned or unknown program, the launcher included. Sign both.
- A macOS arm64 binary does not run without a signature. The linker adds an ad-hoc signature that is enough for the launcher, and the workflow checks it on every run.
- Linux and FreeBSD files are not signed. Their trust rests on the signed release manifest.

The secrets are listed in [the secrets table of RELEASE.md](../../../templates/launcher/RELEASE.md#secrets-and-variables). Never commit one.

### Player downloads

A new player installs the project with the prestarter. The workflow keeps the files to give them in the artifact `prestarter-downloads`: a file for each platform, with names such as `prestarter-windows-x86_64.exe` and `prestarter-linux-x86_64.AppImage`. Put them on your site; the launcher never looks for them. The table of files is in [RELEASE.md](../../../templates/launcher/RELEASE.md#player-downloads). The Linux, macOS and FreeBSD files lose the executable bit in a workflow artifact, so tell players to run `chmod +x` on them.

## A player's machine

### Data and install directories

The data of a project is in one directory, the data directory: `~/.<project_name>` on Linux, macOS and FreeBSD, `%APPDATA%\<project_name>` on Windows. The launcher keeps there the accounts, the settings, the clients of the games and the other state. A player may move the data elsewhere in the settings.

The install directory is `launcher/` inside the default data directory. It holds the installed launcher, the files of the prestarter (the install record, the copy of the last verified release, the lock) and the logs. It never moves, even when the player moves the data.

### The first run and the updates

The player downloads the prestarter and starts it. On the first run the install directory is empty, so the prestarter checks the release against the public keys of `launcher.toml`, shows a small window with a progress bar while it downloads the launcher, starts the launcher and exits. The launcher then asks for no address: the backend is the one of `launcher.toml`.

On every later run the prestarter starts the launcher at once and checks in the background: it reads the signed release and compares the hash of the installed launcher with it. When they are equal it exits. When a new release is out, it asks the running launcher to close, writes the new file, starts it, and exits. A launcher that is playing a game answers that it is busy, and the update then waits for the next start. A launcher that a player starts directly only starts the prestarter and exits, so the check is never skipped.

The prestarter stays where the player put it. The launcher remembers its location, and after the prestarter exits, the running launcher replaces the prestarter file there; if the location is not writable, it skips the update with a notice.

### Linux: the plain binary and the AppImage

On Linux the prestarter installs the plain launcher binary. When that binary cannot run on the system, for example because a library or the loader is missing, the prestarter switches to the artifact `launcher_appimage`, installs it and remembers the choice. An AppImage carries the libraries that are not part of the system. For the switch to work, publish the AppImage artifacts of Linux: the workflow of the template does. FreeBSD, macOS and Windows have no such switch.

### Logs

With `--debug` the prestarter and the launcher write log files to the install directory: `prestarter.log` and `launcher.log`. The prestarter passes the flag on to the launcher. Without it no log files are written. Ask a player who reports a problem to start the prestarter once with `--debug` and send the files.

### The launcher.toml of the data directory

The player's machine may also have a `launcher.toml` in the data directory. It is another file than the one in your repository: it is written by the launcher, not compiled in, and it has other keys. Today it has one, `secret_store`:

| Value | Meaning |
| --- | --- |
| `"os"` | The launcher tries the secret store of the operating system at every start, until one probe fails. A failed probe writes `"file"` over this value and the refresh tokens go to a private file in the data directory from then on. |
| `"file"` | The launcher never touches the secret store of the operating system and keeps the refresh tokens in a private file in the data directory. |

Without the key the launcher tries the secret store of the operating system and writes the result: `secret_store = "os"` when it works, `secret_store = "file"` when it does not, and then uses the file. Any failed probe writes `secret_store = "file"`, also over `"os"` or an invalid value, and later starts use `secrets.json` without trying the secret store of the operating system; the player writes `"os"` by hand to try it again. After the switch, accounts whose refresh token is only in the secret store of the operating system ask for a new login. A `launcher.toml` that cannot be read or is not TOML gives a warning, acts as for `"os"` and is never rewritten, so the probe repeats at every start.

A single refresh token that the secret store of the operating system refuses is kept in `secrets.json` in the data directory instead, readable only by the player, and the launcher reads that file first; `launcher.toml` does not change. This matters on Windows: the Credential Manager holds at most 2560 bytes per secret, and the launcher stores a token there as a 2-byte marker plus UTF-8, so up to 2558 bytes of UTF-8 (2558 ASCII characters) fit. That is twice as many ASCII characters as the first release held, which wrote UTF-16; the values it wrote still read and are rewritten at the next refresh. macOS and the Secret Service have no such limit. A backend that wants its tokens in the OS store on Windows keeps them at most 2558 bytes long.

### One launcher process

Only one launcher runs for a data directory. A second start does not open a second launcher: it asks the running one to show its window and exits. Switching accounts never affects the games that run.

While a game runs, the launcher hides to the tray: when a game starts, and when its window is closed during a game. With no game running, the close button quits. With debug mode on in the settings the launcher stays on screen, so the player sees the game logs, and the close button quits. Without a tray host (on Linux, a StatusNotifierItem host) the window never hides. The launcher in the tray stays idle and does not poll.

## Updating the submodule

The repository of the launcher is the submodule `equilauncher/`. Pin it to a release, not to a branch, and update it in this order:

1. Move the submodule to the new release and record it in your repository. A release is the tag `vX.Y.Z`: `git -C equilauncher fetch --tags`, then `git -C equilauncher checkout v1.0.0`, then `git add equilauncher`.
2. Copy the `[patch.crates-io]` entries from the `Cargo.toml` of the root of that release into the `Cargo.toml` of your project. GPUI needs Zed's forks of those crates, and Cargo ignores a patch that comes from a dependency.
3. Copy `rust-toolchain.toml` from the root of that release, so that your repository builds with the same Rust.
4. Check `launcher.toml` against this guide: a new version may know new keys, and the build warns about the keys it does not know.
5. Raise `EQUIL_BUILD` and publish a new release.

`CHANGELOG.md` in the root of the launcher's repository lists what each release changes. A release also carries the template archive of the launcher, `equilauncher-launcher-template-<version>.zip`, which can replace copying the template folder. Every 1.x release speaks spec version 1.

The launcher and the backend must speak exactly the same spec version, and there is no compatibility mode: the launcher sends the version in the header `Equil-Spec-Version` and stops when the backend answers with another one (see [the versions](../spec/conventions.md#versions)). Before you move the submodule to a release with a new spec version, update the backend of the project.
