# AGENTS.md

Minecraft launcher for server projects (GravitLauncher replacement), GPL-3.0. Priorities: light, reliable.

- The launcher is Rust + GPUI, built per project with plugins as Rust crates.
- Each project's own backend implements our HTTP+JSON spec. Files are served from static storage.
- A CI publisher hashes, signs and uploads client builds. A prestarter installs and updates the launcher.

Work order: `ROADMAP.md`, then the approved plan of the current milestone. Spec: `docs/`. Dependencies: `.agents/deps.md`. Deploy to players: `.agents/deploy.md`.

## Ask first

Stop and ask the author before any deviation from AGENTS.md, ROADMAP.md or the approved plan. That covers:
- an unplanned dependency;
- a format, API or behaviour change;
- an unrequested feature;
- skipping or reordering steps;
- workarounds: disabled lints or tests, `unwrap`/`expect` on real errors, ignored errors.

Also ask when something is ambiguous, or after 2 failed attempts. Format: "Checked X. Blocked on Y. Options A/B, I recommend A because Z."

## Invariants

- The launcher knows only the compiled-in backend URL. Every other URL comes from the backend.
- Players download only from the project's storage. Only the publisher fetches external files (Mojang assets, in CI).
- Trust chain: compiled-in Ed25519 keys → signed manifest → BLAKE3 per file. Never skip verification.
- No Minecraft-version-specific code. Launch only from the profile.
- Files:
  - `strict` (admin list): full hash check, delete extras;
  - `once`: presence only, never overwritten;
  - everything else: untouched;
  - the Java dir is always strict.
- Alt copies: never follow links when deleting.
- The launcher update check runs only at start, in the prestarter.
- No compatibility layers. The spec version must match exactly.
- Do what the admin's config says. Validate only to avoid crashes.
- In tray mode: no window, near idle, no polling.
- Switching accounts never affects running games.
- Never log or commit tokens, passwords or private keys.

## Never add

- offline mode, obfuscation, anti-cheat, anti-inject;
- a bundled authlib-injector or any agent;
- Lua, WASM or dylib plugins;
- deb, rpm, AUR or pkg packages;
- player JVM args;
- game logs written by the launcher;
- bans or 2FA logic in the launcher;
- OpenBSD, NetBSD.

Later, not now: production backend, HTTP/3, Lua.

## Settled, don't re-propose

- HTTP+JSON, not gRPC, QUIC or binary formats.
- Plugins are Rust crates compiled in.
- BLAKE3 for files; Ed25519 signatures.
- Full re-hash on every publish.
- Verify on Play, selected profile only. No mtime caching; only the file watcher may skip re-hashing.
  - Exception, macOS only (`crates/equil-core/src/verify/stamp.rs`): a watcher may dismiss an event on a path whose lstat stamp (dev, ino, mode, nlink, owner, size, mtime, ctime) is unchanged since its watch began. Stamps are taken only on the device where a clone works, so never on FAT or exFAT. A stamp only dismisses events: it caches no hash and never makes Play skip hashing. Why: XNU's `clonefile` emits an FSEvents event for the source of an APFS clone, so cloning an alt copy killed the game running in the real client. Removing the stamps brings that back (e2e `a_runtime_used_by_an_alt_copy_is_not_changed`, `one_launcher_runs_several_games`).
- No server of ours.
- Our own profile format, not Mojang's version JSON.

## Layout

```
crates/equil-format     profile, manifests, storage layout, hashing, signatures, placeholders
crates/equil-api        launcher API + Yggdrasil wire types, HTTP client
crates/equil-core       headless: accounts, sync, verify, launch, sessions, alts
crates/equil-ui         GPUI views
crates/equilauncher    public lib + plugin API, demo bin
crates/equil-publisher  publish, publish-launcher, keygen, serve --memory
prestarter/            separate workspace
docs/openapi.yaml, docs/en/, docs/ru/   spec + third-party guides, mirrored
templates/             launcher and client repo templates
```

## Checks

Run in the root and in `prestarter/`. All must pass before a commit.

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # prestarter/: no --workspace
cargo test --workspace                                  # prestarter/: no --workspace
```

## Code

- TDD for formats, the publisher and the core.
- Typed errors in libs. No `unwrap`/`expect`/`panic` outside tests, except for impossible states, with a comment why.
- Every `unsafe` block needs a `// SAFETY:` comment.
- async only for network and disk I/O.
- Small modules, split by responsibility.
- Tests never use the real network. Use `serve --memory`, fixtures and temp dirs.
- Comments in English, only where the intent is not obvious.

## Language

- English: code, comments, commits, design docs, plans, AGENTS.md, ROADMAP.md.
- English and Russian, in the same commit: the spec and third-party docs.
- Russian: replies to the author.

## Git

Conventional commits, one per plan task. Never push or rewrite history unless asked.

## Done

- Tests cover the change, and all checks pass.
- Touched docs are updated, in Russian too where required.
- No unapproved deviation.
- On milestone completion, ROADMAP status is updated.

## Tasks

Track work in Beads (`bd`), not markdown TODO lists: `bd ready`, `bd show <id>`, `bd update <id> --claim`, `bd close <id>`. `bd prime` gives full context. `bd remember` stores persistent notes.

## PDCA models: claude
- plan: opus xhigh
- do: sonnet high
- check: opus xhigh
- act: sonnet medium
- review: epic
- merge: opus medium
- parallel: yes
