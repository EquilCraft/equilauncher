# Deploy

"Deploy" ("задеплой") the launcher means releasing a commit of this repository to EquilCraft's players. Nothing here deploys by itself: the release goes through `EquilCraft/launchbuild`, the launcher repository made from `templates/launcher`, which pins this repository as its submodule `equilauncher/`. The author keeps a clone of it next to this one, at `../launchbuild`.

This is not a `v*` tag of this repository: that makes the GitHub release of equilauncher itself (publisher, demo, templates), see `RELEASING.md`.

## What a push sets off

1. A push to `master` of launchbuild runs its `.github/workflows/release.yml`: every platform is built, the build number is the run number, and the files are uploaded as workflow artifacts. CI holds no key and publishes nothing.
2. When the run succeeds, a webhook tells the production server. It builds `equil-publisher` at the equilauncher commit the run's submodule points to, checks the artifacts and publishes them with the signing key, which never leaves the server. A lost webhook is caught by an hourly timer.
3. Players get the new launcher at the next start of the prestarter.

So every push to launchbuild `master` goes to all players. There is no staging step. The server side is in equilbackend `docs/deploy.md`, "Launcher releases".

## Before

- The author asked for a deploy in this conversation. Approval of a commit or a push is not approval of a deploy.
- The change is committed here and every check of AGENTS.md passes, in the root and in `prestarter/`.
- Everything uncommitted is deployed, the author's own work included (the author's decision). Commit it all, one conventional commit per topic: your change apart from theirs, and theirs split by what it does. A shared file such as `CHANGELOG.md` is split by staging each commit's lines on their own, for example with `git hash-object -w` and `git update-index --cacheinfo`. The checks run on the whole tree before the first commit.

## Steps

1. Here: commit (one conventional commit per task) and `git push origin master`.
2. In `../launchbuild`, on a clean `master`: `git pull --ff-only`, then move the submodule:

   ```sh
   git -C equilauncher fetch origin
   git -C equilauncher checkout <sha>
   ```

3. Carry over what the new commits changed for a launcher repository:
   - `git -C equilauncher diff <old>..<sha> --stat -- templates/launcher` and the `CHANGELOG.md` entries: keys of `launcher.toml`, `build.rs`, `.cargo/config.toml`, `rust-toolchain.toml`, the workflow. Example: launchbuild `70231a2` dropped `hide_to_tray` from `launcher.toml`.
   - The locks. Both must resolve with `--locked`:

     ```sh
     cargo metadata --locked --format-version 1 >/dev/null
     (cd prestarter && cargo metadata --locked --format-version 1 >/dev/null)
     ```

     If one fails (a dependency was added or bumped), let Cargo update the lock (`cargo check`) and keep the versions of equilauncher's own lock files. launchbuild's locks were seeded from them (`aecacb4`).
   - `cargo check --locked` in the root and in `prestarter/` (the README's "Building locally" has the full checks).
4. Commit `build: move equilauncher to <short sha>`. The body says what players get and what else changed (template keys, locks), or that the locks and the template are unchanged. Then `git push origin master`.
5. Watch the run: `gh run list -R EquilCraft/launchbuild --workflow release.yml`, then `gh run watch <id> -R EquilCraft/launchbuild`. A failed run publishes nothing: report it, fix the cause and push again. Whether the server published can be seen only on the server (equilbackend `docs/deploy.md`, "Running it"). Tell the author the run number, which is the build number.

## Don't

- Don't re-run a published run to publish it again: its build number is live, so the server skips it. Push a commit or use "Run workflow" for a new number.
- Don't change, in launchbuild, the workflow path, the branch `master`, the submodule path `equilauncher`, the artifact `release-artifacts` or "build number = run number" without changing equilbackend `deploy/launcher-publish.sh`.
- Don't touch `public_keys` in launchbuild's `launcher.toml` as part of a deploy: a build without the production key can never update again (launchbuild README, "The signing key").

## Rollback

- Fastest, on the server: add the bad build number to `LAUNCHER_REJECTED_BUILDS` and publish again (equilbackend `docs/deploy.md`, "Rolling back a launcher release"). It needs the older run's artifacts, which GitHub keeps for 90 days.
- From here: move launchbuild's submodule back, or revert the bad commit here and move it forward, then push. The new run gets a higher number and is published like any other.
