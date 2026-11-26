# Storage

The storage is a set of static files that players download from. The publisher writes it, the launcher only reads it. This page defines the keys of the storage, the signed ref that points to a manifest, the order in which the publisher writes, and how a launcher reads. The primitives used here (hashes, signatures, versions) are defined in [conventions.md](conventions.md). The documents stored in it are described in [manifest.md](manifest.md) and [release.md](release.md).

The launcher gets the base URLs of the storage from the backend, in the `storage` list of `GET /meta`, as defined by [openapi.yaml](../../openapi.yaml). Everything below is relative to such a base URL. The backend never serves these files itself.

## Keys

A key is a `/`-separated path relative to a storage base URL. There are four kinds of keys.

| Key | Mutable | Content |
| --- | --- | --- |
| `objects/<2 hex>/<hash>` | no | An object: the exact bytes whose BLAKE3 hash is `<hash>`. |
| `profiles/<id>/current.json` | yes | The signed ref to the current manifest of the profile `<id>`. |
| `test/profiles/<id>/current.json` | yes | The signed ref of a test profile `<id>`, in place of `profiles/<id>/current.json`. See [Test profiles](#test-profiles). |
| `launcher/current.json` | yes | The signed ref to the launcher release manifest, written by `publish-launcher`. |

In `objects/<2 hex>/<hash>`, `<hash>` is the file hash as 64 lowercase hex characters and `<2 hex>` is its first two characters. For example, the object with the hash `05b3abf2579a5eb66403cd78be557fd860633a1fe2103c7642030defe32c657f` has the key `objects/05/05b3abf2579a5eb66403cd78be557fd860633a1fe2103c7642030defe32c657f`. In `profiles/<id>/current.json` and `test/profiles/<id>/current.json`, `<id>` is a profile id as defined in [conventions.md](conventions.md#paths). The ref of a profile is at exactly one of these two keys. There are no other keys.

The `launcher/current.json` key is the one that the publisher writes the release ref to when it publishes a release (see [Publishing](release.md#publishing)), but it is only a name. The release manifest is found through the `release_url` of `GET /meta`, which may be any URL; nothing builds this key from a base URL. The release manifest is described in [release.md](release.md).

## Immutable objects and mutable refs

An object never changes: its key is made of its own hash, so the same key always holds the same bytes. Any mirror of the storage holds the same bytes under the same key. The publisher never overwrites an object and never deletes one. It checks whether the key exists and writes only when it does not. A file that appears in several profiles, or several times in one profile, is one object.

A ref is the only mutable thing. It is small, and it is the only place that says which manifest is current. A ref is replaced as a whole. The publisher writes a ref only after every object it points to is in the storage, so a reader that sees a new ref can always get everything behind it.

## Signed ref

A ref is a JSON document of the format `signed-ref`. It describes the bytes of one object, the target, and carries a signature over them.

```json signed-ref
{
  "format": 1,
  "hash": "05b3abf2579a5eb66403cd78be557fd860633a1fe2103c7642030defe32c657f",
  "size": 2048,
  "signature": {
    "public_key": "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=",
    "signature": "AwoRGB8mLTQ7QklQV15lbHN6gYiPlp2kq7K5wMfO1dzj6vH4/wYNFBsiKTA3PkVMU1phaG92fYSLkpmgp661vA=="
  }
}
```

### Fields

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `format` | integer | required | The format version, `1`. It is checked before any other key. |
| `hash` | string | required | The BLAKE3 hash of the target, 64 lowercase hex characters. It names the object `objects/<2 hex>/<hash>`. |
| `size` | integer | required | The size of the target in bytes. |
| `signature` | object | required | The Ed25519 signature over the exact bytes of the target, with the public key of the signer, as described in [conventions.md](conventions.md#hashes-keys-and-signatures). |

The `signature` object has the keys `public_key` and `signature`, both strings in standard base64. The signature covers the bytes of the target as they are stored, not the ref itself.

### Check order

A launcher checks a ref in this order, and a failure at any step rejects the manifest:

1. It downloads the ref from the URL that the backend gave it. The ref may be at most 64 KiB. It parses the ref and checks `format`.
2. It downloads the object that `hash` names. The download is cut off at `size` bytes.
3. It compares the length of the bytes with `size`.
4. It computes the BLAKE3 hash of the bytes and compares it with `hash`.
5. It looks for `signature.public_key` in the trusted key list compiled into the launcher, and rejects a key that is not there. Then it verifies the signature over the bytes. See [conventions.md](conventions.md#hashes-keys-and-signatures).

Only after that does the launcher parse the target and look at what is inside it. The signature is only ever checked over bytes that already match the size and the hash of the ref.

The same size and hash check is applied to every object the launcher downloads. For files of a manifest and for the objects of an asset list the size and hash come from the manifest or the list, which are themselves verified. Bytes that fail the check are discarded and the attempt counts as failed (see the section on several storage bases).

## What is stored as an object

Everything except the refs is an object, and an object is always named by the hash of its bytes:

- every file of a client repository, both client files and Java runtime files, with its content as it is, without compression or any envelope;
- every profile manifest, as the compact JSON that the publisher wrote (see [manifest.md](manifest.md));
- every asset list, and the Mojang asset index that it refers to, as Mojang published it;
- every Mojang asset object, under its BLAKE3 hash and not its SHA-1;
- the release manifest, with the same rules (see [release.md](release.md)).

A manifest refers to the files by their hash and size, never by a URL or a name in the storage. That is why a launcher needs the base URLs and nothing else to download.

## Publish order

The publisher writes in this order. An error stops it at the step where it happened. Everything written before the error stays in the storage: objects that no ref refers to yet stay unused, and refs already written stay switched.

1. File objects: every file of every profile, client files and Java runtime files, each only when its key is missing. Equal contents are sent once. The publisher hashes every file on every run and re-checks the bytes it sends, and it stops with an error if a file changed while it was being published.
2. Mojang asset objects, for the profiles that ask for an asset index: the objects, then the Mojang index, then the asset list.
3. Manifest objects, one for each profile whose manifest is new.
4. Refs. A ref is written for each profile whose manifest is new, at the key that matches the `test` key of the profile, and the writing of a ref is the switch: before it, readers see the old manifest, after it the new one. A profile whose manifest did not change and whose ref is already at the right key gets no new object and no new ref. When the manifest did not change but the ref is at the other key, because `test` was turned on or off, the publisher writes the same ref bytes at the right key and keeps the sequence number. Only after that write does it delete the other key, and a key that is already missing is fine. The publisher reads the previous ref from both keys. If a crash left a ref at both, the one with the higher sequence number is the previous one, and the other key is deleted after the write.
5. The webhook, when one is given (see the section on the webhook). It is called after every ref is written.

Refs are switched one profile at a time, so a reader never sees a half-published profile, but two profiles may be switched at different moments. Steps 1 to 3 never change what a reader sees, because nothing refers to the new objects yet.

The sequence number of a new manifest is decided in step 3. The rule is in [manifest.md](manifest.md#sequence-and-rollback-protection).

## Test profiles

A profile with `test = true` in its `profile.toml` is a test profile (see [profile.md](profile.md)). Its ref is at `test/profiles/<id>/current.json`, and the ref of a public profile is at `profiles/<id>/current.json`. The prefix exists so that one storage rule can cover every test ref: the keys under `objects/`, `profiles/` and `launcher/` are publicly readable, and `test/` is not. The storage does not need a rule for each profile.

A test ref is therefore not readable by URL alone. The backend gives a launcher a `manifest_url` with an access query that only the storage understands, such as an S3 presigned URL, a CDN signed URL or an nginx `secure_link`. The URL stays valid for at least 5 minutes. The storage checks that signature and nothing else, so the launcher does not send a bearer token or any other credential to the storage. Which players get such a URL is the decision of the backend, see [api.md](api.md#test-servers).

Everything else stays public. The objects of a test profile, its manifest and its files, are read by their keys under `objects/`. These keys are BLAKE3 hashes that only the manifest lists, and the manifest is reachable only through the ref, so they are not guessable. The signed ref and the manifest are verified exactly as for a public profile, see [Check order](#check-order).

Turning `test` on or off moves the ref between the two keys, as described in step 4 of the publish order. The manifest is not touched and the sequence number does not change.

## Webhook

The publisher can tell another system that a publication is done. The webhook is optional and is given with `publish --webhook <URL>`. The URL may be any URL.

After step 4 of a successful run the publisher sends one `POST` request to the URL, with a JSON body and `Content-Type: application/json`. It sends the request also when no profile changed. The body is an object with one key, `profiles`, which has one entry for every profile of the repository, sorted by profile id.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `profiles` | array of objects | required | One entry for every profile of the repository, sorted by `id`. |
| `profiles[].id` | string | required | The profile id. |
| `profiles[].sequence` | integer | required | The sequence number of the current manifest of the profile. |
| `profiles[].changed` | boolean | required | `true` when this run wrote the ref of the profile: for a new manifest, or to move the same ref to the other key after `test` was switched. `false` otherwise. |
| `profiles[].test` | boolean | required | `true` when the ref of the profile is at the test key, `false` when it is at the public key. |

```json
{
  "profiles": [
    {
      "id": "main",
      "sequence": 7,
      "changed": true,
      "test": false
    },
    {
      "id": "dev",
      "sequence": 3,
      "changed": false,
      "test": true
    }
  ]
}
```

Any `2xx` status is success. Any other status, and a network error, make the publisher fail, but the refs are already switched and stay as they are. The publisher does not retry. It waits at most 10 seconds to connect and 60 seconds in total.

The URL may carry a secret, so the publisher never prints it, in an error or anywhere else. There is no other authentication: the request is not signed, so a receiver can trust it only through a secret in the URL.

## Several storage bases

`GET /meta` returns a list of base URLs, at least one. They are mirrors: every base must hold the same keys with the same bytes. A launcher builds the URL of an object by appending the key to a base, after adding a trailing `/` to the base when it has none.

For one object the launcher tries up to 4 attempts, with a pause that doubles after each failed attempt (0.5, 1 and 2 seconds). The first attempt uses the first base, the second attempt the second base, and so on, going back to the first base after the last. An attempt fails on a network error, on a status other than success, and on a wrong size or hash. With one base all attempts go to it. A ref is fetched from the exact URL the backend gave, with the same number of attempts and no change of base.

A launcher resumes an interrupted download of a file with a `Range` request when the server supports it. A server that ignores `Range` and answers with the whole body is accepted. The launcher does not ask for compressed responses.
