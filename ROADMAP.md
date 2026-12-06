# equilauncher Roadmap

Ordered steps from an empty repository to the first complete release.

- The design was approved on 2026-11-17. This file says **in which order** to
  build it; the rules and invariants are in `AGENTS.md`.
- Before a milestone starts, write its implementation plan and get the
  author's approval. Large milestones (M4, M6) may get one plan per step.
- A milestone starts only when its dependencies are done, and is done only
  when every "Done when" item holds and CI is green.
- Any deviation from the design or from an approved plan: stop and ask the
  author.

## Status

| Milestone | State |
|---|---|
| Design | done (2026-11-17) |
| M0 Workspace foundation | implemented, CI pending |
| M1 Formats and spec draft | implemented; CI pending |
| M2 Publisher: `publish` and `keygen` | implemented; CI pending |
| M3 Demo backend: `serve --memory` | implemented; CI pending |
| M4 Launcher core (headless) | implemented; CI and real-client run pending |
| M5 GUI design (with the author) | done (author approved the mockups) |
| M6 GUI implementation and demo binary | implemented; the full flow on Windows, Linux and macOS and the idle measurement pending (author), see "Try the demo" and "Measure the performance budget" in the README; open: storage ETag, Linux min = max window size; the `launcher.toml` RAM keys are read since M8 |
| M7 Prestarter, self-update, release pipeline | implemented; the N→N+1 run on Windows, Linux (plain and AppImage), macOS and FreeBSD pending (author), see "Try the release pipeline" in the README |
| M8 Plugin API and templates | implemented; the walkthrough in "Try the release pipeline" on Windows, Linux and macOS pending (author) |
| M9 Platform hardening and compatibility matrix | implemented; pending (author): the matrix on each OS, the real FreeBSD and Apple Silicon runs, agreeing the budget, CI |
| M10 Documentation | spec and guides written in English and Russian; author review pending |
| M11 Release 1.0 | implemented: version 1.0.0, spec 1 and format 1 frozen, CHANGELOG, the release workflow, the release build and smoke verified on Linux x86_64; pending (author): the CI dry run, the tag `v1.0.0`, reviewing and publishing the draft, see RELEASING.md |

---

## M0 — Workspace foundation

**Depends on:** —

- Replace the `cargo new` stub with a Cargo virtual workspace. Proposed
  crates (final names are fixed in the M0 plan):
  - `crates/equil-format` — profile, manifest, release manifest, storage
    layout, BLAKE3 hashing, Ed25519 signatures, placeholder substitution;
  - `crates/equil-api` — wire types of the launcher API and of the optional
    Yggdrasil section, HTTP client;
  - `crates/equil-core` — headless launcher logic;
  - `crates/equil-ui` — GPUI views;
  - `crates/equilauncher` — public library facade and plugin API, plus the
    plugin-free demo binary;
  - `prestarter/` — prestarter binary, a separate Cargo workspace;
  - `crates/equil-publisher` — publisher binary (`publish`,
    `publish-launcher`, `keygen`, `serve --memory`);
  - `docs/` — `openapi.yaml`, plus the spec and guides in mirrored
    `docs/en/` and `docs/ru/` trees;
  - `templates/` — launcher template and client repository template.
- `rust-toolchain.toml` (pinned stable), `rustfmt.toml`, clippy settings,
  `LICENSE` (GPL-3.0), README stub.
- Our CI: `fmt`, `clippy -D warnings`, tests on Linux, Windows, macOS.
- Shared conventions: error types, logging setup (file logging only when
  enabled).

**Done when:** `cargo build`, `cargo test`, `cargo clippy` for the whole
workspace are green in CI on all three OSes.

## M1 — Formats and spec draft

**Depends on:** M0

- **Profile format** (in the client repository): Java per OS/arch, main
  class, ordered classpath, optional module path, JVM and game args with
  placeholders, natives dir, working dir, per-OS/arch sections,
  optional Minecraft version (data only: the publisher takes the asset
  index from Mojang's version JSON, the launcher shows it as the server's
  version), optional `test` flag (a test server), `strict` list, `linked`
  list (default `["config"]`, may be empty, `*` = whole directory),
  optional mod groups, optional auth JVM argument.
- **Manifest:** files (path, BLAKE3, size, category, OS/arch filter, optional
  group), launch description, Minecraft version, asset index reference,
  detached Ed25519 signature. Decide rollback protection (e.g. sequence
  number).
- **Release manifest:** project build id; launcher and prestarter artifacts
  per OS/arch, including the Linux AppImage variant of the launcher.
- **Storage layout:** content-addressed objects, stable manifest paths. The
  refs of test profiles live under the `test/` prefix, which is not publicly
  readable (one storage rule for all test servers). A tester reads such a
  ref through a URL with an access query that the backend signs with the
  storage's own means (S3 presign, CDN signed URL), valid at least 5
  minutes; the storage only checks that signature. Objects stay public.
- Streaming BLAKE3, Ed25519 sign/verify against a key list, placeholder
  substitution.
- **Spec draft (English), OpenAPI 3.1:** meta (spec version, required
  launcher build, release manifest location, storage locations, project
  info, public key for the demo binary's trust-on-first-use); login with
  steps `form` / `external`; refresh; logout; account (username,
  UUID, skin URL); profiles (with an optional version line that the backend
  copies from the profile manifest, and a `test` flag: the backend lists a
  test server only to players with the right, with a signed `manifest_url`,
  and refuses to start it for others with `403`); game sessions create /
  extend / revoke;
  one error format; spec-version handshake; optional Yggdrasil section
  marked "needed for authlib-injector or a patched authlib".

**Done when:** round-trip and golden-file tests for every format; tampered
signature/hash tests fail verification as expected; the OpenAPI document
lints clean.

## M2 — Publisher: `publish` and `keygen`

**Depends on:** M1

- Read a client repository holding one or more profiles; re-hash **every**
  file on every run.
- Download Mojang assets for the asset index of the profile's Minecraft version
  (the only thing ever fetched from Mojang) and treat them as published
  objects.
- Upload only missing objects. Storage targets: local directory,
  S3-compatible.
- Build and sign manifests; upload manifests last (atomic switch); optional
  webhook after success.
- Test profiles: the ref goes to `test/profiles/<id>/current.json`. A
  profile that turns test or public gets its ref moved, and its sequence
  keeps growing.
- `keygen` for Ed25519 key pairs.

**Done when:** a fixture client publishes into a temp storage; a second run
uploads nothing; the M1 verification code accepts the result; a tampered
object or manifest is rejected.

## M3 — Demo backend: `serve --memory`

**Depends on:** M1, M2

- The launcher API from the spec, in memory; accepts any login and password;
  a test switch to require an extra login step, so the step UI can be
  exercised.
- Profiles and storage served from a local directory produced by `publish`.
- Test servers: the profiles published under `test/`, and
  `--tester <username>`. Only a tester gets them in `/profiles` (with
  `test: true`) and may start them (others get `403`). Their refs are served
  only with the short-lived key that the listed `manifest_url` carries
  (`--ref-key-ttl-secs`, default 300).
- Game sessions with TTL, extend and revoke.
- Optional Yggdrasil section, so a local Minecraft server with
  authlib-injector accepts clients.
- Binds to localhost by default; prints a clear "not for production"
  warning.

**Done when:** a scripted flow (login → profiles → session create / extend /
revoke) passes against it; it is used as the backend of all later
integration tests.

## M4 — Launcher core (headless)

**Depends on:** M1, M2, M3. Each step may get its own plan.

1. **API client and accounts** — login steps; tokens: a long-lived refresh
   token per account in the OS secret store (fallback: file readable only by
   the user, with a notice; `secret_store` in `<data>/launcher.toml` remembers
   the probe: a first working probe writes `"os"`, any failed probe writes
   `"file"` for good, `"os"` by hand tries the OS store again), a
   short-lived launcher API access token, a per-launch game token;
   `max_accounts` (default 3); switching on the fly without affecting running
   games.
2. **Data directory and instances** — default `%APPDATA%\<project_name>` on
   Windows, `~/.<project_name>` elsewhere; pointer file at the default
   location when moved; moving data; inter-process locks for profile sync
   and running games, so launcher processes never collide; one launcher runs
   every game (M6 hands a second start over to it).
3. **Downloads and sync** — `parallel_downloads` (default 10) async tasks;
   progress events (bytes, speed); hashing while streaming; `strict` / `once`
   rules; extras deleted only inside strict paths; Java directory always
   strict; optional mod groups (disabled group files inside strict paths are
   deleted); assets shared per index with `virtual` / `map_to_resources`;
   retries and resume; the contact lines of the last verified manifest kept
   in the data directory for errors before the backend answers. Play takes
   `manifest_url` from a fresh `GET /profiles`, so it may expire and a
   profile that left the list cannot be started; the launcher never shows
   or logs the query of a `manifest_url`. Play reports its phase
   (preparing, waiting for the sync lock, checking, downloading, starting,
   running) and can be cancelled until the game starts: a cancel releases
   the locks, starts no game session and keeps partial downloads, which the
   next Play resumes.
4. **Verification state and watchers** — verify on Play for the selected
   profile only; "verified" state tied to the optional-mod selection; OS
   change notifications on strict paths and Java; skip re-hashing when
   nothing changed; kill the game on modification during play.
5. **Launch and game session** — command line purely from the profile
   (per-OS sections, placeholders including values the backend returns for
   the game session, `${max_memory}`, auth JVM argument when not `None`;
   natives are never extracted); clear `JAVA_TOOL_OPTIONS`, `JDK_JAVA_OPTIONS`, `_JAVA_OPTIONS`;
   spawn; in debug mode, keep each running game's output in a bounded
   in-memory log (last 5,000 lines or 2 MiB, never on disk); several games at
   once, but never one profile twice with the same account; game session
   create, extend while the game runs, revoke on exit.
6. **Alt copies** — an alt is a second or third account on a profile that is
   already running; folders from `linked` become directory links (support
   detected first, copy fallback with a warning); the rest is copied with
   copy-on-write clones where supported, else a normal copy; deleted on game
   exit without following links; leftovers removed at the next start.

**Done when:** headless end-to-end tests against `serve --memory` pass,
using a stub "java" that records its arguments; real clients (1.7.10 Forge
and a current Fabric or NeoForge) start through a dev harness.

## M5 — GUI design (with the author)

**Depends on:** M4

- Design session with the author, with mockups: login and its steps,
  account switcher, server (profile) list with optional mods and the test
  servers tab, Play, progress (bytes, speed) and cancel, settings (debug
  console, data directory, RAM slider, tray), error display with copying,
  prestarter update window, tray menu.
- Decided by the author: the project sets the UI language in
  `launcher.toml` (`language`, else `default_language`, built-in English);
  one RAM value for all servers; Cancel during preparation, checking and
  download; «Скопировать» next to error details copies the whole log text,
  since one error cannot be singled out of it (the game's console for a
  game error, else the launcher's own log of this run), and the logs view
  copies its console;
  selectable text in every text view; the test servers tab only when the
  player has access to at least one test server.

**Done when:** the author approves the GUI design.

**Result:** approved. Mockups and the design document are kept locally in
`docs/superpowers/specs/` (git-ignored). Custom window title bar, compact
desktop scale, server cards with the test servers tab, the project's own
logo with a backlight PNG.

## M6 — GUI implementation and demo binary

**Depends on:** M5

- GPUI pinned exactly. Screens as designed in M5. Fonts, icons and images
  are compiled into the binary; the launcher depends on no third-party
  service. UI in Russian and
  English: the project picks one with `language` in `launcher.toml` (M8),
  and `default_language` (built-in `en`) applies only when `language` is
  not set; the demo binary uses English. No OS-locale detection and no
  language setting for the player.
- Window: one fixed size, the M5 frame of 960×600 (min = max, so tiling
  window managers float it), with minimise and close only; no adaptive
  layout, a project that wants another layout writes its own front end.
- Tray: one icon. With hiding on, the launcher hides to the tray while a
  game runs, also when its window is closed during a game; with no game
  running the close button quits. In tray mode it keeps no window and stays
  near idle. Hiding is a setting, off by default (`hide_to_tray` in
  `launcher.toml` sets the default). «Открыть лаунчер» always shows
  the launcher window, also while games run; the launcher never brings a
  game window forward.
- One launcher process: a second start shows the running launcher's window
  and exits. In that window the player switches servers and accounts and
  starts more games; Play refuses a server that the current account already
  plays.
- Debug mode: each running game's output is kept in a bounded in-memory
  buffer (M4; nothing on disk) and shown live in the logs view, which
  switches between the consoles of the running games (server and account).
  The launcher writes no game logs. Game lines are shown and copied exactly
  as the game printed them; only the launcher's own lines (the start and
  exit markers, its own log) carry a local time.
- RAM slider: 512 MB steps with a mark per GB; upper bound
  `min(16 GB, 60 % of physical RAM)`, rounded down to the step; lower bound
  1 GB, default 4 GB, fixed at the lower bound if the upper bound is below
  it; one value for all servers, kept in the launcher settings.
- Server list: each server's name and its Minecraft version (`version` of
  `/profiles`, copied from the profile manifest), shown verbatim. Servers
  with `test: true` are listed only on a separate tab «Тестовые серверы»,
  which exists only when the player has access to at least one test server
  (the backend lists only those); the launcher decides no rights itself.
  Every manifest fetch (mod groups, Play) takes `manifest_url` from a fresh
  `GET /profiles`.
- Play: «Отмена» while Play prepares, waits for the sync lock, checks or
  downloads files (the M4 phases); the next Play resumes partial downloads.
  Once the game starts there is nothing to cancel.
- Text: all text the launcher shows (messages, errors and their details,
  logs) can be selected with the mouse, copied with Ctrl+C and selected whole
  with Ctrl+A (Cmd on macOS). Error dialogs have «Скопировать» next to
  «Подробности», which copies the whole log text, as a single error cannot
  be singled out of it: the game's console for a game error, otherwise the
  launcher's own log of this run, kept in memory and bounded. The logs view
  copies the selected console.
- Account skin with disk cache; backend errors shown verbatim; admin
  contacts in errors come from the manifest for Play errors and from the
  lines kept by M4 for start errors (none before the first verified
  manifest).
- Play disabled until the prestarter reports its check finished (stubbed
  until M7).
- Demo binary: asks for the backend URL, pins the key on first use, shows a
  permanent demo badge, no prestarter, no self-update.
- Measure idle CPU/RAM in tray mode with a game running (the steps are in
  the README, "Measure the performance budget").

**Done when:** the demo binary plus `serve --memory` give the full flow
(login → choose server → Play → game → exit) on Windows, Linux and macOS;
the README's "Try the demo" is the script for it.

## M7 — Prestarter, self-update, release pipeline

**Depends on:** M2, M6

- Prestarter: small UI (toolkit chosen in the M7 plan), compiled-in config.
- The prestarter window has one fixed size, 380×236 as in M5: min = max, not
  resizable, no maximise.
- First run: download the launcher into the data directory with a progress
  bar, then start it.
- Normal run: start the launcher immediately, check in the background
  (required build from the backend, launcher BLAKE3 vs signed release
  manifest). No update → exit. Update → close the launcher, progress bar,
  write the new file at the same path with the same name, delete the old
  one, start it, exit. A launcher started while another one runs
  hands over to it (M6); an update then closes the running launcher only
  when no game runs, otherwise it waits for the next start.
- Windows: rename the old file aside while an old launcher process still
  runs; delete it later.
- Linux: plain launcher binary by default; on a system conflict switch to
  the launcher AppImage and remember it.
- Launcher started directly → starts the prestarter and exits (not the demo
  binary).
- Launcher updates the prestarter after it has exited; skips with a notice
  if its location is not writable.
- Prestarter ↔ launcher signalling: "check finished", "close for update".
- `--debug` flag: prestarter and launcher write their own logs to files in
  the data directory.
- Publisher `publish-launcher`: upload artifacts, sign the release manifest.

**Done when:** an update from build N to N+1 works end to end on Windows,
Linux (plain binary and AppImage), macOS and FreeBSD.

## M8 — Plugin API and templates

**Depends on:** M6, M7

- `Launcher::new().plugin(..).run()`; plugin trait with hooks: start,
  login, profile list, pre-launch (command line, environment), game exit and
  crash; adding and replacing screens; internals deliberately exposed. One
  example plugin.
- Launcher template repository: `launcher.toml` (backend URL,
  `project_name`, public keys, `max_accounts`, `parallel_downloads`,
  `ram_cap_gb` (default 16), `ram_share_percent` (default 60; replaces
  `ram_reserve_gb`, author approval pending), tray default, `language`,
  `default_language`); the project's branding (logo, name, gold accent,
  fonts, and a backlight PNG for the logo, at least 400 px, better 800 px;
  EquilCraft uses its `ui_logo_glow.png`); `build.rs`
  embedding and build id; GitHub and Gitea Actions building every target
  (Windows, macOS, Linux x86_64/aarch64, FreeBSD): the launcher as plain
  binaries plus a Linux AppImage, the prestarter as `.exe`, `.app`, Linux
  AppImage and plain binaries; optional code signing via secrets; then
  `publish-launcher`.
- Client repository template: example profiles (1.7.10 and the latest
  version) whose default JVM args include `-XX:+DisableAttachMechanism`;
  workflow on push and `workflow_dispatch` running `publish`.

**Done when:** following only the docs, a new project goes from the
templates to its own working, branded launcher against `serve --memory`.

## M9 — Platform hardening and compatibility matrix

**Depends on:** M7, M8

- FreeBSD builds in CI; tray (StatusNotifierItem) on Linux and FreeBSD;
  secret-store fallbacks; links and copy-on-write per filesystem.
- Verify the expectation that files downloaded by the prestarter carry no
  Mark-of-the-Web / quarantine, so only the prestarter needs signing.
- Apple Silicon.
- Minecraft matrix: 1.7.10 (Forge with LWJGL2, and with an LWJGL3
  replacement), 1.12.2 Forge, 1.16.5, 1.20.1 Forge and Fabric, latest
  NeoForge and Fabric; each with the Java version it needs.
- Performance budget (numbers agreed with the author): startup time, idle
  RAM in tray, sync throughput. Proposed, author approval pending (release
  build, warm start):
  - first frame <= 1000 ms and prestarter hand-over <= 300 ms;
  - in tray with one game running, over 60 s: CPU <= 0.5 % of one core, RSS
    <= 150 MiB and changing by <= 10 MiB;
  - `sync_bench` defaults (2000 x 512 KiB): cold >= 150 MiB/s, warm verify
    >= 500 MiB/s.
  How to measure: the README, "Measure the performance budget". The matrix
  entries and how to run them: `docs/en/compatibility.md`.

**Done when:** the matrix passes and the budget is met.

## M10 — Documentation in English and Russian

**Depends on:** M8 (the spec part may start after M3)

- Spec (OpenAPI and formats) in English and Russian.
- Guides: implementing a backend (including test servers, signed URLs and
  the storage rule for `test/`); client repository and publishing
  (including storage and CDN caching guidance for manifests); launcher
  template and branding; writing plugins.
- README.

**Done when:** the author has reviewed them, and the Russian and English
versions match.

## M11 — Release 1.0

**Depends on:** M9, M10

- One version for the launcher library and the publisher; spec version
  frozen for the release.
- Changelog; releases of the publisher, the demo binary and the templates.

---

## Open technical decisions

Settle each in its milestone's plan. Ask the author if the choice changes
behaviour.

- **M0:**
  - final crate names;
  - GPUI dependency source. crates.io `gpui` 0.2.2 is from October 2025.
    The options are a git pin to a Zed commit, or the `gpui-pre` crates
    that `gpui-component` uses. Either way, pin exactly.
- **M1:** manifest encoding (JSON by default), signature file format,
  rollback protection.
- **M4:**
  - crates for the HTTP client, file watcher and secret store;
  - how async I/O integrates with GPUI's executor;
  - resume, retry and timeout policy.
- **M6** (settled with the author):
  - tray: `ksni` on Linux and FreeBSD, `tray-icon` on Windows and macOS;
    their events reach the UI through a channel, nothing polls;
  - logging: the launcher keeps its own log of the current run in memory
    (bounded) for «Скопировать»; no crash dialog, a panic aborts (the release
    profile) with its message on stderr, and M7's `--debug` writes files;
  - a second start: an exclusive lock file plus a Unix socket or a Windows
    named pipe in the default data directory, on tokio, no new crate; M7's
    prestarter signals use the same channel;
  - selectable text: our own element on `StyledText::with_highlights` and
    `TextLayout::index_for_position`, one selection in the whole app;
  - still open: the mod list's manifest uses the storage's `ETag` when it
    sends one, with no spec requirement, until the author's final answer;
  - still open: Linux min = max window size: the pinned GPUI sets only the
    minimum on X11 and Wayland.
- **M7** (settled):
  - the prestarter's UI toolkit is egui/eframe (small, instant start);
  - prestarter ↔ launcher signalling uses M6's one-process channel as request
    lines (`show`, `check-finished`, `close-for-update`); only
    `close-for-update` gets a reply, `closing` or `busy`.
- **M9** (settled in the M9 design): FreeBSD binaries are built and checked
  inside a FreeBSD 14.3 VM (`vmactions/freebsd-vm`) on a GitHub runner, and on
  a FreeBSD host runner for Gitea; cross-compiling is rejected because GPUI
  needs a FreeBSD sysroot with its X11 and Wayland libraries. The matrix runs
  through the dev harness (`--ready`), not a separate runner. When the OS
  secret store fails any probe, the launcher switches to the file as a whole
  and writes `"file"` to `launcher.toml` for good (never over a file it
  cannot read or parse); a value the working OS store refuses goes to
  `secrets.json` on its own, without a change of `launcher.toml`.
- **M11** (settled in the M11 design): SemVer, one version for the library, the
  publisher and the prestarter; the release is a draft GitHub release made
  from a `v*` tag, and a manual run of the workflow is a dry run; the CHANGELOG
  is English only; `Cargo.lock` and `prestarter/Cargo.lock` are committed, and
  the release builds use `--locked`.

## Known risks

- GPUI is pre-1.0 and changes often. Expect pinning and occasional
  migration work.
- Tray availability on Linux and FreeBSD desktops varies, which is why the
  "don't hide to tray" setting exists.
- Old clients (1.7.10, LWJGL2) on macOS aarch64 and FreeBSD depend entirely
  on what the admin ships, e.g. an LWJGL3 replacement.
- Losing the Ed25519 private key means shipping a new launcher build with a
  new public key.
- Self-update relies on its part of the spec never changing: the required
  build, the release manifest and the signature format. If it ever changes,
  old launchers cannot update themselves and players reinstall by hand.
- Files the prestarter downloads itself carry no Mark-of-the-Web or
  quarantine flag (tested in M9, `download_marks`), so only the prestarter
  needs code signing. Caveat: the test shows that the launcher sets no mark;
  it does not show how Windows Smart App Control treats an unsigned or
  unknown binary, which the author checks by hand.
- The Windows Credential Manager keeps at most 2560 bytes per secret. The
  launcher stores a refresh token there as a 2-byte marker plus UTF-8, so up
  to 2558 bytes of UTF-8 fit; a longer token (or any value the OS store
  refuses) is kept in `secrets.json` in the data directory. Known limit: a
  backend that wants its tokens in the Windows OS store keeps them at most
  2558 bytes long.
- Windows junctions for `linked` files are not implemented; they wait for a
  dependency decision by the author.

## Later (not part of 1.0)

- Reference production backend, as an example only.
- Lua as a second, limited plugin tier.
- HTTP/3 support.
