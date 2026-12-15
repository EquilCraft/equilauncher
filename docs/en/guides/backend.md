# Backend guide

This guide is for the admin and the developer of a project who write its backend: the server that the launcher talks to. It tells what to build, in which order the launcher calls it, and how to run test servers. The definitions are in the spec, and this guide links them instead of copying them: [api.md](../spec/api.md) is the launcher API, [yggdrasil.md](../spec/yggdrasil.md) the optional section for authlib-injector, [storage.md](../spec/storage.md) the storage, [conventions.md](../spec/conventions.md) the primitives, [release.md](../spec/release.md) the release manifest, and [openapi.yaml](../../openapi.yaml) is the machine-readable schema. The publishing side is in the guide [publishing.md](publishing.md).

Russian version: [Руководство по бэкенду](../../ru/guides/backend.md).

## The parts

A project has three parts besides the player's machine.

| Part | What it is | Who writes it |
| --- | --- | --- |
| The backend | The project's own server. It speaks the launcher API: it knows the players, logs them in, lists the profiles they may start and creates game sessions. | You. |
| The static storage | Plain files behind HTTPS: the objects, the signed refs and the release. | The publisher fills it, any static file host serves it. |
| The launcher | The program of the player. It knows only the backend URL compiled into it. | The launcher template builds it. |

The backend serves no game files and verifies none. It only tells the launcher where the storage is (`storage` in `GET /meta`) and where the signed ref of each profile manifest is (`manifest_url` in `GET /profiles`). The launcher downloads from the storage and checks the signature and every hash itself, with the keys compiled into it, so a wrong answer of the backend can send it to the wrong place but cannot make it accept a file that is not signed.

## The calls in order

This is the order in which a launcher makes the calls, except `GET /account`, which this version of the launcher does not make. Every call of the launcher API carries `Equil-Spec-Version: 1`; the calls with "access token" in the Access column also carry `Authorization: Bearer <access_token>`.

| Call | Access | When | Spec |
| --- | --- | --- | --- |
| `GET /meta` | none | First, on the compiled-in backend URL, before any login. The launcher reads it again before it downloads a manifest and before Play, to get the current `storage`. | [GET /meta](../spec/api.md#get-meta) |
| `POST /auth/login` | none | At login, in a loop: the first call has no `flow`, every next one repeats the `flow` of the last step, until the backend answers `done`. | [The login flow](../spec/api.md#the-login-flow) |
| `GET /account` | access token | Reads the account of an access token. The launcher of this version does not call it, because the `done` answer of the login already carries the account, but the call is part of the spec, so a backend must still serve it. | [GET /account](../spec/api.md#get-account) |
| `GET /profiles` | access token | When the profile list is shown, and again right before each manifest fetch, so that a test server gets a fresh URL. | [GET /profiles](../spec/api.md#get-profiles) |
| `POST /sessions` | access token | When the player presses Play, after the files are verified. | [POST /sessions](../spec/api.md#post-sessions) |
| `POST /sessions/{id}/extend` | access token | Every `extend_interval` seconds while the game runs. | [Extend](../spec/api.md#post-sessionsidextend) |
| `DELETE /sessions/{id}` | access token | When the game exits. | [DELETE /sessions/{id}](../spec/api.md#delete-sessionsid) |
| `POST /auth/refresh` | none | 30 seconds before the access token expires, and once after a `401`. | [Refreshing on a 401](../spec/api.md#refreshing-on-a-401) |
| `POST /auth/logout` | access token | When the player removes an account. The launcher ignores a failure of this call. | [POST /auth/logout](../spec/api.md#post-authlogout) |

## The handshake

### The spec version

Every request must carry `Equil-Spec-Version: 1`. A backend that gets another value, or none, answers `400` with the code `spec_version_mismatch` and a message for the player. The launcher also compares `spec_version` in the `GET /meta` answer with its own number and stops with an error when they differ. There is no negotiation and no compatibility mode: a backend written for another spec version has to be updated together with the launchers. Only the Yggdrasil section is exempt, because authlib sends no such header.

### Storage bases and the public key

`storage` lists at least one absolute base URL of the static storage. The bases are mirrors that hold the same keys with the same bytes, and the launcher tries them in turn (see [Several storage bases](../spec/storage.md#several-storage-bases)). The backend is the only place the launcher learns them from, so moving the storage to another host is a change of this list and nothing else.

`public_key` is the Ed25519 public key of the publisher in base64. Only the demo build uses it: it trusts the first key it sees. A project build has its keys compiled in and ignores the field, so a production backend can leave it out.

### The launcher requirement

`launcher` tells which build the launcher must run: `release_url` is the URL of the signed ref of the release manifest, and `required_build` is the `build` of the release manifest behind it. Keep the two equal. After each `publish-launcher` the build behind `launcher/current.json` changes, so change `required_build` at the same moment. The demo backend does it by reading `launcher/current.json` and the manifest on every request (see `crates/equil-publisher/src/serve/profiles.rs`); a project backend can do the same, or set the number from its release pipeline. Leave `launcher` out while no release is published. The rules of the release manifest are in [release.md](../spec/release.md#build-and-the-launcher-requirement).

```json meta
{
  "spec_version": 1,
  "project": {
    "name": "Example"
  },
  "storage": [
    "https://cdn.example.org/storage/"
  ],
  "public_key": "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=",
  "launcher": {
    "required_build": 42,
    "release_url": "https://cdn.example.org/storage/launcher/current.json"
  }
}
```

## Login and accounts

### Login steps

The backend decides what the player has to do, and the launcher draws it without knowing what it means. A login is a loop of `POST /auth/login` calls (see [The login flow](../spec/api.md#the-login-flow)). Each answer is either `done` with the tokens and the account, or a `step`. There are two kinds of step.

- A `form` step. The launcher shows the `title`, the `message` and one input for each field. A field is `text`, `password` or `code`. The launcher sends the entered values back, keyed by the field `id`. The first step of a plain login is a form with a name and a password; a second step with a `code` field is a two-factor check. A form can carry `poll_interval` when the player can also complete it outside the launcher, such as a code step whose chat message has a button to approve the login: while it is on screen, the launcher also polls it with empty `values`, and the backend answers the very same step, unchanged, until the step is completed or refused elsewhere (see [The login flow](../spec/api.md#the-login-flow)). A form with `poll_interval` and no fields, such as a step that only the button in the chat message completes, has nothing to send: the launcher shows its `title` and `message` and only polls.
- An `external` step. The launcher opens `url` in the system browser and calls `POST /auth/login` again with empty `values` every `poll_interval` seconds. While the player has not finished in the browser, the backend answers with the same step and the same `flow`. When the browser part is done, the next answer is `done` or the next step. The page at `url` is the backend's own, for example the start of an OAuth login.

The `flow` names one login attempt: make it unguessable, keep what the backend knows about the attempt under it, and answer `400` `invalid_request` for a `flow` it does not know. A login form can stay on screen for hours, so when the backend refuses the first form with `400`, the launcher starts a new flow once and sends the typed values to its first form if that form has the same fields. A wrong password or a banned account is `403` `forbidden`, with a message that the player can read.

```json login-response
{
  "status": "step",
  "flow": "f-77a0",
  "step": {
    "type": "external",
    "title": "Log in with Discord",
    "url": "https://backend.example.org/oauth/start?flow=f-77a0",
    "poll_interval": 2
  }
}
```

### Tokens and rotation

A `done` login and every `POST /auth/refresh` return the same object: a short-lived access token, `expires_in` seconds, and a long-lived refresh token. The launcher refreshes 30 seconds before the access token expires, and once more after a `401`. If the refresh answers `400`, `401` or `403`, the session is over and the player logs in again.

The refresh token may rotate, and it is the backend's choice. A backend that rotates returns a new `refresh_token` and makes the old one stop working at once. A backend that does not rotate returns the same one. `POST /auth/logout` invalidates the refresh token that it is given; it needs an access token too, because the launcher refreshes before it logs out. See [Tokens and rotation](../spec/api.md#tokens-and-rotation) for the full rules and where the launcher stores them.

```json tokens
{
  "access_token": "example-access-token",
  "expires_in": 900,
  "refresh_token": "example-refresh-token"
}
```

### Accounts

An account has a `uuid` and a `username`, and optionally a `skin_url`.

- Give every account one stable UUID, and return the same one at every login. The game and the game servers know a player by it, and a different UUID is a different player. The demo backend derives it from the username, so it is the same after a restart.
- The UUID is written with hyphens in the launcher API. The launcher puts it into the placeholder `${uuid}` as 32 hex digits, and the Yggdrasil section uses that form too.
- `skin_url` is the absolute URL of the skin image. Leave it out when there is none.

## Profiles

`GET /profiles` lists the profiles that the player may start. Each entry has the `id` that is the directory name in the client repository, a `name` for display, and a `manifest_url`. That URL is the signed ref of the profile manifest, built from one of the storage bases: `<base>profiles/<id>/current.json`, or `<base>test/profiles/<id>/current.json` for a test profile (see [Keys](../spec/storage.md#keys)). The backend does not read or verify the manifest to make the list; the launcher does.

`version` is a line for the player, the Minecraft version. Copy it from `minecraft_version` of the profile manifest and leave it out when the manifest has none. The launcher only displays it. The backend does not need the signature to read it, but it has to refresh it: after each publication the publisher can call the webhook of `publish --webhook <URL>` (see [Webhook](../spec/storage.md#webhook)). The call says which profiles it wrote (`changed`) and where each ref is (`test`). The backend then reads the ref at that key, takes the object that the ref names from `objects/<2 hex>/<hash>`, and stores `minecraft_version`. The request is not signed, so keep a secret in the webhook URL and check it, and do not rely on the call alone: read the versions when the backend starts too.

To mark a server under maintenance, set `maintenance` to `true` in its entry, and add `maintenance_message` for a text of your own, for example the time the work ends. Leave both keys out otherwise: `false` and an absent message are the defaults. The launcher marks the profile and shows the message, or its own line when there is none. It still lets the player start the profile, so decide in `POST /sessions` whether to refuse with `403` `forbidden` (see [Maintenance](../spec/api.md#maintenance)) or to leave joining to the game server.

```json profile-list
{
  "profiles": [
    {
      "id": "main",
      "name": "Main server",
      "description": "Survival",
      "version": "1.20.1",
      "manifest_url": "https://cdn.example.org/storage/profiles/main/current.json"
    },
    {
      "id": "dev",
      "name": "Dev server",
      "test": true,
      "manifest_url": "https://example-bucket.s3.amazonaws.com/test/profiles/dev/current.json?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Expires=600&X-Amz-SignedHeaders=host&X-Amz-Signature=0123456789abcdef"
    }
  ]
}
```

## Test servers

A test server is a profile with `test = true` in its `profile.toml`. The publisher keeps its ref under `test/profiles/<id>/current.json`, where the storage does not serve it to everyone. Which players test, how the URL is signed and what the storage allows are decided in the backend and the storage. The contract is in [Test servers](../spec/api.md#test-servers) and [Test profiles](../spec/storage.md#test-profiles).

### Who may test

The backend decides it, and the spec does not say how: a role, a list, a flag in the account database. Two rules follow.

- Only a tester gets test profiles in `GET /profiles`. For every other player the profile does not exist.
- For a test profile, `POST /sessions` either refuses with `403` `forbidden` anyone who may not test, with a message for the player, or leaves joining to the game server. Hiding the profile from the list is not enough, because the id can be guessed, so if the backend does not refuse, the game server must.

The demo backend does this with `--tester <USERNAME>`.

### The signed manifest URL

For a tester, `manifest_url` of a test profile is the URL of the ref plus an access query that the storage understands. The URL must be valid for at least 5 minutes. The launcher uses the URL as it is, never changes it, and sends no bearer token and no other credential to the storage, so the signature in the query is the only thing that opens the ref. Only the ref is behind it: the manifest and the files are objects under `objects/`, which are public, and they are verified like those of any profile.

### Why expiry is safe

An expiring URL cannot break a download. The launcher calls `GET /profiles` again right before each manifest fetch and takes the URL from that answer, so the URL is seconds old when it is used. The signed part is one small ref, fetched at once. The long part, the download of files, goes to public objects with no signature to expire. A URL that has expired in the meantime only means that the next Play asks the backend again.

### Recipe: S3 presigned URL

Presign a `GET` of the ref key with a credential that can read only `test/`. On the command line:

```sh
aws s3 presign s3://example-bucket/test/profiles/dev/current.json --expires-in 600
```

The command prints the full URL with the signature in its query. The backend does the same with the SDK of its language, for each tester and each listing. `--expires-in` is in seconds, and 600 leaves a margin over the 5 minutes. A URL signed with temporary credentials stops working when those credentials expire, so a short-lived role can make the URL shorter than you asked for. Check the real lifetime.

### Recipe: nginx secure_link

nginx checks a hash and an expiry time in the query. The backend builds them with the shared secret. This shell shows the algorithm; the backend does the same in code:

```sh
expires=$(( $(date +%s) + 600 ))
uri=/storage/test/profiles/dev/current.json
md5=$(printf '%s' "$expires$uri <secret>" | openssl md5 -binary | openssl base64 | tr '+/' '-_' | tr -d '=')
printf 'https://cdn.example.org%s?md5=%s&expires=%s\n' "$uri" "$md5" "$expires"
```

The `uri` is the path as nginx sees it after normalising, `<secret>` is the shared secret, and the `location` that checks it is in [An nginx location](#an-nginx-location). The module `ngx_http_secure_link_module` has to be built into nginx; `nginx -V` shows `--with-http_secure_link_module` when it is.

### Recipe: a CDN

Most CDNs sign a URL or check a token. Use the one of yours, with its rule for the path `test/` only: CloudFront signed URLs with a custom or canned policy, or the token authentication of a CDN that has one. The backend builds the URL with the signing algorithm of the CDN, with an expiry of at least 5 minutes, and puts the whole result, query included, into `manifest_url`. The requirement on the CDN is the same as for the other two: the path `test/` is refused without a valid signature, and `objects/`, `profiles/` and `launcher/` are open.

## The storage rule for test/

The prefix `test/` exists so that one rule covers every test ref, whatever the profiles are called: public read on `objects/`, `profiles/` and `launcher/`, and no public read on `test/`. Do not write a rule per profile. When a profile switches `test` on or off, the publisher moves its ref between the two keys, and the rule keeps working with no change. The publisher also deletes the old key, so the publisher's credential needs to write and delete in `test/` too.

### An S3 bucket

Allow public `GetObject` on the three public prefixes and say nothing about `test/`. A bucket policy:

```json
{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Sid": "PublicStorage",
      "Effect": "Allow",
      "Principal": "*",
      "Action": "s3:GetObject",
      "Resource": [
        "arn:aws:s3:::example-bucket/objects/*",
        "arn:aws:s3:::example-bucket/profiles/*",
        "arn:aws:s3:::example-bucket/launcher/*"
      ]
    }
  ]
}
```

The Block Public Access settings of the bucket and the account must allow a public policy, or S3 refuses to save this one. Objects under `test/` then answer `403` to an anonymous request. The backend signs with a credential of its own, which is read-only:

```json
{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Effect": "Allow",
      "Action": "s3:GetObject",
      "Resource": "arn:aws:s3:::example-bucket/test/*"
    }
  ]
}
```

A presigned URL can do no more than the credential that signed it, so a leaked URL opens one ref for a few minutes and nothing else. Keep the credential out of the launcher, the logs and the repository.

### An nginx location

Serve the storage directory, and put the check on `test/` only. The `log_format` goes into the `http` context and leaves the query out, so the signature never reaches the log:

```nginx
log_format storage '$remote_addr [$time_local] "$request_method $uri" $status $body_bytes_sent';
```

The `server` block, with the TLS directives left out:

```nginx
server {
    listen 443 ssl;
    server_name cdn.example.org;
    access_log /var/log/nginx/storage.log storage;

    location /storage/ {
        alias /srv/equil/storage/;
    }

    location /storage/test/ {
        secure_link $arg_md5,$arg_expires;
        secure_link_md5 "$secure_link_expires$uri <secret>";
        if ($secure_link = "") { return 403; }
        if ($secure_link = "0") { return 403; }
        alias /srv/equil/storage/test/;
    }
}
```

An empty `$secure_link` is a wrong hash and `0` is an expired time. Both are refused.

## Game sessions

A game session is created when the game starts, extended while it runs and deleted when it exits (see [Lifecycle, placeholders and lifetime](../spec/api.md#lifecycle-placeholders-and-lifetime)). `POST /sessions` takes the `profile_id` and answers with a session `id`, a `game_token`, `expires_in`, `extend_interval` and `values`. Make `extend_interval` shorter than `expires_in`, so that a session survives a missed extend; the demo backend uses a third. After the launcher is killed, nobody deletes the session, and it lives until `expires_in` runs out. A session belongs to the account that created it: another account gets `404` `not_found` on extend and delete, and an expired session is the same `404`. `POST /sessions` answers `404` for a profile that does not exist and `403` for one the player may not start.

```json create-session
{
  "profile_id": "main"
}
```

```json session
{
  "id": "s-3d51",
  "game_token": "example-game-token",
  "expires_in": 120,
  "extend_interval": 40,
  "values": {
    "auth_url": "https://backend.example.org/yggdrasil"
  }
}
```

### Placeholders

The profile writes `${name}` in its arguments, and the launcher fills it. The launcher fills the built-in names itself: `username`, `uuid` (32 hex digits), `access_token`, which is the game token of the session and not the access token of the API, `max_memory`, and the paths. Every key of `values` becomes one more placeholder with its value, so the backend can pass data that the profile needs, such as `auth_url`. A built-in name always wins over a `values` key. The list and the places where placeholders are replaced are in [Placeholders](../spec/profile.md#placeholders), and the syntax is in [Placeholders](../spec/conventions.md#placeholders) of the conventions.

## The Yggdrasil section

A project whose game clients or servers use authlib-injector or a patched authlib implements the Yggdrasil section too, and passes the URL of its root as the value `auth_url` of the session. The launcher does not call it: the profile hands the URL to the game, and the game calls it with its game token. A project that does not use these tools leaves the section out. The endpoints, the `camelCase` keys, the UUIDs without hyphens and the separate error format are in [yggdrasil.md](../spec/yggdrasil.md).

## Errors

Every failure of a launcher operation uses one format, and the launcher shows the `message` to the player as it is. Write it for a player: short, in the language of the project, with what to do next. The code is one of `invalid_request`, `spec_version_mismatch`, `unauthorized`, `forbidden`, `not_found` and `internal`, with the statuses of [Errors](../spec/api.md#errors). A `500` message must not name the cause. A failure without a body in this format shows the player only the HTTP status, so do not let a proxy replace your errors with its own pages.

```json error
{
  "error": {
    "code": "forbidden",
    "message": "This account may not play this profile."
  }
}
```

## Security

- Serve the backend and the storage over HTTPS.
- Never log tokens, passwords or a signed query. That covers the access token, the refresh token, the game token, the body of a login call and the query of a test `manifest_url`. Check the access log of the backend, the storage and every proxy in front of them, because the default log of a web server writes the whole request line.
- Keep the signing secret of the storage and the credential for presigning on the backend only.
- A secret in a config is a secret: keep it out of the repository.
- The webhook request is not signed. A secret in its URL is the only check, and the publisher never prints that URL.

## Trying a backend

Call it with `curl` before the launcher does. A call without the header must fail with `spec_version_mismatch`:

```sh
curl -i https://backend.example.org/meta
curl -i -H 'Equil-Spec-Version: 1' https://backend.example.org/meta
curl -i -X POST -H 'Equil-Spec-Version: 1' -H 'Content-Type: application/json' -d '{"values":{}}' https://backend.example.org/auth/login
curl -i -H 'Equil-Spec-Version: 1' -H 'Authorization: Bearer <access_token>' https://backend.example.org/profiles
```

Then point the demo binary `equilauncher` at it. On the first start it asks for the backend address and pins the key from `public_key`, so the backend has to send that field. The steps, and what to do when the key changes, are in [Try the demo](../../../README.md#try-the-demo). To compare your answers with a working backend, run `equil-publisher serve --memory` over a storage made by `publish`, and read its code in `crates/equil-publisher/src/serve/`. It accepts any password and keeps everything in memory, so it is a reference for the shapes of the answers, not a base for a production backend.
