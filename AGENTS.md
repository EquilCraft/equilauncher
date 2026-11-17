# AGENTS.md

Minecraft launcher for server projects (GravitLauncher replacement), GPL-3.0. Priorities: light, reliable.

- The launcher is Rust + GPUI, built per project with plugins as Rust crates.
- Each project's own backend implements our HTTP+JSON spec. Files are served from static storage.
- A CI publisher hashes, signs and uploads client builds. A prestarter installs and updates the launcher.

Work order: `ROADMAP.md`, then the approved plan of the current milestone. Spec: `docs/`. Dependencies: `.agents/deps.md`.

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
- No server of ours.
- Our own profile format, not Mojang's version JSON.

## Layout

```
crates/equi-format     profile, manifests, storage layout, hashing, signatures, placeholders
crates/equi-api        launcher API + Yggdrasil wire types, HTTP client
crates/equi-core       headless: accounts, sync, verify, launch, sessions, alts
crates/equi-ui         GPUI views
crates/equilauncher    public lib + plugin API, demo bin
crates/equi-publisher  publish, publish-launcher, keygen, serve --memory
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

<!-- BEGIN BEADS INTEGRATION v:1 profile:minimal hash:1105d646 -->
## Beads Issue Tracker

This project uses **bd (beads)** for issue tracking. Run `bd prime` to see full workflow context and commands.

### Quick Reference

```bash
bd ready              # Find available work
bd show <id>          # View issue details
bd update <id> --claim  # Claim work
bd close <id>         # Complete work
```

### Rules

- Use `bd` for ALL task tracking — do NOT use TodoWrite, TaskCreate, or markdown TODO lists
- Run `bd prime` for detailed command reference and session close protocol
- Use `bd remember` for persistent knowledge — do NOT use MEMORY.md files

**Architecture in one line:** issues live in a local Dolt DB; sync uses `refs/dolt/data` on your git remote; `.beads/issues.jsonl` is a passive export. See https://github.com/gastownhall/beads/blob/main/docs/core-concepts/sync-concepts.md for details and anti-patterns.

## Agent Context Profiles

The managed Beads block is task-tracking guidance, not permission to override repository, user, or orchestrator instructions.

- **Conservative (default)**: Use `bd` for task tracking. Do not run git commits, git pushes, or Dolt remote sync unless explicitly asked. At handoff, report changed files, validation, and suggested next commands.
- **Minimal**: Keep tool instruction files as pointers to `bd prime`; use the same conservative git policy unless active instructions say otherwise.
- **Team-maintainer**: Only when the repository explicitly opts in, agents may close beads, run quality gates, commit, and push as part of session close. A current "do not commit" or "do not push" instruction still wins.

## Session Completion

This protocol applies when ending a Beads implementation workflow. It is subordinate to explicit user, repository, and orchestrator instructions.

1. **File issues for remaining work** - Create beads for anything that needs follow-up
2. **Run quality gates** (if code changed) - Tests, linters, builds
3. **Update issue status** - Close finished work, update in-progress items
4. **Handle git/sync by active profile**:
   ```bash
   # Conservative/minimal/default: report status and proposed commands; wait for approval.
   git status

   # Team-maintainer opt-in only, unless current instructions forbid it:
   git pull --rebase
   git push
   git status
   ```
5. **Hand off** - Summarize changes, validation, issue status, and any blocked sync/commit/push step

**Critical rules:**
- Explicit user or orchestrator instructions override this Beads block.
- Do not commit or push without clear authority from the active profile or the current user request.
- If a required sync or push is blocked, stop and report the exact command and error.
<!-- END BEADS INTEGRATION -->

<!-- BEGIN BEADS CODEX SETUP: generated by bd setup codex -->
## Beads Issue Tracker

Use Beads (`bd`) for durable task tracking in repositories that include it. Use the `beads` skill at `.agents/skills/beads/SKILL.md` (project install) or `~/.agents/skills/beads/SKILL.md` (global install) for Beads workflow guidance, then use the `bd` CLI for issue operations.

### Quick Reference

```bash
bd ready                # Find available work
bd show <id>            # View issue details
bd update <id> --claim  # Claim work
bd close <id>           # Complete work
bd prime                # Refresh Beads context
```

### Rules

- Use `bd` for all task tracking; do not create markdown TODO lists.
- Run `bd prime` when Beads context is missing or stale. Codex 0.129.0+ can load Beads context automatically through native hooks; use `/hooks` to inspect or toggle them.
- Keep persistent project memory in Beads via `bd remember`; do not create ad hoc memory files.

**Architecture in one line:** issues live in a local Dolt DB; sync uses `refs/dolt/data` on your git remote; `.beads/issues.jsonl` is a passive export. See https://github.com/gastownhall/beads/blob/main/docs/core-concepts/sync-concepts.md for details and anti-patterns.
<!-- END BEADS CODEX SETUP -->
