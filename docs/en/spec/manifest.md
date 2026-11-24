# Profile manifest

The profile manifest is the signed document that describes one profile: how to start the game, which files make up the client and the Java runtime, which optional mod groups exist and where the Mojang assets are. The publisher writes it, and the launcher verifies it and brings the player's disk to it. This page defines every key of it, how a launcher applies the file list, and the asset list that the manifest refers to.

A manifest is an object of the storage, and a signed ref points to it, as described in [storage.md](storage.md). The primitives (hashes, paths, platforms, placeholders) are defined in [conventions.md](conventions.md). The `profile.toml` file from which the publisher builds the manifest is described in [profile.md](profile.md), and the client repository that holds the files in [repository.md](repository.md). The list of profiles that a backend returns, with the URL of each ref, is part of [api.md](api.md).

## Manifest

The document has the format `manifest`, and it is written as compact JSON. This example is formatted for reading.

```json manifest
{
  "format": 1,
  "profile": "main",
  "sequence": 7,
  "minecraft_version": "1.20.1",
  "launch": {
    "main_class": "net.minecraft.client.main.Main",
    "classpath": ["libraries/lib.jar", "client.jar"],
    "jvm_args": ["-Xss1M", "-Xmx${max_memory}M"],
    "game_args": ["--username", "${username}", "--gameDir", "${game_dir}"],
    "natives_dir": "natives",
    "auth_jvm_arg": "-Dexample.auth=${auth_url}",
    "java": { "dir": "runtimes/java21", "executable": "bin/java" },
    "platforms": [
      {
        "os": "windows",
        "natives_dir": "natives/windows",
        "classpath": ["libraries/win.jar"]
      }
    ]
  },
  "strict": ["mods"],
  "linked": ["config"],
  "mod_groups": [
    { "id": "minimap", "name": "Minimap", "description": "A small map.", "enabled": true },
    { "id": "shaders", "name": "Shaders" }
  ],
  "contacts": ["Discord: [our server](https://discord.gg/example)"],
  "assets": {
    "index_id": "12",
    "list": {
      "hash": "2a411bc5b2e1a0144a7002d567ffc5add476a2e782e2269d5716b123f2cb16a5",
      "size": 4096
    }
  },
  "files": [
    {
      "root": "client",
      "path": "mods/core.jar",
      "hash": "407104662c83d22432f85bd101234be65904b4389554870fbc496c3b34c24c14",
      "size": 1048576,
      "category": "strict"
    },
    {
      "root": "client",
      "path": "mods/minimap.jar",
      "hash": "ee9d62778c8b664aa8501af83ec4738e01d20f2cdca133208c7bf66cbcaa37b8",
      "size": 65536,
      "category": "strict",
      "group": "minimap"
    },
    {
      "root": "client",
      "path": "options.txt",
      "hash": "652de45506943503f44fbea64dc4e811c62220493bd1c6a0e9d1d8bfd261a952",
      "size": 512,
      "category": "once"
    },
    {
      "root": "client",
      "path": "natives/windows/lwjgl.dll",
      "hash": "5787bd1497696d9adb5dcfdeb448c63d6630bebd6c02964198b2e4a875b4b2f5",
      "size": 204800,
      "category": "once",
      "platforms": [{ "os": "windows", "arch": "x86_64" }]
    },
    {
      "root": "java",
      "path": "runtimes/java21-linux-x86_64/bin/java",
      "hash": "88248592fafbe69baaeb53de2eaabfbfa49beeec65c70c343f59de78ae58d7fa",
      "size": 16384,
      "category": "strict",
      "platforms": [{ "os": "linux", "arch": "x86_64" }],
      "executable": true
    }
  ]
}
```

### Manifest keys

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `format` | integer | required | The format version, `1`. |
| `profile` | string | required | The profile id. The launcher rejects a manifest whose id differs from the profile it asked for. |
| `sequence` | integer | required | The rollback counter, see the section on the sequence. |
| `minecraft_version` | string | none | The Minecraft version of the profile, copied unchanged from `minecraft_version` of `profile.toml`. It is data only: the launcher shows it and never branches on it. A backend copies it into `profiles[].version` of the profile list, see [api.md](api.md). |
| `launch` | object | required | How to start the game, see the section on the launch description. |
| `strict` | array of relative paths | empty | The strict paths of the client directory, see the section on applying the file list. |
| `linked` | array of strings | `["config"]` | The folders that an alt copy shares with the real client directory, see below. |
| `mod_groups` | array of objects | empty | The optional mod groups, see the section on mod groups. |
| `contacts` | array of strings | empty | The contact lines of the admin, see [conventions.md](conventions.md#contact-lines). |
| `assets` | object | none | The reference to the asset list, see the section on assets. |
| `files` | array of objects | empty | The file list, see the section on files. |

The publisher writes `linked` always, even when it holds the default. The other optional keys are left out when they are empty. A reader treats a missing key as the default in the table.

`linked` says what an alt copy shares. An alt copy is the temporary copy of the client directory in which a second account plays while the profile already runs. A relative path in `linked` is a folder that is shared with the real client directory through a directory link, so changes in it are seen by both, and everything else is copied. The single entry `*` means that the whole client directory is shared, and then no copy is made. `*` cannot be combined with other entries, and a manifest that does so is rejected.

## Launch description

The `launch` object has everything that the launcher needs to build the command line, before placeholders are replaced. Paths are relative to the client directory, except `java.dir`.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `main_class` | string | required | The main class of the game. |
| `classpath` | array of relative paths | empty | The class path entries, relative to the client directory. |
| `module_path` | array of relative paths | empty | The module path entries, relative to the client directory. |
| `jvm_args` | array of strings | empty | Arguments for the JVM, before the main class. |
| `game_args` | array of strings | empty | Arguments for the game, after the main class. |
| `natives_dir` | relative path | none | The directory of the native libraries, relative to the client directory. |
| `working_dir` | relative path | none | The working directory of the game, relative to the client directory. When it is missing the client directory is used. |
| `auth_jvm_arg` | string | none | One more JVM argument, put after `jvm_args`. It is meant for the authentication setup of the project. |
| `java` | object | none | The Java runtime, see below. |
| `platforms` | array of objects | empty | The platform sections, see below. |

The command line is the Java executable, then `jvm_args`, then `auth_jvm_arg`, then `main_class`, then `game_args`. Placeholders, written as `${name}`, are replaced in every argument. The launcher adds nothing to this: a class path flag, for example, is written by the admin in `jvm_args`, with `${classpath}`. The names that the launcher fills, and the rules of the replacement, are in [profile.md](profile.md).

### Java runtime

The `java` object names the Java edition of the profile and the executable.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `dir` | relative path | required | The edition: a directory of the client repository, such as `runtimes/java21`. It is not the directory of a runtime itself. |
| `executable` | relative path | required | The Java executable, relative to the runtime directory, such as `bin/java`. |

The runtime of one platform lives in the runtime directory: the edition with the platform name added to its last component, so the edition `runtimes/java21` on Linux x86_64 is the directory `runtimes/java21-linux-x86_64`. The names of the platforms are in [conventions.md](conventions.md#platforms). A launcher has no `java` for a platform in one of two cases: the launch has no `java` at all, or no Java file of the manifest applies to its platform. In both cases it does not start the game and shows the contact lines. It only looks for a Java file under the runtime directory and does not check that the executable is there.

### Platform sections

A platform section changes the launch description for some platforms. A launcher applies, in the order they are written, every section whose filter matches its platform.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `os` | string | required | The operating system of the filter. |
| `arch` | string | any | The architecture of the filter. When it is missing, the section applies to every architecture of the OS. |
| `java` | object | none | Another edition for this platform, an object with the single key `dir`. The executable stays the top-level one. |
| `natives_dir` | relative path | none | Replaces the `natives_dir` of the launch. |
| `classpath` | array of relative paths | empty | Appended to the class path. |
| `module_path` | array of relative paths | empty | Appended to the module path. |
| `jvm_args` | array of strings | empty | Appended to the JVM arguments. |
| `game_args` | array of strings | empty | Appended to the game arguments. |

`java` and `natives_dir` replace the earlier value, and every list is appended to the list that came before it. A section can only name another edition through `java`, it cannot change the executable. A `java` in a section is used only when the launch has a top-level `java`.

## Files

Every file that the launcher keeps on the disk is an entry of the `files` array. The entries are sorted: client files first, then Java files, each group by path.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `root` | string | required | Where the path is relative to. `client` is the client directory of the profile, `java` is the shared directory of Java runtimes. |
| `path` | relative path | required | The path of the file. For `client` it is relative to the client directory. For `java` it is the path in the client repository, such as `runtimes/java21-linux-x86_64/bin/java`. |
| `hash` | string | required | The BLAKE3 hash of the file, which also names its object in the storage. |
| `size` | integer | required | The size of the file in bytes. |
| `category` | string | required | `strict` or `once`, see below. |
| `platforms` | array of objects | empty | The platform filters. The file is kept only on the platforms that match. An empty list means every platform. |
| `group` | string | none | The id of a mod group. The file is kept only when the group is switched on. |
| `executable` | boolean | `false` | The launcher marks the file as executable after it downloads it, on systems that have an executable bit. |

A platform filter has the keys `os` and `arch`, as described in [conventions.md](conventions.md#platforms). The Java entries of a runtime directory each carry the filter of exactly one platform, its `os` and its `arch`. The client files that belong to one platform, such as native libraries, carry the filters of the platform sections that own them. The `group` of an entry is the id of the group whose files include the path.

### Applying the file list

The launcher applies the list to the profile that the player is about to play, when the player starts it. First it chooses the entries that count for this run: an entry counts when its platform filters match the platform of the launcher, and its `group` is missing or switched on. Entries of other platforms and of groups that are switched off are never downloaded.

For each counted entry the launcher looks at the file at its place on the disk:

- A `strict` entry must match fully. A missing file, a link, a file of another size and a file with another hash are all replaced by a download. The launcher hashes the file to find out.
- A `once` entry is only checked for presence. A missing file is downloaded, and a file that exists, with any content, is never touched or overwritten.
- An entry with the root `java` is always strict, whatever its `category` says.

When the launcher knows that nothing changed since the last full check, it may only look for missing files instead of hashing. The download of a file goes into a temporary `.part` file next to the destination, and the file is renamed to its final name only after its size and hash match.

Extra files are deleted only in two places. The first is every path of the manifest's `strict` list, as a directory under the client directory. The second is the runtime directory of the current platform. In these places the launcher deletes every file and every link that is not an entry that counts for this run. In particular, a file of a switched-off mod group and a file of another platform are extras there. Directories are left, links are deleted as links and never followed, and a strict path that lies behind a link is not cleaned at all. Nothing outside these places is deleted. The files in the client directory that are not strict are not touched, even if they are not in the manifest.

The runtime directory is always strict, even when the manifest has no `strict` list. Only the runtime of the current platform is checked and cleaned, and the runtimes of other platforms stay on the disk as they are. The `.part` file of an entry that counts is not an extra.

## Mod groups

A mod group is a set of files that the player may switch on and off. The groups of the profile are listed in `mod_groups`.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `id` | string | required | The id of the group. Entries refer to it in their `group`. |
| `name` | string | required | The name that the launcher shows to the player. |
| `description` | string | none | The text that the launcher shows next to the name. |
| `enabled` | boolean | `false` | Whether the group is switched on until the player chooses otherwise. |

The publisher writes `enabled` only when it is `true`. A launcher starts with the groups that are enabled, and the player's choice replaces that selection. A file belongs to at most one group, and the publisher refuses a repository in which a file is in two groups.

## Sequence and rollback protection

The `sequence` of a manifest is an integer that makes an older manifest recognizable. An attacker who controls a mirror could otherwise serve an old signed manifest, which is still correctly signed.

The publisher decides the number each time it publishes a profile. For the first publication it is 1. After that, the publisher builds the manifest with the previous number and compares it byte by byte with the manifest that is published now. When the bytes are equal, nothing is written and the number stays the same. When they differ, the new manifest gets the previous number plus 1. So the number grows by exactly 1 per change, and republishing the same repository does not change it. When the previous publication cannot be read, the publisher stops with an error and does not guess.

The launcher keeps, for each profile, the highest sequence it has seen. It rejects a manifest with a lower sequence, after the signature and the profile id have been checked. A manifest with an equal or a higher sequence is accepted, and a higher one is remembered. The memory is local to the launcher installation, so a launcher that has just been installed accepts any sequence once.

## Assets

A profile for Minecraft needs the assets of the game, and these come from Mojang. The publisher is the only part that talks to Mojang. It stores the assets in the storage, and the launcher downloads them from there.

### Asset reference

The `assets` key of the manifest is an object that points to the asset list. A profile has it when its `profile.toml` names a Minecraft version; the publisher takes the asset index from that version.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `index_id` | string | required | The id of the Mojang asset index, such as `12` or `pre-1.6`. |
| `list` | object | required | The object reference of the asset list. |

An object reference has two keys, `hash` and `size`, the BLAKE3 hash and the size of an object of the storage. The id names a file in the data directory of the launcher, so it must have 1 to 64 characters from `A-Z`, `a-z`, `0-9`, `.`, `_` and `-`, and it must not start with `.`. The launcher rejects any other id.

### Asset list

The asset list is a JSON document of the format `asset-list`. There is one for each asset index id, and several profiles that use the same index share it.

```json asset-list
{
  "format": 1,
  "index_id": "12",
  "index": {
    "hash": "aa0e6b0fd1536b96e411345759d00f7c72b76c24cf8a7b62902cd1a3a5aba41e",
    "size": 1024
  },
  "objects": [
    {
      "sha1": "5ff04807c356f1beed0b86ccf659b44b9983e3fa",
      "hash": "7e485fc048df85f62cb1ec17174072380519e3064a0510ec00daaa381a680942",
      "size": 3
    },
    {
      "sha1": "bdf48ef6b5d0d23bbb02e17d04865216179f510a",
      "hash": "71d00f404e92546cba0e69b27b13394af4592e4da22bf24c58a95ec3f4f45584",
      "size": 5
    }
  ]
}
```

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `format` | integer | required | The format version, `1`. |
| `index_id` | string | required | The id of the asset index. It must equal the `index_id` of the manifest that refers to the list. |
| `index` | object | required | The object reference of Mojang's asset index, stored byte for byte as Mojang published it. |
| `objects` | array of objects | empty | One entry for each distinct asset object that the index names, sorted by `sha1`. |

An entry of `objects` has these keys.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `sha1` | string | required | Mojang's hash of the object, 40 lowercase hex characters. It names the object in the assets directory of the player. |
| `hash` | string | required | The BLAKE3 hash of the object, which names it in the storage. |
| `size` | integer | required | The size of the object in bytes. |

The publisher finds the index in Mojang's version manifest, downloads it and every object it names, checks the size of each against the index, and stores the objects under their BLAKE3 hash. Names in the index that share a hash share one object. The publisher cannot check SHA-1, so Mojang's size and the secure transport are the check of the origin. Everything the players download comes from the storage, and the BLAKE3 hash in the list is what the launcher verifies.

### Mojang asset index

The index is Mojang's own JSON, and it has no `format` key. The launcher reads these keys of it and ignores the others.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `objects` | object | required | A map from the name of an asset, such as `icons/icon_16x16.png`, to an object with the keys `hash` (the SHA-1) and `size`. |
| `virtual` | boolean | `false` | The index is of the old style, and the objects are also laid out under their names in `assets/virtual/<index id>`. |
| `map_to_resources` | boolean | `false` | The index is of the oldest style, and the objects are also laid out under their names in the `resources` directory of the client directory. |

An example of an index with both flags left out:

```json
{
  "objects": {
    "icons/icon_16x16.png": {
      "hash": "5ff04807c356f1beed0b86ccf659b44b9983e3fa",
      "size": 3
    }
  }
}
```

### Assets on the disk

The assets directory is shared by all profiles of the data directory of the launcher.

| Path | Content |
| --- | --- |
| `assets/indexes/<index id>.json` | The Mojang index. A local copy is used when its size and BLAKE3 hash equal the `index` of the list, otherwise it is downloaded again. |
| `assets/objects/<2 hex>/<sha1>` | An object, where `<2 hex>` is the first two characters of the SHA-1. |
| `assets/virtual/<index id>/<name>` | A copy of the object under its name. Only for `virtual` indexes. |
| `<client directory>/resources/<name>` | A copy of the object under its name. Only for `map_to_resources` indexes. |

The launcher downloads an object from the storage by its BLAKE3 hash and size, and puts it under its SHA-1 name. An object whose file already exists is not downloaded again. Every SHA-1 that the index names must be in the list, and the launcher stops with an error when one is missing. A name in the index that is not a valid relative path is skipped when the copies under names are made. A copy that already exists is not replaced.

The launcher tells the game where the assets are through the placeholders `${assets_dir}`, `${game_assets}` and `${asset_index}`. `${game_assets}` is `assets/virtual/<index id>` for a `virtual` index, the `resources` directory for `map_to_resources`, and the assets directory otherwise. When the index sets both flags, `virtual` wins. The copies in `resources` count as expected files for the cleanup of a strict path, so a strict `resources` directory does not delete them.
