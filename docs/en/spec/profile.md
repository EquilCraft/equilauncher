# The profile file

The file `<repo>/<profile-id>/profile.toml` is written by the admin. It describes how to start one game profile and which parts of the client are strict, linked or optional. The publisher reads it, copies the launch description and the lists into the manifest, and the launcher builds the command line from the manifest and nothing else: the launcher has no code for any Minecraft version. The layout of the repository is described in [repository.md](repository.md), and the manifest in [manifest.md](manifest.md). Paths, platforms and the placeholder syntax follow [conventions.md](conventions.md).

The file is TOML. Every table of the file rejects keys that are not listed on this page, so a typo is an error and not a silently ignored key. A relative path of the file is a valid relative path of [conventions.md](conventions.md). Paths are relative to the client directory `<repo>/<profile-id>/client/`, with one exception: `java.dir` is relative to the repository root.

## Top-level keys

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `main_class` | string | required | The main class of the game, passed to Java after the JVM arguments. |
| `classpath` | array of paths | empty | Files of the class path, in order. They fill the placeholder `${classpath}`. |
| `module_path` | array of paths | empty | Files of the module path, in order. They fill the placeholder `${module_path}`. |
| `jvm_args` | array of strings | empty | JVM arguments, in order. Placeholders are replaced. |
| `game_args` | array of strings | empty | Game arguments, in order, after the main class. Placeholders are replaced. |
| `natives_dir` | path | none | The directory of the native libraries. It fills the placeholder `${natives_dir}`. |
| `working_dir` | path | the client directory | The working directory of the game process. The launcher creates it when it is missing. |
| `auth_jvm_arg` | string | none | One more JVM argument, placed after `jvm_args`. Placeholders are replaced. |
| `java` | table | none | The Java runtime, see below. Without it the profile cannot be started. |
| `minecraft_version` | string | none | The Mojang id of the Minecraft version of the profile, for example `1.20.1` or `1.7.10`. The publisher takes the assets from the asset index of this version and copies the id into the manifest. It is data only: the launcher shows it and never branches on it. |
| `strict` | array of paths | empty | The strict paths, see below. |
| `linked` | array of paths, or `["*"]` | `["config"]` | The folders that an alt copy links, see below. |
| `test` | boolean | `false` | Marks a test profile. The publisher keeps its ref at `test/profiles/<id>/current.json` instead of `profiles/<id>/current.json`, so that the storage can hide it, see [storage.md](storage.md#test-profiles). The key is not written into the manifest. |
| `mod_groups` | array of tables | empty | The optional mod groups, see below. |
| `platforms` | array of tables | empty | The platform sections, see below. |

The `classpath` and `module_path` entries are only the lists that the placeholders are built from. The launcher adds nothing to the command line on its own, not even a class path flag: the profile has to contain `-cp` and `${classpath}` in `jvm_args` if the game needs them.

When `minecraft_version` is set, the publisher finds the entry with exactly that id in Mojang's version manifest, reads the version JSON of the entry and takes the asset index that it names. It stores the asset objects of that index in the storage of the project and writes a reference to them into the manifest, together with the version itself. Versions that name the same asset index share one asset list. Players download assets from the storage only. A version that Mojang does not list, or whose version JSON names no asset index, fails the publication. The launcher shows the version and never branches on it. Without the key the manifest has no version and no assets, and the placeholders `${assets_dir}`, `${game_assets}` and `${asset_index}` have no value.

## The java table

The table `[java]` names the runtime that starts the game.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `dir` | path | required | The Java edition, relative to the repository root. The runtime directory name is built from it, see below. |
| `executable` | path | required | The Java executable, relative to the runtime directory, for example `bin/java`. |

Both keys are required and nothing else is allowed in the table. The executable is the same for every platform.

## Platform sections

Each `[[platforms]]` entry is a section for an operating system and, optionally, one architecture. It changes the launch description and assigns files to that platform.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `os` | string | required | `windows`, `linux`, `macos` or `bsd`. |
| `arch` | string | any | `x86_64` or `arm64`. Without it the section applies to every architecture of the OS. |
| `java` | table | none | The `[platforms.java]` table, see below. |
| `natives_dir` | path | none | Replaces the top-level `natives_dir` for this platform. |
| `classpath` | array of paths | empty | Added to the end of the class path. |
| `module_path` | array of paths | empty | Added to the end of the module path. |
| `jvm_args` | array of strings | empty | Added to the end of the JVM arguments. |
| `game_args` | array of strings | empty | Added to the end of the game arguments. |
| `files` | array of paths | empty | Client files and directories that belong to this platform only. |

The table `[platforms.java]` follows its `[[platforms]]` entry and has one key:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `dir` | path | required | Another Java edition for this platform. The executable stays the one of the top-level `[java]`. |

A profile that has a `[platforms.java]` table must also have a top-level `[java]`, because that is where the executable comes from. The `main_class`, `working_dir` and `auth_jvm_arg` keys exist at the top level only.

The `files` list and the `natives_dir` of a section also give the files under them the platform filter of the section when the publisher builds the manifest, so players of other platforms do not download them. Nothing else in a section filters files. See [repository.md](repository.md).

## Mod groups

A mod group is a set of optional files that the player can switch on and off. Each `[[mod_groups]]` entry has these keys.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `id` | string | required | The identifier of the group. |
| `name` | string | required | The name shown to the player. |
| `description` | string | none | A longer description. |
| `enabled` | boolean | `false` | Whether the group is on by default. |
| `files` | array of paths | empty | Client files and directories of the group. A directory takes everything under it. |

A file may belong to one group only. A group with `enabled = false` is off until the player turns it on.

## Strict paths and linked folders

The `strict` list holds client paths. A file that equals a strict path or lies inside it is a strict file: the launcher checks its full hash and deletes the files that are under the path and not in the manifest. Every other client file is only checked for presence and is never overwritten. The Java files are always strict and do not need to be listed.

The `linked` list says which folders an alt copy shares with the real client directory. An alt copy is a temporary copy of the client directory that is made when a second account plays on a profile that is already running. A linked folder is shared by a directory link, everything else is cloned or copied, and the copy is deleted when the game ends. Deleting never follows a link.

| Value | Meaning |
| --- | --- |
| Not set | The same as `["config"]`: only the `config` folder is linked. |
| A list of paths | Exactly these folders are linked. |
| `[]` | Nothing is linked, so the whole client directory is copied. |
| `["*"]` | The whole client directory is shared: the game of the second account runs in the real directory and no copy is made. `*` must be the only entry. |

## Resolving a platform

The launcher takes the launch description of the manifest and resolves it for the platform of the player. The sections whose filter matches the platform are applied in the order they have in the file. A section matches when its `os` is equal and its `arch` is missing or equal. Several sections can match, for example one for `linux` and one for `linux` on `arm64`.

| Field | Result |
| --- | --- |
| `main_class`, `working_dir`, `auth_jvm_arg` | The top-level value. |
| `natives_dir` | The top-level value, replaced by the value of each matching section that sets it. The last one wins. |
| `classpath`, `module_path`, `jvm_args`, `game_args` | The top-level list, followed by the list of each matching section, in order. |
| Java edition | `java.dir`, replaced by the `dir` of each matching `[platforms.java]`. The last one wins. |
| Java executable | `java.executable`. |

When the profile has no top-level `[java]`, the resolved launch has no Java and the profile cannot be started.

### The runtime directory name

The resolved Java directory is the edition with the platform name appended to its last component, joined by a hyphen. For the edition `runtimes/graalvm-25` and the platform `linux-x86_64` it is `runtimes/graalvm-25-linux-x86_64`. This is the same name as the runtime directory in the repository, and it is the path prefix of the Java files in the manifest. On the player's disk it lies inside the shared Java directory of the data directory. The program that is started is the executable inside it.

## The command line

The launcher builds the command line only from the resolved launch description. The program is the Java executable of the resolved runtime directory. The arguments are these, in this order:

1. every resolved `jvm_args` entry, in order;
2. `auth_jvm_arg`, when it is set;
3. `main_class`;
4. every resolved `game_args` entry, in order.

Every entry becomes exactly one argument. The launcher does not use a shell and does not split an entry at spaces. Placeholders are replaced in every one of these arguments, including `main_class` and `auth_jvm_arg`, and nowhere else: the path lists and the other keys are not scanned. The game starts with the client directory as its working directory, or with `working_dir` inside it when that key is set.

## Placeholders

The syntax of a placeholder is in [conventions.md](conventions.md). The names the launcher fills itself are built in:

| Name | Value |
| --- | --- |
| `username` | The player's name of the account that starts the game. |
| `uuid` | The UUID of the account as 32 lowercase hex digits, without hyphens. |
| `access_token` | The game token of the game session. It is not the access token of the launcher API. |
| `max_memory` | The memory limit of the game in mebibytes, as a decimal number without a unit. Write the unit yourself, as in `-Xmx${max_memory}M`. |
| `game_dir` | The absolute path of the client directory. |
| `natives_dir` | The absolute path of the resolved `natives_dir`. It has no value when no `natives_dir` is set for the platform. |
| `classpath` | The resolved `classpath` entries as absolute paths in one string. |
| `module_path` | The resolved `module_path` entries as absolute paths in one string. |
| `assets_dir` | The absolute path of the assets directory of the launcher. It has no value when the manifest has no assets. |
| `game_assets` | The directory the game reads assets from. It has no value when the manifest has no assets. |
| `asset_index` | The id of the asset index. It has no value when the manifest has no assets. |

The entries of `classpath` and `module_path` are joined with `;` on Windows and with `:` on every other system. An empty list gives an empty string.

The value of `game_assets` depends on the flags of the Mojang asset index. For an index with the `virtual` flag it is the directory `virtual/<index id>` of the assets directory, for an index with the `map_to_resources` flag it is the `resources` directory of the client directory, and otherwise it is the same as `assets_dir`.

Every other name comes from the game session. The backend returns a `values` object when the launcher creates the session, and each of its names becomes a placeholder with its value. They are described in [api.md](api.md). A built-in name always wins: the backend cannot override it, even when the launcher has no value for it. A built-in name without a value stays in the text as written.

## The Java environment

The launcher removes three variables from the environment of the game process, so that nothing outside the profile can add JVM options: `JAVA_TOOL_OPTIONS`, `JDK_JAVA_OPTIONS` and `_JAVA_OPTIONS`. All other variables are inherited.

## Examples

### A modern profile

The profile uses the module path, a mod group, a strict mod folder and a different Java edition on macOS.

```toml profile
main_class = "cpw.mods.bootstraplauncher.BootstrapLauncher"
module_path = ["libraries/bootstraplauncher.jar", "libraries/securejarhandler.jar"]
classpath = ["libraries/client.jar"]
jvm_args = [
    "-Xmx${max_memory}M",
    "-Djava.library.path=${natives_dir}",
    "-p",
    "${module_path}",
    "--add-modules",
    "ALL-MODULE-PATH",
    "-cp",
    "${classpath}",
]
game_args = [
    "--username", "${username}",
    "--uuid", "${uuid}",
    "--accessToken", "${access_token}",
    "--gameDir", "${game_dir}",
    "--assetsDir", "${assets_dir}",
    "--assetIndex", "${asset_index}",
]
natives_dir = "natives"
minecraft_version = "1.20.1"
strict = ["mods", "libraries"]
linked = ["config", "saves"]

[java]
dir = "runtimes/jdk-21"
executable = "bin/java"

[[mod_groups]]
id = "minimap"
name = "Minimap"
description = "A map in the corner of the screen."
enabled = true
files = ["mods/minimap.jar"]

[[platforms]]
os = "macos"
jvm_args = ["-XstartOnFirstThread"]

[platforms.java]
dir = "runtimes/zulu-21"
```

### A legacy profile

This is a 1.7.10 style profile. It has no module path, and the native libraries differ per platform: each section has its own `natives_dir`, owns the files under it, and adds its own libraries to the class path. The game arguments carry `--userProperties {}`: the 1.7.10 client does not start without it.

```toml profile
main_class = "net.minecraft.launchwrapper.Launch"
classpath = ["libraries/launchwrapper.jar", "libraries/lwjgl-common.jar", "minecraft.jar"]
jvm_args = [
    "-Xmx${max_memory}M",
    "-Djava.library.path=${natives_dir}",
    "-cp",
    "${classpath}",
]
game_args = [
    "--username", "${username}",
    "--accessToken", "${access_token}",
    "--uuid", "${uuid}",
    "--version", "1.7.10",
    "--gameDir", "${game_dir}",
    "--assetsDir", "${game_assets}",
    "--assetIndex", "${asset_index}",
    "--userProperties", "{}",
    "--tweakClass", "cpw.mods.fml.common.launcher.FMLTweaker",
]
minecraft_version = "1.7.10"
strict = ["mods", "coremods"]

[java]
dir = "runtimes/java8"
executable = "bin/java"

[[platforms]]
os = "windows"
natives_dir = "natives/windows"
classpath = ["libraries/lwjgl-windows.jar"]
files = ["natives/windows", "libraries/lwjgl-windows.jar"]

[[platforms]]
os = "linux"
natives_dir = "natives/linux"
classpath = ["libraries/lwjgl-linux.jar"]
files = ["natives/linux", "libraries/lwjgl-linux.jar"]

[[platforms]]
os = "macos"
natives_dir = "natives/macos"
classpath = ["libraries/lwjgl-macos.jar"]
files = ["natives/macos", "libraries/lwjgl-macos.jar"]
jvm_args = ["-XstartOnFirstThread"]
```
