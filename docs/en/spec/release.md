# Release manifest

The release manifest describes one build of the launcher and of the prestarter: the files that make it up, for each platform. The publisher of the project writes it, and it is read to find out which build is current and where its files are. This page defines every key of it. The primitives (hashes, platforms, versions) are defined in [conventions.md](conventions.md).

A release manifest is an object of the storage, and a signed ref points to it, as described in [storage.md](storage.md). The signed ref is checked in the same order as the ref of a profile manifest. The API call that tells a launcher where to look, `GET /meta`, is defined by [openapi.yaml](../../openapi.yaml) and described in [api.md](api.md). The profile manifest is described in [manifest.md](manifest.md).

## Release manifest

The document has the format `release`, and it is written as compact JSON.

```json release
{
  "format": 1,
  "build": 42,
  "sequence": 3,
  "artifacts": [
    {
      "kind": "launcher",
      "os": "linux",
      "arch": "x86_64",
      "file_name": "launcher",
      "hash": "ec9a6e9fe278eb1a471fbab6f40367d8548078b651d9c71581c57c2a6ca379e0",
      "size": 18874368
    },
    {
      "kind": "launcher_appimage",
      "os": "linux",
      "arch": "x86_64",
      "file_name": "launcher.AppImage",
      "hash": "7e485fc048df85f62cb1ec17174072380519e3064a0510ec00daaa381a680942",
      "size": 19922944
    },
    {
      "kind": "prestarter",
      "os": "windows",
      "arch": "arm64",
      "file_name": "prestarter.exe",
      "hash": "2d70c96174ac187029bf653faf801596fb6aa136291152dbc420c647e14e070b",
      "size": 1048576
    }
  ]
}
```

### Release keys

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `format` | integer | required | The format version, `1`. |
| `build` | integer | required | The build number of the project, assigned by its CI. It is a signed 64-bit integer, and a string is rejected. |
| `sequence` | integer | required | The rollback counter of the release. It must strictly increase with each published release. |
| `artifacts` | array of objects | empty | The files of the build. Each artifact is for one kind and one platform. |

### Artifact keys

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `kind` | string | required | What the file is, one of the kinds below. |
| `os` | string | required | The operating system of the file, one of the `os` values of [conventions.md](conventions.md#platforms). |
| `arch` | string | required | The architecture of the file, one of the `arch` values. Unlike a platform filter, an artifact always names both. |
| `file_name` | string | required | The name of the file. |
| `hash` | string | required | The BLAKE3 hash of the file, 64 lowercase hex characters. |
| `size` | integer | required | The size of the file in bytes. |

### Artifact kinds

| Value | Meaning |
| --- | --- |
| `launcher` | The launcher binary. |
| `launcher_appimage` | The launcher as an AppImage. |
| `prestarter` | The prestarter binary. |
| `prestarter_appimage` | The prestarter as an AppImage. |

A reader rejects a `kind` that is not in this table. The artifact names its bytes by hash and size, like any other file of the storage, and a downloaded file has to match both before it is used.

## Sequence

The `sequence` is the rollback counter of the release. It strictly increases with each published release, and it is independent of `build`. It serves the same purpose as the `sequence` of a profile manifest, which is described in [manifest.md](manifest.md#sequence-and-rollback-protection).

## Build and the launcher requirement

The backend tells the launcher which build it must run. In `GET /meta` the object `launcher` has two keys.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `required_build` | integer | required | The `build` of the release manifest that `release_url` points to. |
| `release_url` | string | required | The URL of the signed ref to the release manifest. |

The `release_url` is the URL of a signed ref, as described in [storage.md](storage.md#signed-ref). The key `launcher/current.json` of the storage is reserved for that ref, but the URL may be any other. The ref is checked in the same order as the ref of a profile manifest. A launcher whose build number is lower than `required_build` is out of date, and the artifacts of the release manifest are the files of the build that it needs. The backend keeps `required_build` equal to the `build` of the release manifest that `release_url` currently points to.

The next answer of `GET /meta` sets the requirement to build 42:

```json meta
{
  "spec_version": 1,
  "project": { "name": "Example" },
  "storage": ["https://cdn.example.org/storage/"],
  "launcher": {
    "required_build": 42,
    "release_url": "https://cdn.example.org/storage/launcher/current.json"
  }
}
```

## Publishing

The publisher command `publish-launcher` writes a release. It takes the storage, the signing key, the build number as `--build`, and one `--artifact <kind>:<os>:<arch>=<path>` for each file, where the path is split from the rest at the first `=`. The file name of the artifact is the last component of the path, and it must be valid UTF-8. A release needs at least one artifact, and two artifacts may not have the same kind, `os` and `arch`. Any build number is accepted.

The publisher hashes every file on every run and writes in this order: the artifact objects, each only when its key is missing, then the manifest object, then the signed ref at `launcher/current.json`, which is the switch, as described in [storage.md](storage.md#publish-order). The artifacts are sorted by the wire names of `kind`, `os` and `arch`.

The sequence follows the rule of the profile manifest. For the first release it is 1. After that, the publisher builds the manifest with the previous sequence and compares it byte by byte with the published one. When the bytes are equal, nothing is written and the sequence stays. When they differ, the new manifest gets the previous sequence plus 1. When the previous ref or its manifest cannot be read, the publisher stops with an error and does not guess.
