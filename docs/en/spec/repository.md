# The client repository

The client repository is the directory tree that an admin writes by hand and that the publisher reads. It holds the profiles of a project, the files of their clients and the Java runtimes. The publisher hashes the files, uploads them to storage and writes one signed manifest per profile. The storage layout is described in [storage.md](storage.md) and the manifest in [manifest.md](manifest.md). Paths, platforms and profile ids follow [conventions.md](conventions.md).

## Layout

```
<repo>/
  publisher.toml
  <profile-id>/
    profile.toml
    client/
  <edition>-<os>-<arch>/
```

| Entry | Required | Meaning |
| --- | --- | --- |
| `<repo>/<profile-id>/profile.toml` | yes | The profile of one game profile. Its keys are described in [profile.md](profile.md). |
| `<repo>/<profile-id>/client/` | no | The client directory: the files of the game that are published for the profile. |
| `<repo>/publisher.toml` | no | Settings of the whole repository. |
| Java runtime directories | no | One directory per edition and platform. They live anywhere in the repository outside the client directories. |

A directory of the repository root is a profile when it directly contains a file named `profile.toml`. Its name is the profile id and must be a valid profile id. Every other directory and file of the root is ignored by the discovery, so Java runtime directories can sit next to the profiles. A repository without any profile cannot be published.

A profile directory may hold other files next to `profile.toml` and `client/`. They are not published. A missing `client/` directory is the same as an empty one.

## publisher.toml

The optional file `publisher.toml` in the root of the repository holds settings that apply to every profile. A missing file is the same as a file with no keys. A key that is not listed here is an error.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `contacts` | array of strings | empty | Contact lines for players. They are copied unchanged into the `contacts` key of every profile manifest. The syntax of a line is in [conventions.md](conventions.md). |

```toml publisher
contacts = [
    "Support: [help desk](https://example.org/help)",
    "Mail: [admin@example.org](mailto:admin@example.org)",
]
```

## Java runtime directories

A Java runtime is a complete Java installation for one platform, kept as a directory in the repository. Its name is built from the edition and the platform:

```
<edition>-<os>-<arch>
```

The edition is the value of `java.dir` in `profile.toml`, a relative path in the repository root such as `runtimes/graalvm-25`. The publisher appends a hyphen and the platform name to its last component. For the edition `runtimes/graalvm-25` the runtime of Linux on x86_64 is the directory `runtimes/graalvm-25-linux-x86_64`. The eight platform names are in [conventions.md](conventions.md).

For each of the eight platforms the publisher resolves the edition of the profile for that platform (see [profile.md](profile.md)) and looks for the matching directory.

- A directory that does not exist is skipped. The platform then has no Java in the manifest, and a launcher on that platform cannot start the profile.
- A directory that exists is published completely, as described below.
- A path that exists but is not a directory, or a symbolic link, is rejected.

A runtime directory may be shared by several profiles. Each of them lists its files in its own manifest, and storage keeps every distinct file content once. A runtime directory must not overlap the client directory of any profile of the repository: neither may be the same as the other or lie inside it.

## What is published

Each profile publishes these files:

- every regular file under its `client/` directory, in all subdirectories;
- every regular file under each existing runtime directory of the profile.

Empty directories are not published. Every file becomes one entry of the `files` list of the manifest, with its hash and size, in this form:

| Field of the entry | Client file | Java file |
| --- | --- | --- |
| `root` | `client` | `java` |
| `path` | Relative to the client directory. | Relative to the repository root, so it starts with the runtime directory. |
| `category` | `strict` or `once`, see below. | Always `strict`. |
| `platforms` | The filters of the sections that own the file, or none. | One filter with the `os` and `arch` of the runtime directory. |
| `group` | The mod group of the file, or none. | None. |
| `executable` | The executable bit of the file. | The executable bit of the file. |

The entries of client files come first, sorted by path, then the entries of Java files, sorted by path.

## Categories

The category of a client file tells the launcher how to keep it on the player's disk.

- `strict`: the file is on the strict list. The launcher checks the full hash and deletes files that are not in the manifest.
- `once`: every other file. The launcher only checks that it is present and never overwrites it.

A client file is `strict` when its path equals one of the `strict` paths of `profile.toml` or lies inside one of them, compared by whole components. Otherwise it is `once`.

Every Java file is `strict` whatever the profile says, so a runtime directory is always checked and cleaned completely.

## Platform filters, groups and the executable bit

The platform filter of a client file comes from the `[[platforms]]` sections of `profile.toml`. A section owns a file when the file path equals its `files` path or its `natives_dir`, or lies inside one of them. The file gets the filter of every section that owns it, with equal filters written once. A file that no section owns has no filter and applies to every platform. A launcher does not download a file whose filters do not match the platform of the player. The matching rules are in [conventions.md](conventions.md).

Only `files` and `natives_dir` of a section assign files to the platform. The `classpath`, `module_path` and argument lists of a section do not change the filters of any file. The top-level `natives_dir` assigns nothing.

A Java file has exactly one filter: the operating system and the architecture of the runtime directory it lies in.

The mod group of a client file is the group of the `[[mod_groups]]` entry whose `files` contain the file path or one of its parent directories. A file may belong to one group at most. A file that no group lists has no group.

The `executable` field is true when any execute permission bit of the file is set (`0o111`). The publisher reads it on systems that have such bits, and writes `false` for every file on Windows. Set the bit on the files that must be runnable, for example the `java` binary of a runtime, before you publish.

## Rejected input

The publisher fails with an error that names the path when it finds any of the following. All of them except the last one are found while the repository is read, before anything is uploaded.

| Input | Where |
| --- | --- |
| A symbolic link | Anywhere in a client directory or a runtime directory, a runtime directory itself, a profile directory and its `profile.toml`. Links are never followed. |
| A special file | A file that is neither regular nor a directory, such as a socket, a device or a named pipe, anywhere in a client directory or a runtime directory. |
| A path that is not a valid relative path | A file or directory name that breaks the path rules of [conventions.md](conventions.md), or a name that is not UTF-8. |
| An overlap | A runtime directory that is the same as the `client/` directory of a profile of the repository, or lies inside it, or contains it. |
| A file in two groups | A client file that belongs to two `[[mod_groups]]` entries with different ids. |
| A bad profile directory | A name that is not a valid profile id. |
| Profile ids that collide | Two profile directories whose names differ only in letter case, such as `Main` and `main`. |
| A bad `profile.toml` | Invalid TOML, a missing required key, a key that is not listed in [profile.md](profile.md), a value of the wrong type or an invalid path. |
| A `[platforms.java]` without `[java]` | A platform section names a Java edition, but the profile has no top-level `[java]` that gives the executable. |
| A bad `publisher.toml` | Invalid TOML or a key that is not listed above. |
| A file that changes | A file that is modified while it is being published. |

Mojang assets are not part of the repository. A profile only names the Minecraft version it needs, and the publisher fetches the assets of that version itself while it runs. See [profile.md](profile.md).
