# Minecraft compatibility matrix

This page lists the Minecraft entries that the launcher is meant to start, what each of them needs from the platform, how to build one from the installer of its loader and how to run it through the dev harness. The launcher has no code for any Minecraft version: an entry is only a `profile.toml` and the files next to it, so the matrix is a set of profiles that the author builds and plays by hand. Every result in the last section is `pending` until somebody runs it.

Russian version: [Матрица совместимости](../ru/compatibility.md).

## Entries

| Entry | Minecraft | Loader | Java | LWJGL | Launch style |
| --- | --- | --- | --- | --- | --- |
| `forge-1.7.10` | 1.7.10 | Forge 10.13.4.1614 | 8 | 2 | Class path. `net.minecraft.launchwrapper.Launch` with the game argument `--tweakClass cpw.mods.fml.common.launcher.FMLTweaker`. |
| `forge-1.7.10-lwjgl3` | 1.7.10 | Forge 10.13.4.1614 and an LWJGL3 replacement such as lwjgl3ify | 21 | 3 | The main class and the JVM arguments of the replacement, which also starts Forge. |
| `forge-1.12.2` | 1.12.2 | Forge 14.23.5.2860 | 8 | 2 | Class path. `net.minecraft.launchwrapper.Launch` with the game argument `--tweakClass net.minecraftforge.fml.common.launcher.FMLTweaker`. |
| `vanilla-1.16.5` | 1.16.5 | none | 8 | 3.2.2 | Class path. The main class of the client. |
| `forge-1.20.1` | 1.20.1 | Forge | 17 | 3 | Module path. `cpw.mods.bootstraplauncher.BootstrapLauncher`, with `module_path` and the module flags of the installer. |
| `fabric-1.20.1` | 1.20.1 | Fabric | 17 | 3 | Class path. `net.fabricmc.loader.impl.launch.knot.KnotClient`. |
| `neoforge-latest` | 26.3 | NeoForge | 25 | 3 | Module path. `BootstrapLauncher`, as in `forge-1.20.1`. |
| `fabric-latest` | 26.3 | Fabric | 25 | 3 | Class path. `KnotClient`, as in `fabric-1.20.1`. |

The Java runtime of an entry is the edition `runtimes/java<N>` of its `profile.toml`, one directory per platform, as described in [the repository spec](spec/repository.md). The templates in `templates/client/` are the starting point for `forge-1.7.10` (`classic`) and for a vanilla entry of the newest version (`latest`).

## What passes

An entry passes on a platform when all of these hold, in this order:

1. The sync finishes: the harness prints `synced:` with the counts and the profile is verified.
2. The ready line appears. It is a line of the game output that only a started game prints. `Sound engine started` is a good one for the entries that print it, and the harness takes it with `--ready`.
3. The game shows the main menu.
4. A singleplayer world opens, and the player walks in it.
5. The game is quit from its menu, and the harness prints `game exited with Some(0)` and `session ok: true`.

Steps 1 and 2 can be run without a person, steps 3 to 5 cannot. Write in the results table what the run reached.

## Platforms

| Platform | What the entries need |
| --- | --- |
| Windows, Linux, macOS on x86_64 | Nothing special: the natives of each platform go to `natives/<os>` and are listed in a `[[platforms]]` section. |
| arm64 with LWJGL2 | LWJGL2 has no arm64 natives. `forge-1.7.10` and `forge-1.12.2` cannot use an arm64 Java. On macOS arm64 put an x86_64 Java in `<java.dir>-macos-arm64` (for the edition `runtimes/java8` that is `runtimes/java8-macos-arm64`); it runs under Rosetta 2, and the macOS section serves the x86_64 natives to both architectures. Or use the LWJGL3 replacement, which is the entry `forge-1.7.10-lwjgl3`. |
| macOS arm64 with LWJGL 3.2.2 | LWJGL 3.2.2 has no macOS arm64 natives, so `vanilla-1.16.5` needs an x86_64 Java under Rosetta 2 in `<java.dir>-macos-arm64`, in the same way. |
| FreeBSD | Minecraft ships no FreeBSD natives. The admin supplies the LWJGL natives and a Java for `bsd-x86_64` and lists them in a `[[platforms]]` section with `os = "bsd"`. |
| `-XstartOnFirstThread` | Only with LWJGL3, in the `[[platforms]]` section of macOS. LWJGL2 hangs with it, so `forge-1.7.10` and `forge-1.12.2` never have it. |

## Building an entry

Build an entry from the version JSON of the installer of its loader (Forge and NeoForge write one to `versions/<id>/<id>.json`, Fabric has one on its meta server), and from the files that the installer downloads.

1. Make the profile folder `<id>/` and its client folder `<id>/client/`, and copy the profile of the nearest template.
2. Copy the client jar to `<id>/client/`.
3. Copy every library of `libraries` to `<id>/client/libraries/`, under the path of its `downloads.artifact.path`. Libraries with a `rules` entry for one operating system go to the `[[platforms]]` section of that system: its `classpath` and its `files`.
4. Write the class path in the order of the `libraries` list of the JSON, then the client jar last. The order matters: an entry out of place can hide a class. For a module-path entry, the `-p` argument of the JSON becomes the `module_path` list, in the same order.
5. Unpack the natives of each platform to `natives/<os>/`: the `natives` classifiers of the old JSON, the `natives-<os>` jars of the new one. Skip `META-INF`. Set `natives_dir` and `files` in the `[[platforms]]` section of that platform, as the `classic` template does.
6. Copy the arguments. The `jvm_args` and `game_args` of the JSON become the lists of the profile, and every Mojang name is replaced by ours:

| Mojang | Ours |
| --- | --- |
| `${auth_player_name}` | `${username}` |
| `${auth_uuid}` | `${uuid}` |
| `${auth_access_token}` | `${access_token}` |
| `${game_directory}` | `${game_dir}` |
| `${assets_root}` | `${assets_dir}`, or `${game_assets}` for an index with the `virtual` or `map_to_resources` flag |
| `${assets_index_name}` | `${asset_index}` |
| `${natives_directory}` | `${natives_dir}` |
| `${classpath}` | `${classpath}` |
| `${library_directory}` | `${game_dir}/libraries` |
| `${version_name}` | The version as plain text, such as `1.20.1` |
| `${classpath_separator}` | Not needed: the launcher joins the entries itself |
| `${launcher_name}`, `${launcher_version}`, `${version_type}`, `${user_type}` | Plain text |

7. Add `-Xmx${max_memory}M`, `-Djava.library.path=${natives_dir}` and `-cp ${classpath}` where the JSON has the same arguments, and set `minecraft_version`, `strict`, and `[java]` with the edition of the entry.
8. Put the Java runtimes in `runtimes/java<N>-<os>-<arch>/`.

## Running an entry

Publish the repository, serve it, and run the harness on the profile of the entry. `--ready` is a substring of an output line of the game, and `--ready-timeout-secs` is counted from the start of Play and includes the sync. The harness stops the game on the ready line, and exits with 0 when it got it, 1 on an error, 2 when the game ended first and 3 on a timeout.

Run the commands from the equilauncher checkout, with `--repo` pointing at your client repository. Sign with `--key-file`, the secret key file made by `keygen` (`cargo run -p equil-publisher -- keygen ./secret.key`), and set `PUBLIC_KEY` to the public key that `keygen` printed.

```sh
cargo run -p equil-publisher -- publish --repo <client repo> --storage ./storage \
    --key-file ./secret.key
cargo run -p equil-publisher -- serve --memory --storage ./storage &
for profile in forge-1.7.10 forge-1.12.2 vanilla-1.16.5 forge-1.20.1; do
    cargo run -p equil-core --example dev_harness -- \
        --backend http://127.0.0.1:8080/ --data "./data/$profile" \
        --public-key "$PUBLIC_KEY" --profile "$profile" \
        --username Steve --password secret \
        --ready "Sound engine started" --ready-timeout-secs 900
    echo "$profile: exit $?"
done
```

On Windows the same loop is:

```powershell
foreach ($profile in 'forge-1.7.10', 'forge-1.12.2', 'vanilla-1.16.5', 'forge-1.20.1') {
    cargo run -p equil-core --example dev_harness -- `
        --backend http://127.0.0.1:8080/ --data ".\data\$profile" `
        --public-key $env:PUBLIC_KEY --profile $profile `
        --username Steve --password secret `
        --ready "Sound engine started" --ready-timeout-secs 900
    "${profile}: exit $LASTEXITCODE"
}
```

Not every version prints the same line. Look at the output of a first run without `--ready` and take a line that comes late in the start, such as `Sound engine started` or a line of the main menu screen. A line that comes too early makes the harness stop a game that is not at its menu.

## Results

Every cell is the furthest step of [What passes](#what-passes) that the entry reached on the platform, or `pending` when nobody has run it. Only the author's runs go here.

| Entry | windows-x86_64 | windows-arm64 | linux-x86_64 | linux-arm64 | macos-x86_64 | macos-arm64 | bsd-x86_64 | bsd-arm64 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `forge-1.7.10` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `forge-1.7.10-lwjgl3` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `forge-1.12.2` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `vanilla-1.16.5` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `forge-1.20.1` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `fabric-1.20.1` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `neoforge-latest` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `fabric-latest` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |

