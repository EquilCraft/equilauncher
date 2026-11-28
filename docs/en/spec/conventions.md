# Conventions

This page defines the primitives that every other page of the spec refers to: versions, JSON, hashes, keys, signatures, paths, platforms, placeholders and contact lines. The HTTP API itself is defined by [openapi.yaml](../../openapi.yaml), which is the single machine-readable source of truth for it.

## Versions

There are two independent version numbers. Both are integers, both are 1, and both are frozen for release 1.0 and every 1.x release.

| Version | Value | Where it appears |
| --- | --- | --- |
| Spec version | `1` | The `Equil-Spec-Version` request header and the `spec_version` field of `GET /meta`. |
| Format version | `1` | The `format` field of every published JSON document. |

The spec version covers the launcher API. A launcher sends the header `Equil-Spec-Version: 1` with every request to the backend. A backend that does not speak exactly that version answers `400` with the error code `spec_version_mismatch`. The launcher also compares the `spec_version` of the `GET /meta` answer with its own and stops when they differ. There is no negotiation and no compatibility mode: the numbers must be equal.

The format version covers the documents the publisher writes to storage: the manifest, the signed ref, the asset list and the release manifest. Each of them has a top-level `format` field. A reader looks at `format` first, before it looks at anything else in the document. Any value other than `1` is rejected as an unsupported format, even when the rest of the document would be valid or is broken. The `profile.toml` file has no `format` field because it is an input of the publisher and is never published as is.

Frozen means that the definition of version 1 no longer changes. Any change to the launcher API or to a published document, a new optional key included, takes a new version number and comes only with a new major release of the launcher and the publisher. There is no compatibility mode, so the backend, the publisher and the launcher of a project move to the new version together. Fixes of wording or examples that change no rule keep the number. One change after 1.0.0 stays version 1: `GET /profiles` entries may carry `maintenance` and `maintenance_message`. Both keys are optional, and a reader that does not know them ignores them, so a launcher and a backend of any 1.x work together; `POST /sessions` no longer has to refuse a test profile, because refusing is a choice of the backend.

The next example is a signed ref. Its `format` field and its signature object are explained on this page.

```json signed-ref
{
  "format": 1,
  "hash": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "size": 2048,
  "signature": {
    "public_key": "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=",
    "signature": "AwoRGB8mLTQ7QklQV15lbHN6gYiPlp2kq7K5wMfO1dzj6vH4/wYNFBsiKTA3PkVMU1phaG92fYSLkpmgp661vA=="
  }
}
```

The documents are described in [repository.md](repository.md) and [manifest.md](manifest.md).

## JSON

- JSON documents are UTF-8 text.
- Keys of the format documents and of the launcher API are written in `snake_case`. The Yggdrasil documents use the `camelCase` keys that the Yggdrasil protocol defines.
- The publisher writes compact JSON, with no whitespace between tokens, and the keys of an object in a fixed order. A reader accepts any valid JSON layout.
- A reader ignores keys it does not know.
- A writer leaves an optional key out when it has no value or is empty. It does not write `null`, `[]` or `false` in its place. A reader treats a missing key as the default that the table of that key states. There are two exceptions. `linked` of the profile manifest is always written: there `[]` means "link nothing" and a missing key means `["config"]` (see [manifest.md](manifest.md#manifest-keys)). `properties` of a Yggdrasil profile is always written, as `[]` when the player has none, as the Yggdrasil protocol does (see [yggdrasil.md](yggdrasil.md#profile-by-uuid)).
- Sizes and sequence numbers are non-negative integers. Durations are in seconds.

## Hashes, keys and signatures

| Value | Algorithm | Text form |
| --- | --- | --- |
| File hash | BLAKE3, 32 bytes, over the bytes of the file or object | Exactly 64 characters of lowercase hex, `0-9a-f`. Uppercase and any other length are rejected. |
| Public key | Ed25519, 32 bytes | Standard base64 with padding (44 characters). |
| Secret key | Ed25519, the 32-byte seed | Standard base64 with padding. It is used by the publisher only and is never published. |
| Signature | Ed25519, 64 bytes | Standard base64 with padding (88 characters). |

Base64 here is the standard alphabet (`+` and `/`) with `=` padding. A text that does not decode, or that decodes to a different number of bytes, is rejected.

A signature always travels as an object with the public key that claims to have made it:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `public_key` | string | required | The public key of the signer. |
| `signature` | string | required | The signature over the exact bytes of the signed target. |

The signed bytes are the bytes as they are stored. They are never parsed and written again before the check.

The trusted key list is the set of public keys that a launcher build accepts. It is compiled into the build. To verify a signature, the launcher first looks for the `public_key` of the signature object in the trusted key list. A key that is not in the list is rejected without looking at the signature, so the key inside a signature object never makes itself trusted. After that the Ed25519 signature is checked in strict mode, and a failed check rejects the document.

## Paths

A relative path is a string of components joined with `/`. It is valid when all of this holds:

- it is not empty and does not start with `/`;
- no component is empty, so there is no `//` and no trailing `/`;
- no component is `.` or `..`;
- it contains none of the characters `\`, `:` and NUL.

Everything else is allowed: spaces, non-ASCII letters and components that start with a dot, such as `.hidden` or `...`. Paths are compared as exact, case-sensitive strings. A path is a prefix of another one by whole components: `a/b` is a prefix of `a/b/c`, but `a/b` is not a prefix of `a/bc`.

A profile id names a profile. It is 1 to 64 characters from `A-Z`, `a-z`, `0-9`, `.`, `_` and `-`, and it does not start with `.`. Profile ids must differ regardless of letter case: `Main` and `main` cannot both exist. For example `main`, `Survival-1.20.1` and `a_b.c` are valid, while `.hidden`, `a b` and an empty string are not. The profile id is also the name of the profile directory of a client repository and a part of the storage keys of the profile.

## Platforms

A platform is a pair of an operating system and a CPU architecture.

| Part | Values |
| --- | --- |
| `os` | `windows`, `linux`, `macos`, `bsd` (`bsd` means FreeBSD) |
| `arch` | `x86_64`, `arm64` |

The platform name is `<os>-<arch>`, for example `linux-arm64`. The eight platforms are `windows-x86_64`, `windows-arm64`, `linux-x86_64`, `linux-arm64`, `macos-x86_64`, `macos-arm64`, `bsd-x86_64` and `bsd-arm64`. The platform name is also the suffix of the runtime directory names of a client repository.

A platform filter selects platforms:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `os` | string | required | One of the `os` values. |
| `arch` | string | any | One of the `arch` values. When it is missing, the filter matches every architecture of the OS. |

A filter matches a platform when the `os` values are equal and the filter has no `arch` or its `arch` is equal. A list of filters matches a platform when at least one filter matches. An empty list, or a missing one, matches every platform.

```json
[
  { "os": "linux" },
  { "os": "windows", "arch": "x86_64" }
]
```

The list above matches every Linux platform and Windows on x86_64 only.

## Placeholders

A placeholder is written as `${name}`. The name is one or more characters from `A-Z`, `a-z`, `0-9` and `_`, and nothing else, so `${java_dir}` is a placeholder and `${a-b}` is not. A text is scanned from left to right and every placeholder is replaced by its value.

- A name that has no value stays as written, with its `${` and `}`.
- A `${` that does not start a complete placeholder stays as written.
- There are no escapes.
- A value is inserted as it is and is never scanned again, so a value that contains `${x}` does not expand it.

The list of names and the fields where placeholders are replaced are in [profile.md](profile.md).

## Contact lines

An admin lists contact lines in the optional file `publisher.toml` in the root of the client repository. The file has one key:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `contacts` | array of strings | empty | Contact lines for players. |

The publisher copies the lines unchanged into the `contacts` key of every profile manifest. When the list is empty the key is left out. The launcher shows the lines to the player when a profile cannot start. It also keeps the lines of the last manifest it verified and shows them when the start fails before a manifest can be fetched, for example when the backend is unreachable. A launcher that has never verified a manifest has no lines to show then. A line is plain text with links:

| Part | Rule |
| --- | --- |
| Link | The text in square brackets, `[text]`, immediately followed by the address in parentheses, `(url)`. |
| Link text | Not empty, and without a `[` inside. |
| Link address | Not empty, without whitespace, and starting with `http://`, `https://` or `mailto:`. The scheme is case-insensitive. The address ends at the first `)`. |
| Anything else | Literal text. A bracket pair that does not follow the rules above stays as written. |

There are no escapes and no other Markdown. An address that is not written as a link is not made into one. When the lines are shown as one text, they are joined with `; ` and a link is shown as `text (url)`.

```toml publisher
contacts = [
    "Discord: [our server](https://discord.gg/example)",
    "E-mail: [admin@example.org](mailto:admin@example.org)",
    "Support hours: 10:00-22:00 UTC",
]
```
