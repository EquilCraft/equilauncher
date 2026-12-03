# Launcher template

This repository builds the branded launcher of one project and the prestarter that installs and updates it. Copy it, edit `launcher.toml`, and push: the workflow builds both for every platform and publishes them to the storage of your project. This guide takes a new project from a copy of the template to its own launcher, running against the demo backend (`equil-publisher serve --memory`) on your machine. The settings, the branding and the releases are explained in [the launcher guide](equilauncher/docs/en/guides/launcher.md).

## Layout

```
launcher.toml           the settings and the branding of the project
branding/               the logo, the backlight and the tray icon of the sample
build.rs                checks launcher.toml and compiles it in
src/main.rs             the launcher: Launcher::new(..).plugin(..).run()
plugins/example/        an example plugin (a crate of the workspace)
prestarter/             the prestarter: a workspace of its own, reads ../launcher.toml
rust-toolchain.toml     the Rust toolchain of the launcher's repository
.cargo/config.toml      links the C runtime into the Windows programs (RELEASE.md)
equilauncher/           git submodule: the repository of the launcher
.github/workflows/      the release workflow for GitHub
.gitea/workflows/       the release workflow for Gitea
RELEASE.md              how the release workflow works
```

Keep only the workflow folder of your host. The sample logo and colours are made up for the template: replace them with your own.

## From the copy to a branded launcher

You need the Rust toolchain of `rust-toolchain.toml` (`rustup show` installs it) and, on Linux, the system libraries of GPUI (the `apt-get install` line of `equilauncher/.github/workflows/ci.yml`). Work in the copy; the commands are for a Unix shell (on Windows the programs end with `.exe`).

1. Copy the template into a new repository of your own, so that `launcher.toml` is in its root.

2. Add the launcher's repository as the submodule `equilauncher/`. The crates of this template are path dependencies of it:

   ```sh
   git submodule add <url of the equilauncher repository> equilauncher
   ```

   For a local try a symbolic link to a checkout works as well: `ln -s <path of the checkout> equilauncher`. Pin the submodule to one release, and after you move it, copy the `[patch.crates-io]` entries and the toolchain again from the root of that release. A release is the tag `vX.Y.Z`: `git -C equilauncher checkout v1.0.0`, then `git add equilauncher`. `CHANGELOG.md` of the launcher's repository lists the changes of each release, and every 1.x release speaks spec version 1. The release also has this template as `equilauncher-launcher-template-<version>.zip`, which can replace copying the folder in step 1. If the repository of `equilauncher` is private, add it by its SSH URL and give the workflow a deploy key: see "A private equilauncher" in `RELEASE.md`.

3. Build the publisher and put it on the `PATH` of the shell:

   ```sh
   cargo install --path equilauncher/crates/equil-publisher
   ```

4. Make the signing key of the project. The command prints the public key and writes the secret key to the file; it never overwrites a file. The secret key never goes to the repository (`.gitignore` skips `*.key`); in the CI it is the secret `EQUIL_SIGNING_KEY`:

   ```sh
   equil-publisher keygen project.key
   ```

5. Edit `launcher.toml`. Every key is explained in the file. For this try set:
   - `backend_url = "http://127.0.0.1:8080/"`, the address of the demo backend of step 8;
   - `project_name`, a name of your own: the data of the launcher goes to `~/.<project_name>` (on Windows `%APPDATA%\<project_name>`);
   - `public_keys = ["<the public key of step 4>"]`;
   - the `[branding]` name, accent colour (`gold`) and the files under `branding/`. The logo is an SVG, the backlight a square PNG of at least 400 px (800 px is better), the tray icon a PNG. Fonts are optional (`[fonts]`).

   Without a public key nothing verifies, so the prestarter installs nothing, and the build warns about it. A bad value or an unusable file stops the build and names the key or the path.

6. Build the launcher and the prestarter. `EQUIL_BUILD` is the build number of the release: it grows with every release, and the launcher and `publish-launcher` use it to tell old from new. The first build takes several minutes (GPUI, and LTO in the release profile); the prestarter reads the same `launcher.toml` and has its own build:

   ```sh
   EQUIL_BUILD=1 cargo build --release
   (cd prestarter && cargo build --release)
   ```

   In PowerShell set the number first: `$env:EQUIL_BUILD = "1"`. The launcher is `target/release/launcher` and the prestarter is `prestarter/target/release/prestarter`.

7. Publish the build to a storage directory. `--build` is the number of step 6; each `--artifact` is `<kind>:<os>:<arch>=<path>` (kinds, systems and architectures are in [the release guide](equilauncher/docs/en/spec/release.md)). Give the files of your system, for example on Linux:

   ```sh
   equil-publisher publish-launcher --storage ./storage --key-file project.key \
     --build 1 \
     --artifact launcher:linux:x86_64=target/release/launcher \
     --artifact prestarter:linux:x86_64=prestarter/target/release/prestarter
   ```

8. Start the demo backend over the storage. It accepts any password and keeps its state in memory, so it is for tries only. Keep it running in its own shell:

   ```sh
   equil-publisher serve --memory --storage ./storage
   ```

   Check that it announces the build (the header is part of the spec; a request without it is refused):

   ```sh
   curl -H 'Equil-Spec-Version: 1' http://127.0.0.1:8080/meta
   ```

   The answer holds `"launcher":{"required_build":1,"release_url":...}`.

9. Run the prestarter, with `--debug` to get log files:

   ```sh
   prestarter/target/release/prestarter --debug
   ```

   It checks the release against the keys of `launcher.toml`, shows a small window while it downloads the launcher, starts the launcher and exits. The launcher opens with your name, logo and accent colour. It asks for no address: the backend is the one of `launcher.toml`. Log in with any name and password. To publish a game to play, see [the client template](equilauncher/templates/client/README.md).

   The launcher keeps the prestarter's location and starts it again: do not move or delete `prestarter/target/release/prestarter`, or copy it to a place of its own first and run that copy. The install directory and the logs are in `~/.<project_name>/launcher`.

Edit, raise `EQUIL_BUILD`, build again and publish again: the next start of the prestarter updates the launcher.

## Plugins

The guide [Writing a plugin](equilauncher/docs/en/guides/plugins.md) covers the hooks, the screens and testing in full; the summary follows.

A plugin is a Rust crate compiled into the launcher. It implements the trait `equilauncher::Plugin`; every hook has a default that does nothing, so a plugin implements only what it needs. `Launcher::new(..).plugin(..)` adds a plugin; the hooks run the plugins in the order they were added.

| Hook | When |
| --- | --- |
| `start` | Once, when the window is open and before the launcher connects. |
| `login` | After a login finished and the account is saved. |
| `profiles` | Each time the servers of the account arrive. The plugin may remove, add or reorder them. |
| `pre_launch` | The command of the game is built and not yet spawned. The plugin may change its arguments and environment. |
| `game_ended` | A game ended, or its Play failed or was cancelled. `equilauncher::equil_ui::plugin::is_crash` tells a crash. |
| `screen` | Each render of a screen. A plugin may draw the screen of a `Route` instead of the built-in one; `Route::Plugin(name)` is a screen of your own. |

`plugins/example` shows three of them: a banner with the player's name after login, the servers sorted by name, and a warning when a game crashes. The launcher re-exports the crates a plugin needs (`equil_api`, `equil_core`, `equil_format`, `equil_ui`, `gpui`), so a plugin depends on `equilauncher` only. A new plugin is a crate under `plugins/` and one `.plugin(..)` line in `src/main.rs`. The details of each hook (its thread, what it may block) are in the docs of the trait: `cargo doc -p equilauncher --open` in the submodule.

## Releasing from the CI

[RELEASE.md](RELEASE.md) describes the workflow that builds every target, signs the files when you give it the secrets, and publishes the release. The files of the game are published from a repository made from [the client template](equilauncher/templates/client/README.md).

## Two files named launcher.toml

This `launcher.toml` is read at build time and compiled in. The launcher may also keep a `launcher.toml` in the data directory of a player (for example `secret_store`); that is another file with other keys, and nothing here changes it.
