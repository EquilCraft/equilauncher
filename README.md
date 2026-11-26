# equilauncher

A light, reliable Minecraft launcher for server projects, a replacement for
GravitLauncher. It is built per project in Rust with GPUI; each project's own
backend implements our HTTP+JSON spec, and game files are served from static
storage and verified through signed manifests and BLAKE3 hashes.

## Status

Pre-alpha, see [ROADMAP.md](ROADMAP.md). Specification: [English](docs/en/spec/README.md), [Russian](docs/ru/spec/README.md).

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

## Try the demo

The demo launcher (`equilauncher`) plus the in-memory demo backend
(`equil-publisher serve --memory`) give the whole flow on your machine: log in,
choose a server, Play, the game, exit. You need the Rust toolchain of
`rust-toolchain.toml`, a client to publish and a Java runtime for it (step 2).

Build both programs once and put them on the `PATH` of your shell (on
Windows the files are `target\debug\equil-publisher.exe` and
`equilauncher.exe`):

```sh
cargo build -p equil-publisher -p equilauncher
export PATH="$PWD/target/debug:$PATH"
```

Then work in a scratch directory outside the repository; the paths below are
relative to it. Keep one shell for `serve` and another for the launcher.

1. Make a signing key. The command prints the public key and writes the secret
   key to the file; it never overwrites a file and does not create folders:

   ```sh
   equil-publisher keygen demo.key
   ```

2. Lay out a client repository, one folder per profile (the full format is in
   [docs/en/spec/repository.md](docs/en/spec/repository.md) and
   [docs/en/spec/profile.md](docs/en/spec/profile.md)):

   ```
   repo/
     main/
       profile.toml
       client/            the files of the game: jars, libraries, mods
     runtimes/
       java-25-linux-x86_64/   a Java runtime for your platform
   ```

   `profile.toml` names the main class and the class path; the Java runtime
   folder is `<java.dir>-<os>-<arch>` of `java.dir` in the profile. A minimal
   profile (the key names are in
   [the profile spec](docs/en/spec/profile.md)):

   ```toml
   main_class = "net.minecraft.client.main.Main"
   classpath = ["libraries/client.jar"]
   jvm_args = ["-cp", "${classpath}"]

   [java]
   dir = "runtimes/java-25"
   executable = "bin/java"
   ```

   The launcher has no code for any Minecraft version, so the profile must
   carry the whole command line. Set `test = true` in a profile to list it on the
   "Test servers" tab. Setting `minecraft_version` makes `publish` fetch the
   assets from Mojang, so it needs the network; leave it out for an offline
   run, with a client that does not need assets.

3. Publish the repository to a storage directory (the directory is created):

   ```sh
   equil-publisher publish --repo repo --storage storage --key-file demo.key
   ```

   Without `--key-file` the key is read from the `EQUIL_SIGNING_KEY`
   variable. Publishing again uploads only what changed. `--webhook <URL>`
   calls a URL with a POST when everything is published.

4. Start the demo backend over the storage. It accepts any password and keeps
   its state in memory, so it is for demos only:

   ```sh
   equil-publisher serve --memory --storage storage
   ```

   It listens on `127.0.0.1:8080`; `--bind <ADDR>` changes that. Options:
   - `--tester <USERNAME>` (repeatable): that login sees and may play the
     profiles with `test = true`. Anyone else sees only the public ones.
   - `--extra-step form` asks for one more login step, a code (any code is
     accepted); `--extra-step external` asks for a browser step, confirmed by
     opening its URL. Without the option the login is a name and a password.
   - `--access-ttl-secs`, `--session-ttl-secs`, `--ref-key-ttl-secs` shorten
     the token and key lifetimes to try refresh and expiry.

   Run `equil-publisher serve --help` for the full list. Use the same
   `--storage` that `publish` wrote to.

5. Start the launcher from another shell:

   ```sh
   equilauncher
   ```

6. Walk the flow. On the first start the launcher asks for the backend address
   (it is filled with `http://127.0.0.1:8080/`). Press Connect: the launcher
   remembers the backend's signing key. Then:
   1. log in with any name and password (and the extra step, if you set one);
   2. choose a server in the list; test servers are on their own tab for a
      `--tester` login;
   3. press Play and wait for the check and the download; Cancel stops it;
   4. the game starts. By default the launcher hides to the tray while a game
      runs and when its window is closed; the tray menu opens the launcher
      window again, switches accounts and quits. Starting the launcher a
      second time shows the running one and exits. Turn on Debug mode in the
      settings to see the live console of each running game;
   5. exit the game, and the launcher window comes back if it was hidden for
      the game. Quitting the launcher while a game runs asks first and stops
      the games.

   On Linux the tray needs a StatusNotifierItem host (KDE, or GNOME with the
   AppIndicator extension). Without one the window never hides and the close
   button quits.

### Where the demo keeps its data

The demo's data directory is `~/.equilauncher-demo` on Linux and macOS and
`%APPDATA%\equilauncher-demo` on Windows. It holds the demo settings
`demo.json` (the backend address and the pinned signing key), `settings.json`,
the accounts, the game files and the Java runtime. If you moved the data in the
launcher settings, `demo.json` is in the new place.

Refresh tokens go to the OS secret store, else to a file readable only by you.
`secret_store = "file"` in the `launcher.toml` of the data directory remembers
that, and `"os"` makes the launcher try the OS store again.

The demo trusts only the key it saw on the first connection. After `keygen`
makes another key (or you publish into a new storage with a new key) the
launcher stops with "The signing key changed" and shows both keys and the path
of `demo.json`. To trust the new key, quit the launcher, delete that
`demo.json` and start it again: it asks for the address once more. Deleting
the whole data directory also works and removes the downloaded game.

## Try the release pipeline

M7 adds the project build of the launcher, the prestarter that installs and
updates it, and `publish-launcher`. This walk-through runs the whole update
from build 1 to build 2 on one machine. It needs the programs of the demo
(`equil-publisher` on the `PATH`) and no client: only the launcher release is
published. The launcher and the prestarter are separate programs, so the
prestarter is a build of its own workspace, `prestarter/`.

Work in a scratch directory outside the repository, and keep one shell for
`serve`.

1. Make a signing key; the public key it prints goes into both builds:

   ```sh
   equil-publisher keygen release.key
   ```

2. Build the project launcher and the prestarter with the same compiled-in
   values. They are read from the environment of `cargo build` (interim: M8
   replaces them with `launcher.toml`); a bad value stops the program at start:

   | Variable | Meaning | Default |
   |---|---|---|
   | `EQUIL_PROJECT_NAME` | names the data directory | `equilauncher` |
   | `EQUIL_BACKEND_URL` | the one URL the programs know | `http://127.0.0.1:8080/` |
   | `EQUIL_PUBLIC_KEYS` | comma-separated base64 Ed25519 public keys | none |
   | `EQUIL_LANGUAGE` | `en` or `ru` | `en` |
   | `EQUIL_BUILD` | the build number, launcher only | `0` |

   Without a key in `EQUIL_PUBLIC_KEYS` nothing verifies, so the prestarter
   installs nothing. Use a project name of your own: the demo above keeps its
   data in `~/.equilauncher-demo`, and a project build in
   `~/.<EQUIL_PROJECT_NAME>` (on Windows `%APPDATA%\<EQUIL_PROJECT_NAME>`).
   In the repository root (the commands are for a Unix shell; in PowerShell
   set `$env:EQUIL_BUILD = "1"` and so on):

   ```sh
   export EQUIL_PROJECT_NAME=equil-try
   export EQUIL_PUBLIC_KEYS=<the public key of step 1>
   export EQUIL_BUILD=1
   cargo build --release -p equilauncher --example project
   (cd prestarter && cargo build --release)
   ```

   The launcher is `target/release/examples/project` and the prestarter is
   `prestarter/target/release/equil-prestarter` (with `.exe` on Windows). The
   release build with LTO takes a few minutes. Copy the prestarter to a
   place of its own that stays: the launcher finds it again from the location
   it records.

3. Publish the build. `--build` is the number the launcher was built with;
   each `--artifact` is `<kind>:<os>:<arch>=<path>`. The kinds are `launcher`,
   `launcher_appimage`, `prestarter` and `prestarter_appimage`, the systems
   `windows`, `linux`, `macos` and `bsd`, the architectures `x86_64` and
   `arm64`. Give the artifacts of this system, for example on Linux:

   ```sh
   equil-publisher publish-launcher --storage storage --key-file release.key \
     --build 1 \
     --artifact launcher:linux:x86_64=<repo>/target/release/examples/project \
     --artifact prestarter:linux:x86_64=<the copied prestarter>
   ```

   The key may come from `EQUIL_SIGNING_KEY` instead of `--key-file`. An
   artifact is installed under the name of its file, here `project`. The
   prestarter artifact is optional: with it, the launcher can replace an
   outdated prestarter after the next update. The command writes the files,
   then the signed manifest, and the ref `launcher/current.json` last.

4. Start the demo backend over the storage:

   ```sh
   equil-publisher serve --memory --storage storage
   ```

   It reads `launcher/current.json` on every request. Check that it announces
   the build (the header is part of the spec, a request without it is
   refused):

   ```sh
   curl -H 'Equil-Spec-Version: 1' http://127.0.0.1:8080/meta
   ```

   The answer holds `"launcher":{"required_build":1,"release_url":...}`.

5. First run. Start the prestarter from its copy, with `--debug` to get the
   log files:

   ```sh
   ./equil-prestarter --debug
   ```

   It checks the release against the compiled-in keys, shows a small window
   with a progress bar while it downloads the launcher, starts the launcher
   and exits. The launcher window opens. A failed download or check shows a
   window with Retry and Close.

6. The update. Leave the launcher open (or close it), raise the build, rebuild
   the launcher only (the prestarter does not read `EQUIL_BUILD`), and publish
   again with the new number:

   ```sh
   export EQUIL_BUILD=2
   cargo build --release -p equilauncher --example project
   equil-publisher publish-launcher --storage storage --key-file release.key \
     --build 2 \
     --artifact launcher:linux:x86_64=<repo>/target/release/examples/project \
     --artifact prestarter:linux:x86_64=<the copied prestarter>
   ./equil-prestarter --debug
   ```

   The prestarter starts the installed launcher at once and checks in the
   background. It sees build 2, asks the running launcher to close, shows the
   progress window, replaces the file, starts build 2 and exits. If a game
   runs, a Play is under way or a data move runs, the launcher answers that it
   is busy and the update waits for the next start. Starting the launcher
   itself (`<install dir>/project`) starts the recorded prestarter and exits,
   so it ends in the same flow; with no recorded prestarter it prints an
   error and exits with 1.

### Where the install directory and the logs are

The install directory is `launcher/` inside the data directory of the
project: `~/.<EQUIL_PROJECT_NAME>/launcher` on Linux, macOS and FreeBSD and
`%APPDATA%\<EQUIL_PROJECT_NAME>\launcher` on Windows. A data move in the
launcher settings never moves it. It holds the launcher file, `install.json`
(which launcher and where the prestarter is), the last verified release
(`release-ref.json`, `release.json`), `prestarter.lock`, a staged
`prestarter.new` and leftovers `*.part` and `*.old`.

With `--debug` the prestarter writes `prestarter.log` and passes the flag to
the launcher, which writes `launcher.log`, both in that directory (the
launcher also accepts `--debug` when started by hand). Without the flag
nothing is written to files. Look for `launcher build <N>` in `launcher.log`
to see which build runs.

### AppImage

On Linux the prestarter installs the plain launcher binary. When the system
cannot run it (exit status 127 right at the start, or a missing loader), it
records that and installs the `launcher_appimage` artifact instead; give it
with `--artifact launcher_appimage:linux:x86_64=<path>`. The packaging comes
with the CI of M8. To try the switch or the AppImage prestarter before that,
wrap the launcher or the prestarter into an AppImage yourself with
appimagetool and publish it under the `_appimage` kind. A prestarter run from
an AppImage records `$APPIMAGE` as its location.

## Measure idle use

M6 asks for the launcher's idle cost in tray mode with a game running: no
window, near idle, no polling. Measure it by hand on each OS:

1. Start the demo backend and the launcher as in the demo above, log in and press Play.
2. When the game runs, the launcher hides to the tray by default (Hide to tray
   in the settings must be on). Do not touch the launcher window. On Linux
   this needs a StatusNotifierItem host (KDE, or GNOME with the AppIndicator
   extension); without one the window never hides and the close button quits,
   so there is no tray mode to measure.
3. Find the launcher's process id (`pgrep -x equilauncher` on Linux and macOS,
   `Get-Process equilauncher` on Windows) and read CPU and memory for a
   minute:

   | OS | Command |
   |---|---|
   | Linux | `top -b -d 1 -n 60 -p <pid>` or `pidstat 1 60 -r -u -p <pid>` |
   | macOS | `top -l 60 -s 1 -pid <pid>` |
   | Windows (PowerShell) | `Get-Counter '\Process(equilauncher)\% Processor Time' -SampleInterval 1 -MaxSamples 60`, then `Get-Process equilauncher` for the working set |

   Read `%CPU` and `RES` (Linux), `%CPU` and `MEM` (macOS), or the counter and
   `WorkingSet` (Windows). On Windows the counter is the sum over all cores:
   divide it by the number of logical processors. Measure the launcher, not
   the game: the game has its own process. Use a release build
   (`cargo build --release -p equilauncher`, the binary is in `target/release`) for a fair
   figure.
4. Record the numbers (OS, build, average and peak CPU, RSS at the start and
   at the end) in the M6 entry of [ROADMAP.md](ROADMAP.md). Idle should be about 0 %
   CPU with a steady RSS; a constant CPU load means something wakes the
   launcher.

## Checks

Run in the repository root and in `prestarter/`:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # prestarter/: no --workspace
cargo clippy -p equil-format --features embed --all-targets -- -D warnings   # root only
cargo test --workspace                                  # prestarter/: no --workspace
```

## License

GPL-3.0, see [LICENSE](LICENSE).
