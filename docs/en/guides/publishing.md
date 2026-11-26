# Publishing a client repository

This guide takes a project from a client repository to a published storage behind a CDN. It explains how to write the repository, how to sign and publish it, how to set caching for the files, and how to run it all in CI. The formats are defined in the spec; this guide links the page for each definition. The backend that hands the storage addresses to launchers is in the guide [backend.md](backend.md), and the launcher itself is in the guide [launcher.md](launcher.md).

Russian version: [Публикация репозитория клиента](../../ru/guides/publishing.md).

## The pipeline

The files of a project travel in four steps:

1. The client repository is a git repository with the files of the game and one `profile.toml` per profile. The admin edits it.
2. A CI job runs `equil-publisher publish` on every push. It hashes every file, uploads what the storage is missing and signs one manifest per profile.
3. The storage holds the result as static files, and a CDN in front of it serves them to players. The publisher is the only writer.
4. The launcher reads the storage, checks the signatures against the public keys compiled into it and downloads what is missing on the player's disk.

Start from the client template, `templates/client` in the launcher repository. [Its README](../../../templates/client/README.md) has the steps: copying the template, adding the launcher as a submodule, the CI secrets and a local try. This guide does not repeat them and covers what the README leaves out.

## What the admin writes

The layout of the repository is in [repository.md](../spec/repository.md) and the keys of `profile.toml` are in [profile.md](../spec/profile.md). The manifest that the publisher builds from them is in [manifest.md](../spec/manifest.md).

### Strict, once and everything else

Every file under `<profile>/client/` is published, and the `strict` list of `profile.toml` decides how the launcher keeps it on the player's disk.

| Kind | Which files | What the launcher does |
| --- | --- | --- |
| `strict` | The paths in `strict`, and everything inside them. | Checks the full hash on Play, replaces a changed file and deletes a file in these paths that is not in the manifest. |
| `once` | Every other published file. | Checks that the file is present and never overwrites it. |
| Neither | Files that are not in the repository: saves, screenshots, logs and whatever the game or the player adds outside the strict paths. | Leaves them alone. |

Put into `strict` what must be identical for every player: the jar of the game, the libraries and the mods. A player cannot keep an extra mod in a strict `mods` folder, because the launcher deletes it. The Java runtimes are always strict and need no entry. Put into `once` what the player may change: `options.txt`, `servers.dat` and the configs. A `once` file is a starting copy. When you change it in the repository, the players who already have it keep their own version, and only a new install or a deleted file gets the new one.

```toml profile
main_class = "net.minecraft.client.main.Main"
classpath = ["libraries/guava.jar", "client.jar"]
jvm_args = ["-Xmx${max_memory}M", "-cp", "${classpath}"]
game_args = ["--username", "${username}", "--gameDir", "${game_dir}"]
strict = ["mods", "libraries", "client.jar"]

[java]
dir = "runtimes/java25"
executable = "bin/java"
```

With this profile the files `mods/map.jar`, `libraries/guava.jar` and `client.jar` are strict. `options.txt` and `config/map.toml` in the client directory are `once`. A world in `saves/` that the game creates is neither. The `linked` key, which says what an alt copy of the client shares, is in [profile.md](../spec/profile.md#strict-paths-and-linked-folders).

### Runtimes

A Java runtime is a complete Java installation for one platform, kept in the repository as a directory named `<edition>-<os>-<arch>`, for example `runtimes/java25-linux-x86_64`. The edition is `java.dir` of the profile. Make one directory per platform that your players use, from the eight platforms of [conventions.md](../spec/conventions.md#platforms). A platform without its directory is skipped, and the launcher on that platform cannot start the profile. Set the executable bit on the `java` binary before you commit it: the publisher copies the bit, and it writes `false` for every file when it runs on Windows. A platform may use another edition through `[platforms.java]`. Several profiles may share one runtime directory. The directory must not lie inside a client directory. See [repository.md](../spec/repository.md#java-runtime-directories).

### Mod groups

A mod group is a set of optional files that the player switches on and off in the launcher. Each file belongs to one group at most, and `publish` fails when a file is in two. Keep the files of a group under a strict path such as `mods`: a file of a switched-off group is not downloaded, and only under a strict path does the launcher also delete a copy that is already on the disk. The keys are in [profile.md](../spec/profile.md#mod-groups).

### Test profiles

A profile with `test = true` is a test profile. The publisher writes its ref to `test/profiles/<id>/current.json` instead of `profiles/<id>/current.json`, so that the storage can keep it from the public. Only the backend decides who sees such a profile and how the manifest URL is signed; the guide [backend.md](backend.md#test-servers) describes it. Turning `test` on or off moves the ref between the two keys and keeps the manifest and its sequence. See [storage.md](../spec/storage.md#test-profiles).

### Minecraft assets

A profile with `minecraft_version` makes `publish` fetch the assets of that version from Mojang and store them in your storage, so that players never talk to Mojang. The CI job therefore needs outgoing HTTPS access to Mojang's servers, `piston-meta.mojang.com` and `resources.download.minecraft.net`. A request is tried up to 3 times when the network or Mojang's server fails (a `5xx` or `429` answer); any other `4xx` answer fails at once. A version that Mojang does not list fails the whole run. Every run fetches the assets again, because the object key is the BLAKE3 hash, which only the bytes can give. Objects that are already in the storage are not uploaded again, so a rerun costs download time and no upload. A repository in which no profile sets `minecraft_version` needs the network for the storage only. See [profile.md](../spec/profile.md#top-level-keys).

### Contact lines

`publisher.toml` in the root of the repository holds `contacts`, lines that the launcher shows to a player when a profile cannot start. The publisher copies them into the manifest of every profile. The syntax of a line, with its links, is in [conventions.md](../spec/conventions.md#contact-lines). A change of a line is a change of every manifest, so the next run publishes all profiles with a new sequence.

```toml publisher
contacts = [
    "Discord: [our server](https://discord.gg/example)",
    "E-mail: [admin@example.org](mailto:admin@example.org)",
]
```

## Keys

The publisher signs every manifest and the release manifest with an Ed25519 key. Make the key once:

```sh
equil-publisher keygen project.key
```

The command writes the secret key to the file with access for the owner only on Unix, and prints the public key. It never overwrites a file. The public key goes into `public_keys` of `launcher.toml`, so it is compiled into the launcher, and that is the whole of the trust: a launcher accepts a manifest only when its signature comes from one of these keys. The secret key goes into the CI secret `EQUIL_SIGNING_KEY`, with the text of the file as its value. Keep a copy of the secret key in a safe place and never commit it; the template `.gitignore` skips `*.key`. Whoever holds the key can publish to your players.

### Rotating a key

`public_keys` is a list, and a launcher trusts every key in it. To change the signing key without breaking the players:

1. Make a new key with `keygen`.
2. Build a launcher whose `public_keys` has both the old and the new public key, and release it. The prestarter of every player updates the launcher at start.
3. When the players have the new launcher, put the new secret key into `EQUIL_SIGNING_KEY` and publish. The next manifests carry the new key.
4. In a later launcher build, drop the old public key.

A launcher that has not got the new key rejects what the new key signed, so do not skip step 2. The rules of the key list are in [conventions.md](../spec/conventions.md#hashes-keys-and-signatures).

## The publish command

```sh
equil-publisher publish --repo . --storage s3://my-bucket/game
```

### Options

| Option | Required | Meaning |
| --- | --- | --- |
| `--repo <REPO>` | yes | The client repository: one `<id>/profile.toml` per profile. |
| `--storage <STORAGE>` | yes | A local directory, or `s3://bucket[/prefix]`. |
| `--key-file <KEY_FILE>` | no | The secret key file. Without it the command reads the variable `EQUIL_SIGNING_KEY`. With neither, it fails. |
| `--webhook <URL>` | no | Called with a POST once everything is published. Its failure makes the command fail, but the profiles are already switched. |

The command prints one line per profile, with its sequence number and `published` or `unchanged`, and then the number of uploaded and skipped items. It does not print the key or the webhook URL, not even in an error. The log level is set with the variable `RUST_LOG`, and the default is `info`.

### What a run does

A run reads the whole repository first and stops at the first bad input, before anything is written. See [Rejected input](../spec/repository.md#rejected-input). Then it writes in this order, as defined in [storage.md](../spec/storage.md#publish-order):

1. The file objects, each only when its key is missing from the storage.
2. The Mojang asset objects, for the profiles with `minecraft_version`.
3. The manifest objects of the profiles whose manifest is new.
4. The refs, one profile at a time. A ref is the switch: before it the players see the old manifest, after it the new one.
5. The webhook, when one is given.

Every file is hashed on every run, with no cache between runs, so the cost of a run grows with the size of the repository and not with the size of the change. Only the objects that the storage lacks are uploaded. The manifest of a profile gets the previous sequence plus one when its bytes changed and keeps the sequence when they did not; the rule is in [manifest.md](../spec/manifest.md#sequence-and-rollback-protection). The publisher reads the previous ref from the storage to know the sequence, so a storage that lost its refs starts again at 1, and a launcher that has seen a higher number rejects it.

### Reruns, failures and changing files

A rerun with nothing changed uploads nothing: it prints `uploaded 0` and a skip count, every profile is `unchanged` and no ref is written.

An error stops the run where it happened and leaves what was written. Objects that no ref points to yet are harmless and are reused by the next run, and refs that are already switched stay switched. The fix for any failed run is the same: remove the cause and run again. A ref that exists but cannot be read, or whose manifest is missing, stops the run: the publisher does not guess a sequence, because a guess could roll players back.

A file that changes while it is being published, for example by a build step that writes into the repository, fails the run with an error that names the file, because the bytes that are sent no longer match the hash. Publish from a checkout that nothing else writes to.

A failed webhook is different: the profiles are switched already, the command exits with an error, and the profiles are live. A rerun then reports every profile as `unchanged`, so a receiver of the webhook must not act on `changed` alone; see [The webhook](#the-webhook).

## Storage targets

The `--storage` option takes one of two kinds of target, and one run writes to one target.

### A local directory

Any path that is not `s3://` is a directory, which the publisher creates when it is missing. Serve the directory with any static HTTP server, such as nginx, and the files are ready for players. Use it for a try on one machine, for a server that holds the files itself, or as the first step of a copy to some other storage. The storage format is a plain tree of files, defined in [storage.md](../spec/storage.md#keys).

### S3

`s3://bucket[/prefix]` opens an S3 bucket, and the prefix becomes the root of the storage inside the bucket. The credentials and the endpoint come from the environment, as `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION` and, for a provider that is not Amazon, `AWS_ENDPOINT`. Other `AWS_*` variables that the S3 client reads also work. Players must be able to read the keys `objects/`, `profiles/` and `launcher/`, directly or through the CDN, and `test/` must not be public.

### Mirrors

`GET /meta` of the backend may list several base URLs of the storage. They are mirrors: every base holds the same keys with the same bytes, and the launcher retries an object on the next base when one fails. The publisher writes one target per run, so a mirror is kept by you. Copy to each mirror in the order that the publisher itself uses: the objects first and the refs last, so that no mirror has a ref whose objects are not there yet. Copy the objects with a plain sync, since an object never changes and is never deleted, and copy the refs after it. If you publish to each mirror separately with `publish`, give every mirror every publication, because the sequence comes from the previous ref of that mirror and two mirrors with different histories end with different manifests.

## Caching

The publisher writes no `Cache-Control` and no `Content-Type`. Both are set at the storage or the CDN, per key prefix. The launcher needs the exact bytes of the files and does not depend on the content type.

### Rules by prefix

| Prefix | Rule |
| --- | --- |
| `objects/` | `Cache-Control: public, max-age=31536000, immutable`. The key is the hash of the content, so the bytes behind a key never change. |
| `profiles/` | The refs `profiles/<id>/current.json`. `Cache-Control: no-cache`, so that a cache revalidates, or `max-age` of a few seconds. Purge after a publish. |
| `launcher/` | The ref `launcher/current.json`. The same rule as `profiles/`. |
| `test/` | `Cache-Control: no-store`. Never in a shared cache, except with the whole query in the cache key and the signature checked on every request. |

### Stale refs

A ref is the only mutable key, so a cache that holds an old one is the one thing that can go wrong. Players behind it get the old manifest. That manifest is still correct and signed, and its objects are still in the storage, because the publisher never deletes one, so the game works and is only late. Worse is the other case: when a launcher has seen sequence 7 from a fresh cache and a stale cache next gives it sequence 6, it rejects the ref, as defined in [manifest.md](../spec/manifest.md#sequence-and-rollback-protection), and the player gets an error until the stale copy expires. A short lifetime for refs avoids it, and so does a purge of the refs after each publish, for example from the webhook. When a profile changes its `test` flag, purge both of its keys.

A CDN may cache a `404` of an object. The publisher writes the objects before the refs, so a key is there before anything refers to it; do not cache a `404` of `objects/` for long, in case a request came earlier.

### Test refs

The ref of a test profile is read through a URL that carries an access query, signed by the storage or the CDN, as described in [storage.md](../spec/storage.md#test-profiles). The backend (see [backend.md](backend.md#the-signed-manifest-url)) creates that URL. Do not let a shared cache keep `test/`: a cached answer would reach players who have no URL of their own. If the CDN must cache it, put the whole query into the cache key and check the signature on every request, even for a cached copy. The simplest choice is `no-store` and a check at the origin. The objects of a test profile are public under `objects/` and follow the rule of `objects/`.

### Range requests

The launcher resumes an interrupted download of a file with a `Range` request, so the storage and the CDN must pass `Range` and answer `206`. A server that ignores `Range` and sends the whole file still works, only slower. The launcher does not ask for compressed responses, and a CDN must not change the bytes of an object: no compression of the stored content, no minifying, no image optimizing. The size and the hash are checked, and a changed object is rejected.

### An nginx example

This serves a directory that `publish` wrote, with the rules of the table above. The `test/` location checks a signed query with `secure_link`, and the signature scheme is the one that the backend uses to make the URL.

```nginx
server {
    listen 80;
    server_name storage.example.org;
    root /srv/storage;

    location /objects/ {
        add_header Cache-Control "public, max-age=31536000, immutable";
        try_files $uri =404;
    }

    location ~ ^/(profiles|launcher)/ {
        add_header Cache-Control "no-cache";
        try_files $uri =404;
    }

    location /test/ {
        secure_link $arg_md5,$arg_expires;
        secure_link_md5 "$secure_link_expires$uri <secret>";
        if ($secure_link = "") { return 403; }
        if ($secure_link = "0") { return 403; }
        add_header Cache-Control "no-store";
        try_files $uri =404;
    }
}
```

nginx serves `Range` for static files by default. Add TLS to the `listen` line before you publish the address: the launcher downloads from the base URLs that the backend gives it. The default access log keeps the query of a `test/` request, signature included; the guide [backend.md](backend.md#an-nginx-location) shows a log format without it.

### A CDN

The same rules apply to any CDN, in its own words:

- Cache `objects/*` for a year with `immutable`, and let the CDN hold it as long as it likes.
- Cache the two kinds of ref for a few seconds at most, or revalidate on every request, and use the purge API of the CDN after a publish.
- Do not cache `test/*`, or cache it only with the whole query string in the cache key, and keep the signature check of the CDN on for every request.
- Let `Range` through, and turn off every transformation of the body.
- Let the CDN fetch from the bucket with its own read access, so that the bucket itself need not be public.
- Do not hide the origin errors behind a long-lived error page: a `5xx` that the CDN caches looks like a missing file to the launcher.

## CI

The template has one workflow for each of the two hosts, `.github/workflows/publish.yml` for GitHub and `.gitea/workflows/publish.yml` for Gitea. Keep the folder of your host. The workflow runs on every push and on `workflow_dispatch`, which is the button for a manual run. It checks out the repository with its submodules and with `lfs: true`, builds `equil-publisher` from the submodule and runs `publish --repo . --storage "$EQUIL_STORAGE"`. A `concurrency` group allows one publication at a time, since two runs at once could switch a profile to an older state.

The secrets and variables, `EQUIL_SIGNING_KEY`, `EQUIL_STORAGE`, the `AWS_*` keys and `EQUIL_WEBHOOK`, are listed in [the template README](../../../templates/client/README.md#secrets-and-variables). Because the workflow runs on every push, a push to any branch publishes. Restrict `on.push` to your release branch when only that branch should reach players.

Git LFS holds the big files. A jar or a runtime in plain git makes the repository slow, and the workflow already checks out the LFS files. Make sure that LFS is set up on the host before the first push of such files. The hash of a file is the hash of the real content, not of an LFS pointer, so a checkout without `lfs: true` would publish pointers; do not remove the option.

The job downloads the Mojang assets whenever a profile sets `minecraft_version`, and it hashes every file on every run. A runner with a fast disk and a good link to the storage shortens it most.

## The webhook

`--webhook <URL>` makes the publisher send one `POST` to the URL after every ref is written. The body is JSON with one entry for each profile of the repository: `id`, `sequence`, `changed` and `test`. The fields are defined in [storage.md](../spec/storage.md#webhook).

```json
{
  "profiles": [
    { "id": "main", "sequence": 7, "changed": true, "test": false }
  ]
}
```

The call is made on every successful run, also when nothing changed. A `2xx` answer is success. The publisher does not retry, and waits at most 10 seconds to connect and 60 seconds in total. Any other answer fails the command, with the refs already switched.

Use it for two things:

- Tell the backend to refresh its list of profiles, so that a new profile or a new `test` flag shows up at once.
- Purge the refs at the CDN: `profiles/<id>/current.json` of each public entry, and `test/profiles/<id>/current.json` of the test entries. `launcher/current.json` is written by `publish-launcher`, which has no webhook, so purge it by hand or in the release job.

Purge for every entry whose `changed` is true. When the call of a run failed, the next run sends `changed: false` for the same profiles, so a receiver that must be sure should also purge when it sees a `sequence` that it has not seen before. The secret of the webhook is its URL: the request is not signed, and the receiver trusts it only because the address is hard to guess. Keep the URL in the CI secret `EQUIL_WEBHOOK`, use `https`, and make it long and random.
