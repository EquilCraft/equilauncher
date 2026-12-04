# Changelog

All notable changes to equilauncher are in this file. The format follows [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/), and the versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html); the policy is in [RELEASING.md](RELEASING.md).

## [Unreleased]

### Added

- A `form` step of the login may carry `poll_interval` when the player can also complete it outside the launcher, such as a two-factor code step whose chat message has a «Да, это я» button. While such a step is on screen, the launcher repeats `POST /auth/login` with the `flow` and empty `values` every `poll_interval` seconds, but not while the values the player sent are on their way. `done` logs in; the same step, unchanged, leaves the card as it is, with what the player typed, the focus and the caret; a `403` ends the login with its message. A poll answer that comes after the player sent a code or after the step changed is ignored, except `done`. The spec version stays 1: a launcher that does not poll a form only waits for the code. This is in `docs/openapi.yaml`, `equil_api::wire::Step` and the spec and the backend guide in English and Russian.
- `ProfileInfo` has two optional keys, `maintenance` (boolean, default `false`, omitted when false) and `maintenance_message` (string, omitted when absent), in `docs/openapi.yaml`, `equil_api::wire::ProfileInfo` and the spec and guides in English and Russian.
- The launcher marks a server under maintenance with an amber "техработы" tag in the list and shows a warning note under its version, with the backend's message or a line of its own.
- The release workflows of the launcher template check out a private `equilauncher` submodule: with the optional secret `EQUILAUNCHER_SSH_KEY`, the private key of a read-only deploy key of that repository, every job that needs `equilauncher/` fetches the submodules over SSH with it. Without the secret the submodules are fetched from their URLs as before. See "A private equilauncher" in the template's `RELEASE.md`.
- Without the variable `EQUIL_STORAGE` the release workflows of the launcher template only build: they upload every artifact but install no publisher and publish nothing, so the signing key and the keys of the storage can stay off the CI. Every run also uploads the artifact `release-artifacts` with `artifacts.txt`, one `--artifact` value of `publish-launcher` per line (`KIND:OS:ARCH=release-<os>-<arch>/<file>`), from which the workflow's own publish step takes its arguments; a server of yours publishes the run with them and `--build` set to the run number. See "Publishing from your own server" in the template's `RELEASE.md`.

### Changed

- The spec no longer requires `POST /sessions` to answer `403` for a test profile to a player who may not test: the backend either refuses or leaves joining to the game server.
- On Windows the refresh token is stored in the Credential Manager as a 2-byte marker plus UTF-8 instead of UTF-16, so up to 2558 bytes of UTF-8 fit, twice as many ASCII characters as before; values written by 1.0.0 still read and are rewritten at the next refresh.
- The probe of the OS secret store is recorded: a working store with no `secret_store` key now writes `secret_store = "os"` to `launcher.toml`, and any failed probe writes `"file"`, also over `"os"` or an invalid value, so the machine uses `secrets.json` for good and the player writes `"os"` by hand to try the OS store again. A `launcher.toml` that cannot be read or is not TOML is never rewritten. Accounts whose refresh token was only in the OS store ask for a new login after the switch.
- The build of the prestarter embeds only what it draws. `equil_format::project::embed::prestarter_build_script` (with `embed_for` and `EmbedFor`) reads `launcher.toml`, the build number and `fonts.ui`, and never the logo, the backlight, the tray icon or `fonts.mono`; `embed` and `build_script` keep their signatures and mean the launcher. A project changes the line of its `prestarter/build.rs` to call `prestarter_build_script`.
- Both `Cargo.lock` files are committed and the release workflow builds every target with `--locked`, so the release binaries use exactly the dependency versions of the tagged tree.
- GPUI comes from Zed `main` of 2026-12-03 (rev `0ad6d70f1b`), through the fork `github.com/EquilCraft/zed` with two commits: one lets `gpui_apple` build for macOS on a Linux host, the other fixes the FreeBSD build of `gpui_linux`, which upstream had broken; the toolchain is Rust 1.100.0. A project made from the launcher template takes the new `rust-toolchain.toml` and the `async-task` entry of `[patch.crates-io]` from the template.

### Fixed

- A login step that the launcher polls, such as an `external` step, is no longer polled while the window is hidden in the tray; the polling goes on once the window is shown.
- A login form left on screen for long, as in a launcher kept in the tray for hours, no longer strands the player. The backend refuses a flow it has forgotten with `400` ("Время на вход истекло. Начните вход заново."), and every "Продолжить" sent the same dead flow again while "Начать заново" was hidden on the first step, so only quitting the launcher helped. Now `LoginFlow::submit` (`equil_core::accounts`) answers a `400` to the first form by starting a new flow, once per submit, and sends the typed values to it when its form asks for the same fields; else the new step is shown. A poll or a later step never starts the flow again. "Начать заново" also shows whenever a refusal or an error is on the card.
- The Windows programs link the C runtime statically (`-C target-feature=+crt-static`, set in `.cargo/config.toml` of the repository and of the launcher template), so they start on a Windows without the Visual C++ Redistributable. Before, `VCRUNTIME140.dll` was missing there and the prestarter, the first program a new player runs, did not start. This covers the launcher and the prestarter of the template and the publisher and the demo of a release. A project made from the launcher template copies `.cargo/config.toml` from the template.
- The errors of an unreadable stored secret name their store: the file and the cause, the Credential Manager, or the failed probe of the OS store. When the OS store refuses a value and the file fails too, the refusal is logged with the key, the file path and both errors, never the value.
- On Unix a data path too long for `launcher.sock` no longer puts the fallback socket directly in the runtime directory, where another local user could take its name. The socket now lives in `equilauncher-<tag>/` there, a directory that only the owner can open, and the launcher and the prestarter refuse a directory that is a link, belongs to another user or is open to the group or others.
- Ctrl+A on a plugin route that no plugin draws selects in the main screen that the route shows, instead of doing nothing.
- A manual run of the release workflow on a tag no longer creates a draft release; only the push of a tag does.
- A refresh token that the OS secret store refuses, such as one over the Windows limit of 2560 bytes, no longer fails the login or the refresh: it is kept in `secrets.json` in the data directory and read first.
- On macOS a Play that downloads or repairs a file no longer ends the game as tampered. A new FSEvents stream can report changes made just before it started, so the tamper guard took the sync's own writes for tampering, and the verification cache made the next Play hash everything. On macOS every file watcher now writes a marker file into the client directory when it starts and counts only the events after the marker's; a watcher that does not see its marker within 5 s logs a warning and counts every event.
- A dropped `TamperGuard` (`equil_core::verify`) reports nothing more, as documented. On Windows a change made right after the drop could still be reported, because notify's watcher thread stops only later. The game loop drops the guard with its receiver, so no game was affected.
- On macOS a second account that starts to play a profile no longer ends the game of the first one as tampered. Its alt copy clones the client on APFS, and macOS reports a file event for the source of a clone as well, which the running game's file watcher took for a change. On macOS the file watchers now stamp the paths they watch when they start (inode, size, mode, links, owner, modification and change time) and count an event only when its path no longer has its stamp; the change time moves with every change, so a change undone before the watcher looks still counts. Alt copies on APFS stay copy-on-write clones.

## [1.0.0] - 2026-11-26

The first release. The launcher library, the publisher and the prestarter share this version. The spec version and the format version are both 1 and frozen: every 1.x release speaks spec version 1.

### Added

- Spec and formats:
  - the profile format (`profile.toml`), the signed profile manifest, the asset list, the release manifest and the signed ref, with BLAKE3 hashing, Ed25519 signatures, placeholders and the storage layout, including the `test/` prefix for test servers;
  - the launcher API as an OpenAPI 3.1 document (`docs/openapi.yaml`): meta, login with the `form` and `external` steps, refresh, logout, account, profiles, game sessions, one error format and the `Equil-Spec-Version` handshake;
  - the optional Yggdrasil section for authlib-injector or a patched authlib.
- Publisher (`equil-publisher`):
  - `keygen` makes Ed25519 key pairs;
  - `publish` re-hashes every file, uploads only the missing objects to a local directory or an S3-compatible storage, fetches the Mojang assets of the profile's Minecraft version, signs the manifests, uploads them last and calls an optional webhook; test profiles go under `test/`;
  - `publish-launcher` uploads the launcher and prestarter artifacts and signs the release manifest.
- `serve --memory`, the in-memory demo backend: the launcher API over a published storage directory, any login accepted, the optional extra login steps, test servers for `--tester` logins behind short-lived keyed URLs, game sessions with TTL, extend and revoke, the Yggdrasil section, and the announcement of a launcher release.
- Core (`equil-core`), headless:
  - accounts with server-driven login, refresh tokens in the OS secret store with a file fallback, and switching that never affects running games;
  - the data directory and its move, and inter-process locks, so that one launcher runs every game of a data directory;
  - the parallel downloader with streaming hashes, retries and resume, and the sync of a profile with the `strict` and `once` rules, the always strict Java directory, optional mod groups and shared Mojang assets;
  - verification on Play for the selected profile, with file watchers that kill a game whose files change;
  - the command line built purely from the profile, several games at once, game sessions, the in-memory debug console of each game, and alt copies with directory links and copy-on-write clones.
- UI and demo (`equil-ui`, the demo binary `equilauncher`): the GPUI screens in English and Russian (login steps, accounts, server list with mod groups and the test servers tab, Play with phases, progress and Cancel, settings, errors with details and copying, selectable text), one launcher process per data directory, the tray, and the demo binary that pins the backend's key on first use.
- Prestarter and self-update: the prestarter installs the launcher, checks the signed release manifest at every start in the background and replaces the launcher at the same path when the build is outdated, never while a game runs; on Linux it switches to the AppImage when the system cannot run the plain binary; the launcher replaces an outdated prestarter after it has exited; `--debug` writes `prestarter.log` and `launcher.log`.
- Plugin API: `Launcher::new().plugin(..).run()` and the plugin trait with hooks for start, login, profile list, pre-launch, game exit and crash, and for adding or replacing screens, with an example plugin.
- Templates: the launcher template (`launcher.toml`, branding, `build.rs` embedding, the prestarter, release workflows for GitHub and Gitea that build every target and run `publish-launcher`) and the client repository template (example profiles for 1.7.10 and the latest version, a workflow that runs `publish`).
- Platforms and matrix: Windows, Linux, macOS (Intel and Apple Silicon) and FreeBSD builds in CI; the tray through StatusNotifierItem on Linux and FreeBSD; copies and data moves on FAT and exFAT; the secret-store fallbacks; per-filesystem and secret-store checks in CI; the compatibility matrix of Minecraft versions with the Java each needs, and the dev harness to run it; the startup log lines and the `sync_bench` example.
- Documentation in English and Russian: the spec, the guides for a backend, for publishing, for the launcher template and branding, and for plugins, the compatibility page and the index of each language; a harness checks that the two languages mirror each other.
- Release workflow: a version tag builds the publisher and the demo binary for six platforms, packages them with the two template archives and creates a draft GitHub release with the notes of this file; [RELEASING.md](RELEASING.md) is the author's checklist.

### Known limitations

- Several runs wait for the author, see the status table of [ROADMAP.md](ROADMAP.md): the full demo flow and the idle measurement in tray mode on Windows, Linux and macOS (M6), the update from build N to N+1 on Windows, Linux (plain binary and AppImage), macOS and FreeBSD (M7), the walkthrough of the templates (M8), the compatibility matrix on each OS and the real FreeBSD and Apple Silicon runs (M9), and the full CI runs.
- The performance budget of M9 (startup, idle use in tray mode, sync throughput) is a proposal that the author has not agreed, so it is measured but not enforced.
- The Windows Credential Manager keeps at most 1280 characters per secret, so a longer refresh token cannot be stored in the OS store there.
- Alt copies make no Windows junctions; where the file system refuses directory links, they copy the folders and warn.
- On Linux the launcher window has only a minimum size (the pinned GPUI sets no maximum on X11 and Wayland), so a tiling window manager may resize it.
- Whether the storage's ETag can be relied on for conditional requests is an open question.
- The binaries of the release are not signed: there are no certificates for Windows or macOS (macOS needs `xattr -d com.apple.quarantine`, see the README). The templates sign the builds of a project.
