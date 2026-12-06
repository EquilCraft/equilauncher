# equilauncher

A light, reliable Minecraft launcher for server projects, a replacement for
GravitLauncher. It is built per project in Rust with GPUI; each project's own
backend implements our HTTP+JSON spec, and game files are served from static
storage and verified through signed manifests and BLAKE3 hashes.

## Status

Version 1.0.0. The changes of each release are in [CHANGELOG.md](CHANGELOG.md), the steps of cutting one in [RELEASING.md](RELEASING.md), and the plan and the pending runs of the author in [ROADMAP.md](ROADMAP.md).

## Releases

Every release `vX.Y.Z` of this repository is a page of GitHub releases with 14 files. The publisher and the demo launcher come as archives of one folder named like the archive, with the program and the `LICENSE`; the two template archives hold the templates of a launcher and of a client repository.

| File | Contents |
| --- | --- |
| `equil-publisher-<version>-<os>-<arch>` | the publisher `equil-publisher` |
| `equilauncher-demo-<version>-<os>-<arch>` | the demo launcher `equilauncher` |
| `equilauncher-launcher-template-<version>.zip` | the launcher template |
| `equilauncher-client-template-<version>.zip` | the client repository template |

`<os>-<arch>` is one of `windows-x86_64` (a `.zip`), `macos-arm64`, `macos-x86_64`, `linux-x86_64`, `linux-arm64` and `bsd-x86_64` (a `.tar.gz`). That makes 12 program archives and 2 template archives.

- The demo launcher needs a backend, and the one for a try is the publisher's `equil-publisher serve --memory`, as in "Try the demo" below; the demo steps work with the released programs as well as with the ones you build.
- The binaries are not signed. On macOS remove the quarantine mark of each program before its first start, with `xattr -d com.apple.quarantine <file>` run on every program file of the unpacked folder.
- On Linux the demo needs these libraries at run time: `libxcb.so.1`, `libxkbcommon.so.0` and `libxkbcommon-x11.so.0` (`ldd equilauncher` lists them, with `libxcb-xkb`, `libXau` and `libXdmcp` behind them), and it loads the Vulkan loader `libvulkan.so.1` and the Wayland client library when it starts, so a Vulkan driver and a Wayland or X11 session are needed. Packages of Debian and Ubuntu: `libxcb1`, `libxkbcommon0`, `libxkbcommon-x11-0`, `libvulkan1`.
- A project does not use these archives to build its launcher: it builds its own from this repository, see [the launcher guide](docs/en/guides/launcher.md#updating-the-submodule).

## Documentation

The index of each language: [English](docs/en/README.md), [Russian](docs/ru/README.md). The guides, in the order for a new project:

| Guide | English | Russian |
| --- | --- | --- |
| Backend | [backend.md](docs/en/guides/backend.md) | [backend.md](docs/ru/guides/backend.md) |
| Publishing | [publishing.md](docs/en/guides/publishing.md) | [publishing.md](docs/ru/guides/publishing.md) |
| Launcher | [launcher.md](docs/en/guides/launcher.md) | [launcher.md](docs/ru/guides/launcher.md) |
| Plugins | [plugins.md](docs/en/guides/plugins.md) | [plugins.md](docs/ru/guides/plugins.md) |

Specification: [English](docs/en/spec/README.md), [Russian](docs/ru/spec/README.md).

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
   4. the game starts. With Hide to tray on in the settings (off by default)
      the launcher hides to the tray while a game runs, also when its window
      is closed during a game; with no game running the close button quits.
      The tray menu opens the launcher window again, switches accounts and
      quits. Starting the launcher a second time shows the running one and
      exits. Turn on Debug mode in the settings to see the live console of
      each running game;
   5. exit the game, and the launcher window comes back if it was hidden for
      the game. Quitting the launcher while a game runs asks first and stops
      the games.

   On Linux the tray needs a StatusNotifierItem host (KDE, or GNOME with the
   AppIndicator extension). Without one the window never hides and the close
   button quits. If the host restarts while the launcher runs, the window is
   shown again so it cannot be lost; hiding resumes when the host is back.

### Where the demo keeps its data

The demo's data directory is `~/.equilauncher-demo` on Linux and macOS and
`%APPDATA%\equilauncher-demo` on Windows. It holds the demo settings
`demo.json` (the backend address and the pinned signing key), `settings.json`,
the accounts, the game files and the Java runtime. If you moved the data in the
launcher settings, `demo.json` is in the new place.

Refresh tokens go to the OS secret store: the Windows Credential Manager, the
macOS keychain, or the Secret Service on Linux and FreeBSD. When the OS store
is not available (no Secret Service on the session bus, for example) they go to
a file readable only by you. The `launcher.toml` of the data directory
remembers the probe: a first working probe writes `secret_store = "os"`, and
any failed probe writes `"file"`, also over `"os"` or an invalid value, after
which later starts use the file without trying the OS store. Write `"os"` by
hand to try the OS store again.
Accounts whose refresh token was only in the OS store then ask for a new login.
A `launcher.toml` that cannot be read or is not TOML gives a warning and is
never rewritten, so the probe repeats at every start. The Windows Credential
Manager keeps at most 2560 bytes per secret; the launcher stores a token there
as a 2-byte marker plus UTF-8, so up to 2558 bytes of UTF-8 (2558 ASCII
characters) fit. A token the OS store refuses, a longer one for example, is
kept in `secrets.json` in the data directory, readable only by you, and read
first. macOS and the Secret Service have no such limit.

The demo trusts only the key it saw on the first connection. After `keygen`
makes another key (or you publish into a new storage with a new key) the
launcher stops with "The signing key changed" and shows both keys and the path
of `demo.json`. To trust the new key, quit the launcher, delete that
`demo.json` and start it again: it asks for the address once more. Deleting
the whole data directory also works and removes the downloaded game.

## Try the release pipeline

M7 adds the project build of the launcher, the prestarter that installs and
updates it, and `publish-launcher`; M8 builds them from `launcher.toml`. The
walk-through is the README of the launcher template,
[templates/launcher/README.md](templates/launcher/README.md) (in Russian:
[README.ru.md](templates/launcher/README.ru.md)). It goes from a copy of the
template to a branded launcher that the prestarter installs from a release
served by `equil-publisher serve --memory`. The update from build 1 to build 2
is the same flow: raise `EQUIL_BUILD`, rebuild the launcher (the prestarter
does not use the number), run `publish-launcher` with the new `--build` and
start the prestarter.

On the second start the prestarter starts the installed launcher at once and
checks in the background. It sees build 2, asks the running launcher to close,
shows the progress window, replaces the file, starts build 2 and exits. If a
game runs, a Play is under way or a data move runs, the launcher answers that
it is busy and the update waits for the next start. Starting the launcher
itself (`<install dir>/launcher`) starts the recorded prestarter and exits, so
it ends in the same flow; with no recorded prestarter it prints an error and
exits with 1. An artifact is installed under the name of its file. The
prestarter artifact is optional: with it, the launcher can replace an outdated
prestarter after the next update.

### Where the install directory and the logs are

The install directory is `launcher/` inside the data directory of the
project: `~/.<project_name>/launcher` on Linux, macOS and FreeBSD and
`%APPDATA%\<project_name>\launcher` on Windows (`project_name` of
`launcher.toml`). A data move in the launcher settings never moves it. It holds the launcher file, `install.json`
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
with `--artifact launcher_appimage:linux:x86_64=<path>`. The release workflow of the launcher template
(`templates/launcher`) builds the AppImages. To try the switch by hand, wrap
the launcher or the prestarter into an AppImage yourself and publish it under
the `_appimage` kind. A prestarter run from
an AppImage records `$APPIMAGE` as its location.

## Measure the performance budget

M9 proposes a budget (it is in [ROADMAP.md](ROADMAP.md), M9, and waits for
your approval). Measure it by hand on each OS, with a release build
(`cargo build --release -p equilauncher`, the binary is in `target/release`).
There are four measurements: the two startup lines, the idle steps and
`sync_bench`.

### Startup

Both programs log one line at info level, which is the default:

- the launcher: `startup: first frame after <ms> ms`, once per process, to
  stderr (and to `launcher.log` with `--debug`);
- the prestarter: `startup: launcher started after <ms> ms`, to stderr (and to
  `prestarter.log` with `--debug`).

On Windows the template launcher and prestarter are windows-subsystem binaries
with no console, so the line shows only in `launcher.log` or `prestarter.log`,
and only with `--debug`. The demo has no `launcher.log`.

Start the launcher (or the prestarter of a project build) from a shell, warm
(run it once first so the files are in the page cache) and read the line.
Repeat a few times and record the median.

### Idle use in tray mode

M6 asks for the launcher's idle cost in tray mode with a game running: no
window, near idle, no polling. Measure it on each OS:

1. Start the demo backend and the launcher as in the demo above, log in and press Play.
2. Turn on Hide to tray in the settings (it is off by default). When the game
   runs, the launcher hides to the tray. Do not touch the launcher window. On
   Linux this needs a StatusNotifierItem host (KDE, or GNOME with the
   AppIndicator extension); without one the window never hides and the close
   button quits, so there is no tray mode to measure.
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
   the game: the game has its own process.
4. Record the numbers (OS, build, average and peak CPU, RSS at the start and
   at the end) in the M6 entry of [ROADMAP.md](ROADMAP.md). Idle should be about 0 %
   CPU with a steady RSS; a constant CPU load means something wakes the
   launcher.

### Sync throughput

`sync_bench` publishes a synthetic client, serves it on 127.0.0.1 and syncs it
into an empty data directory (cold), then verifies it in full (warm):

```sh
cargo run --release -p equil-core --example sync_bench
```

Options: `--files` (2000), `--file-kib` (512), `--parallel` (10). It prints
exactly three lines:

```
files: <n>, bytes: <b>
cold sync: <s> s, <x> MiB/s
warm verify: <s> s, <x> MiB/s
```

Record the two rates next to the OS and the disk type.

## Compatibility matrix

The Minecraft versions, the Java each needs and how to run each entry with the
dev harness (`--ready`, `--ready-timeout-secs`) are in
[docs/en/compatibility.md](docs/en/compatibility.md) (in Russian:
[docs/ru/compatibility.md](docs/ru/compatibility.md)). Run every entry on each
OS by hand and record the result there.

## Checks

Run in the repository root and in `prestarter/`:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # prestarter/: no --workspace
cargo clippy -p equil-format --features embed --all-targets -- -D warnings   # root only
cargo test --workspace                                  # prestarter/: no --workspace
```

The launcher template is checked against this repository by a script (it needs
no submodule):

```sh
sh templates/check.sh
```

M9 adds checks that need a real operating system. CI runs them (jobs
`filesystems` and `secret-store`), and each script also runs by hand:

- `bash .github/scripts/filesystems-linux.sh`: the `filesystems` test on loop
  images of ext4, btrfs, xfs, vfat and exfat and on a tmpfs (needs `sudo`,
  `btrfs-progs xfsprogs dosfstools exfatprogs`);
- `sh .github/scripts/filesystems-macos.sh`: disk images of HFS+, FAT32 and
  ExFAT;
- `pwsh .github/scripts/filesystems-windows.ps1`: VHDs formatted FAT32 and ReFS
  (an elevated shell);
- `sh .github/scripts/secret-store-keyring.sh`: the `os_secret_store` test
  against a throwaway gnome-keyring on a private D-Bus session (needs
  `dbus-run-session` and `gnome-keyring`).

A file system a script cannot make is reported as skipped, by name. The
secret-store test is opt-in: `EQUIL_TEST_OS_SECRET_STORE=os` or `file` names
the backend it expects, and unset it prints `skipped`. It round-trips tokens
of 2000 and 3000 characters and checks where `secrets.json` holds them: the
3000-character one goes there in `os` mode only on Windows. In `os` mode it
also reads a value written the way 1.0.0 wrote it, and it writes
to the real store of the session, so run it only through the script or in CI,
never on a desktop. `EQUIL_FS_DIRS` (a path list) points the `filesystems` test
at your own directories.

## License

GPL-3.0, see [LICENSE](LICENSE).
