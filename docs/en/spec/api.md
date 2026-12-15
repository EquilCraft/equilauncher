# Launcher API

This page describes the HTTP+JSON API that a project backend implements for the launcher: the metadata handshake, the login flow, tokens, the account, the profile list and game sessions. The normative, machine-readable schema is [openapi.yaml](../../openapi.yaml). This page explains it in prose and adds the behaviour that a backend author relies on. The primitives used here (versions, durations, placeholders, hashes) are defined in [conventions.md](conventions.md).

The API has one more, optional section: the Yggdrasil endpoints under `/yggdrasil` for authlib-injector. It is described in [yggdrasil.md](yggdrasil.md) and is not part of this page.

The backend never serves client files. It tells the launcher where static storage is (`storage` in `GET /meta`) and where the signed reference to each profile manifest is (`manifest_url` in `GET /profiles`). The documents behind those URLs are described in [manifest.md](manifest.md), [release.md](release.md) and [storage.md](storage.md), and the profile format is in [profile.md](profile.md).

## API conventions

### Spec version header

Every request of the launcher API carries the header `Equil-Spec-Version: 1`. A backend that does not receive exactly that value answers `400` with the error code `spec_version_mismatch`. There is no negotiation: the numbers must be equal.

The launcher also compares the `spec_version` field of the `GET /meta` answer with its own number and stops when they differ.

The Yggdrasil section does not use this header, because authlib does not send it.

### Durations and JSON

All durations are in seconds. Request and response bodies are JSON with `Content-Type: application/json`, in `snake_case` keys. A reader ignores keys it does not know, and a writer leaves optional keys out instead of writing `null`; see [conventions.md](conventions.md).

The launcher gives a request 10 seconds to connect and 30 seconds in total, and it does not retry on its own.

### Bearer authentication

The operations marked "access token" in this page need the header `Authorization: Bearer <access_token>`, where the access token comes from `POST /auth/login` or `POST /auth/refresh`. A missing, invalid or expired access token is answered with `401` and the error code `unauthorized`.

The operations marked "none" need no `Authorization` header. They still need the spec version header.

### Errors

Every failure of a launcher operation uses the one error format. The `message` is shown to the player verbatim, so a backend writes it for a player. The `code` is machine-readable and is one of the values below.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `error` | object | required | The failure. |
| `error.code` | string | required | One of the error codes. |
| `error.message` | string | required | Text for the player, shown verbatim. |

| Code | HTTP status | Meaning |
| --- | --- | --- |
| `invalid_request` | `400` | The request is malformed: the body is not valid JSON of the expected shape, a field is missing, or an id is unknown to a login flow. |
| `spec_version_mismatch` | `400` | The `Equil-Spec-Version` header is missing or differs from the spec version of the backend. |
| `unauthorized` | `401` | The access token is missing, invalid or expired. |
| `forbidden` | `403` | The backend refuses the request: a wrong password, a banned account, a profile the player may not start, a refresh token that is no longer valid. |
| `not_found` | `404` | The profile or the game session does not exist. |
| `internal` | `500` | The backend failed. The message must not reveal the cause. |

Every operation can also answer `400` and `500`. The tables of the operations below list only the other errors, and name `400` where the operation has its own reasons for it.

```json error
{
  "error": {
    "code": "spec_version_mismatch",
    "message": "This backend speaks spec version 2; update the launcher."
  }
}
```

A launcher that receives a failure status without a body in this format keeps only the HTTP status. It does not show the body of such an answer.

### Refreshing on a 401

An access token is short-lived. The launcher refreshes it before it expires, 30 seconds ahead of `expires_in`. When an operation is nevertheless answered with `401` and `unauthorized`, the launcher calls `POST /auth/refresh` once and repeats the operation once. If the repeat fails, the failure is final. If `POST /auth/refresh` answers `400`, `401` or `403`, the launcher considers the session ended, and the player has to log in again.

## Operations

| Operation | Access | Success | Purpose |
| --- | --- | --- | --- |
| `GET /meta` | none | `200` | Read the spec version, the project and the storage URLs. |
| `POST /auth/login` | none | `200` | Start or continue a login. |
| `POST /auth/refresh` | none | `200` | Exchange a refresh token for new tokens. |
| `POST /auth/logout` | access token | `204` | Invalidate a refresh token. |
| `GET /account` | access token | `200` | Read the signed-in account. |
| `GET /profiles` | access token | `200` | List the profiles the player can start. |
| `POST /sessions` | access token | `200` | Create a game session. |
| `POST /sessions/{id}/extend` | access token | `200` | Extend a game session. |
| `DELETE /sessions/{id}` | access token | `204` | Delete a game session. |

## The meta handshake

### GET /meta

The launcher calls this operation first, on the backend URL that is compiled into it. Every other URL the launcher uses comes from the backend. The operation needs no access token.

Response fields:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `spec_version` | integer | required | The spec version the backend speaks. It must be `1`. |
| `project` | object | required | The project. |
| `project.name` | string | required | The project name. |
| `storage` | array of strings | required | Base URLs of static storage, tried in order. At least one; a launcher with an empty list cannot sync and reports an error. Each is an absolute URL. An object is stored at `<base>/objects/<2 hex>/<hash>`, where `<2 hex>` is the first two characters of the BLAKE3 hash. |
| `public_key` | string | none | An Ed25519 public key in base64. Only builds that trust the first key they see (the demo binary) use it. A build with compiled-in keys ignores it. |
| `launcher` | object | none | The launcher requirement. |
| `launcher.required_build` | integer | required in `launcher` | The `build` number of the release manifest that `release_url` points to. |
| `launcher.release_url` | string | required in `launcher` | The URL of the signed ref of the release manifest. |

Errors: `400` (`spec_version_mismatch`) and `500`.

```json meta
{
  "spec_version": 1,
  "project": {
    "name": "Example"
  },
  "storage": [
    "https://cdn.example.org/storage/"
  ],
  "launcher": {
    "required_build": 42,
    "release_url": "https://cdn.example.org/storage/launcher/current.json"
  }
}
```

## Login

### The login flow

The login is a loop of calls to `POST /auth/login`. The backend decides what the player has to do, and the launcher shows it without knowing what it means.

1. The launcher calls `POST /auth/login` without `flow`. For the first call it sends whatever `values` it has.
2. The backend answers with `status` equal to `done`, with the tokens and the account, or with `status` equal to `step`. A step is one more thing the player has to complete. It carries an opaque `flow` identifier.
3. The launcher renders the step, then repeats `POST /auth/login` with that `flow` and the entered `values`, keyed by field id.
4. The loop ends when the backend answers `done`, or answers a failure.

There are two types of steps. The launcher renders each of them generically.

| Step `type` | What the launcher shows | What it sends back |
| --- | --- | --- |
| `form` | The `title`, the `message` and one input for every entry of `fields`. | `values` with one entry for every field, keyed by the field `id`. With `poll_interval`, also empty `values` every `poll_interval` seconds while the step is on screen; with `poll_interval` and no `fields`, only those. |
| `external` | A request to continue in the browser. The launcher opens `url` in the system browser. | Empty `values`, repeated every `poll_interval` seconds, until the backend answers `done` or another step. |

While an `external` step is pending, the backend answers the poll with the same step again. The `flow` stays the same.

A `form` step can carry `poll_interval` when the player can also complete it outside the launcher, for example by approving the login with a button in a chat message. While such a step is on screen, the launcher polls it as it polls an `external` step, except while the values the player sent are on their way. The backend answers a poll in one of three ways:

- `done`, once the step is completed elsewhere;
- the step it answered last, unchanged and `message` included, while nothing has happened;
- `403` `forbidden` with a message for the player, when the login was refused elsewhere or is over.

The launcher does not draw an unchanged step again, so what the player is typing stays. After a `403` it shows the message, and the login is over. The values that the player sends meanwhile are answered as for any `form` step.

A `form` step with `poll_interval` and no `fields` is completed outside the launcher only, for example with the button in the chat message alone. The launcher shows its `title` and `message` and waits: it has nothing to send, so it only polls.

The launcher polls nothing while its window is hidden in the tray, and polls again once the window is shown. It takes `poll_interval` as at least 1 and at most 60 seconds, and polls every 2 seconds when the number is not positive. A poll that gets no answer or a server error (`5xx`) does not end the login: the launcher polls again, and after each such poll in a row it waits twice as long, up to 30 seconds or `poll_interval` when that is longer.

A field has a `type` that tells the launcher what kind of input to draw. The `password` fields are hidden while the player types, and the `code` fields are short codes such as the one from an authenticator app.

| Key of a field | Type | Default | Meaning |
| --- | --- | --- | --- |
| `id` | string | required | The key of the entered value in `values`. |
| `type` | string | required | One of `text`, `password` and `code`. |
| `label` | string | required | The label shown to the player. |

### POST /auth/login

The operation needs no access token.

Request fields:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `flow` | string | none | The `flow` of the previous step. Left out on the first call. |
| `values` | object of strings | required | The entered values, keyed by field id. Empty when polling a step. |

The answer has a `status` key that tells the two kinds apart.

| Key of a `step` answer | Type | Default | Meaning |
| --- | --- | --- | --- |
| `status` | string | required | Always `step`. |
| `flow` | string | required | The opaque identifier of the flow. The launcher sends it back with the next call. |
| `step` | object | required | The step to complete. |
| `step.type` | string | required | One of `form` and `external`. |
| `step.title` | string | none | The heading of the step. |
| `step.message` | string | none | Text shown with the step. |
| `step.fields` | array of fields | empty | The fields to fill in. Empty or missing for `external`, and for a `form` step with `poll_interval` that the player completes outside the launcher only. |
| `step.url` | string | none | The URL to open in the browser. For `external`. |
| `step.poll_interval` | number | none | Seconds between polls, from 1 to 60. For `external`, and for a `form` step that the player can also complete outside the launcher. |

| Key of a `done` answer | Type | Default | Meaning |
| --- | --- | --- | --- |
| `status` | string | required | Always `done`. |
| `tokens` | object | required | The tokens, see the next section. |
| `account` | object | required | The account, see `GET /account`. |

Errors:

| Code | When |
| --- | --- |
| `400` `invalid_request` | The body is malformed, or `flow` is not known to the backend, or a field that the step asks for is missing. |
| `403` `forbidden` | The login is refused: a wrong password, a banned account. The message is shown to the player. Given as the answer to a poll, it ends the login. |

The first request below is the first call, with the credentials of the player. The first response is a `form` step.

```json login-request
{
  "values": {
    "username": "Steve",
    "password": "correct-horse"
  }
}
```

```json login-response
{
  "status": "step",
  "flow": "f-81b2",
  "step": {
    "type": "form",
    "title": "Two-factor authentication",
    "message": "Enter the code from your authenticator app.",
    "fields": [
      {
        "id": "code",
        "type": "code",
        "label": "Code"
      }
    ]
  }
}
```

The next call answers that step. It carries the `flow` and the value of the field.

```json login-request
{
  "flow": "f-81b2",
  "values": {
    "code": "123456"
  }
}
```

A `form` step that the player can also approve in a chat message carries `poll_interval`. The launcher polls it with an empty `values` every 2 seconds, and sends the code when the player enters one.

```json login-response
{
  "status": "step",
  "flow": "f-81b2",
  "step": {
    "type": "form",
    "title": "Two-factor authentication",
    "message": "Press Yes in the bot's message, or enter the code from your authenticator app.",
    "fields": [
      {
        "id": "code",
        "type": "code",
        "label": "Code"
      }
    ],
    "poll_interval": 2
  }
}
```

A `form` step that the player can only approve in a chat message has `poll_interval` and no `fields`. The launcher shows it with no input and no button to send, and polls it every 2 seconds.

```json login-response
{
  "status": "step",
  "flow": "f-81b2",
  "step": {
    "type": "form",
    "title": "Two-factor authentication",
    "message": "Press Yes in the bot's message to log in.",
    "poll_interval": 2
  }
}
```

An `external` step looks like this. The launcher opens the URL and polls with an empty `values` every 2 seconds.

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

```json login-request
{
  "flow": "f-77a0",
  "values": {}
}
```

When the login is complete the backend answers `done`.

```json login-response
{
  "status": "done",
  "tokens": {
    "access_token": "example-access-token",
    "expires_in": 900,
    "refresh_token": "example-refresh-token"
  },
  "account": {
    "uuid": "8667ba71-b85a-4004-af54-457a9734eed7",
    "username": "Steve"
  }
}
```

## Tokens

### Tokens and rotation

A login that ends with `done`, and every `POST /auth/refresh`, returns the same object.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `access_token` | string | required | A short-lived token that authorizes the launcher API. |
| `expires_in` | integer | required | Seconds until the access token expires. |
| `refresh_token` | string | required | A long-lived token. The launcher stores it. |

The refresh token is stored by the launcher in the OS secret store, else in a file readable only by the player; a first working probe of the OS store writes `secret_store = "os"` to the `launcher.toml` of the data directory, and any failed probe writes `"file"`, also over `"os"` or an invalid value; later starts then use `secrets.json` without trying the OS store, and the player writes `"os"` by hand to try again. `"os"` makes the launcher probe the OS store at every start until one probe fails. A `launcher.toml` that cannot be read or is not TOML gives a warning, acts as `"os"` and is never rewritten, so the probe repeats at every start. A token the OS store refuses (too long, or any other refusal) is kept in `secrets.json` in the data directory, readable only by the player, and read first; `launcher.toml` is not changed by that. The Windows Credential Manager holds at most 2560 bytes per secret, and the launcher stores a refresh token there as a 2-byte marker plus UTF-8, so a token of up to 2558 bytes of UTF-8 (2558 ASCII characters) fits; macOS and the Secret Service have no such limit. A backend that wants its tokens in the OS store on Windows keeps them at most 2558 bytes long. The access token lives in memory only. A refresh token may rotate: the `refresh_token` of a refresh answer may differ from the one that was sent. The launcher stores the returned one and drops the old one. A backend that rotates must make the old refresh token stop working, and a backend that does not rotate returns the same refresh token again.

The launcher never writes tokens to its logs, and a backend should not write them either.

```json tokens
{
  "access_token": "example-access-token",
  "expires_in": 900,
  "refresh_token": "example-refresh-token"
}
```

### POST /auth/refresh

Exchanges a refresh token for new tokens. The operation needs no access token.

Request fields:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `refresh_token` | string | required | The stored refresh token. |

The response is the tokens object from the previous section.

Errors:

| Code | When |
| --- | --- |
| `400` `invalid_request` | The body is malformed. |
| `403` `forbidden` | The backend no longer accepts the refresh token. The player has to log in again. |

```json refresh-request
{
  "refresh_token": "example-refresh-token"
}
```

### POST /auth/logout

Called when the player removes an account from the launcher. The backend invalidates the given refresh token. The launcher refreshes the tokens first, so it sends the current access token and the current refresh token. The launcher ignores a failure of this call, because the account is removed locally in any case.

The operation needs an access token.

Request fields:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `refresh_token` | string | required | The refresh token to invalidate. |

The response has no body: `204`.

Errors:

| Code | When |
| --- | --- |
| `400` `invalid_request` | The body is malformed. |
| `401` `unauthorized` | The access token is missing, invalid or expired. |

```json logout-request
{
  "refresh_token": "example-refresh-token"
}
```

## Account

### GET /account

Returns the account that the access token belongs to. The operation needs an access token and has no request body.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `uuid` | string | required | The player UUID, in the hyphenated form. |
| `username` | string | required | The player name. |
| `skin_url` | string | none | The absolute URL of the skin image. |

Errors:

| Code | When |
| --- | --- |
| `401` `unauthorized` | The access token is missing, invalid or expired. |

```json account
{
  "uuid": "8667ba71-b85a-4004-af54-457a9734eed7",
  "username": "Steve",
  "skin_url": "https://cdn.example.org/skins/steve.png"
}
```

## Profiles

### GET /profiles

Returns the profiles that the player can start. Each profile points, with `manifest_url`, to the signed ref of its manifest in storage, which is `profiles/<id>/current.json`, or `test/profiles/<id>/current.json` for a test profile. The operation needs an access token and has no request body.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `profiles` | array of objects | required | The profiles. |
| `profiles[].id` | string | required | The profile id. It is the directory name in the client repository. |
| `profiles[].name` | string | required | The display name. |
| `profiles[].description` | string | none | A short description. |
| `profiles[].version` | string | none | The Minecraft version of the profile, which the backend copies from `minecraft_version` of the profile manifest. Display text only; the launcher never parses it. |
| `profiles[].test` | boolean | `false` | `true` for a test profile, see [Test servers](#test-servers). |
| `profiles[].maintenance` | boolean | `false` | `true` when the server of the profile is under maintenance, see [Maintenance](#maintenance). |
| `profiles[].maintenance_message` | string | none | Text for the player, shown verbatim. Meaningful only with `maintenance`. |
| `profiles[].manifest_url` | string | required | The absolute URL of the signed ref of the profile manifest. For a test profile it may carry an access query, see [Test servers](#test-servers). |

The launcher trusts only keys compiled into it. It verifies the signed ref behind `manifest_url` and every BLAKE3 hash itself, so the list from the backend only says where to look.

Errors:

| Code | When |
| --- | --- |
| `401` `unauthorized` | The access token is missing, invalid or expired. |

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
      "manifest_url": "https://cdn.example.org/storage/test/profiles/dev/current.json?key=3f9a1c"
    },
    {
      "id": "event",
      "name": "Event server",
      "maintenance": true,
      "maintenance_message": "Back at 18:00",
      "manifest_url": "https://cdn.example.org/storage/profiles/event/current.json"
    }
  ]
}
```

### Test servers

A test profile is a profile with `test = true` in its `profile.toml`. Its ref is at `test/profiles/<id>/current.json`, which is not publicly readable (see [storage.md](storage.md#test-profiles)). The rules for a backend and a launcher:

- The backend lists a test profile only to the players who have the right to test. It decides who has the right, and the spec does not say how. The other players do not see the profile at all.
- The `manifest_url` of a test profile carries an access query, signed in a way that the storage understands: an S3 presigned URL, a CDN signed URL or an nginx `secure_link`. The URL is valid for at least 5 minutes. The storage checks only that signature.
- The launcher uses the URL as it is and never changes it. It sends no bearer token and no other credential to the storage.
- The launcher calls `GET /profiles` right before each manifest download, so that the URL is fresh, and takes the URL from that answer. It never shows the query and never writes it to a log.
- The objects stay public, as for any profile.

### Maintenance

A backend marks a profile whose server is under maintenance with `maintenance = true` in its `GET /profiles` entry, and may add `maintenance_message`. The rules for a backend and a launcher:

- The launcher marks the profile in the list and shows the message under the profile's name. It does not hide the profile and does not stop the player from starting it.
- `maintenance_message` is text for the player, shown verbatim. When it is absent or empty, the launcher shows its own line. Without `maintenance` the launcher ignores the message.
- Whether a player may still join is not part of the spec. The backend either refuses `POST /sessions` with `403` `forbidden`, or leaves joining to the game server. The launcher handles both as it handles any other answer.

## Game sessions

### Lifecycle, placeholders and lifetime

A game session is created when the game is launched, kept alive while the game process runs, and deleted when the game exits.

1. The launcher calls `POST /sessions` for the profile it launches, and gets a game token.
2. The launcher starts the game. The game token is available to the profile as the built-in placeholder `access_token`, and the game uses it to authenticate.
3. Every `extend_interval` seconds, while the game runs, the launcher calls `POST /sessions/{id}/extend`. A failed extend is logged, and the game keeps running.
4. When the game exits, the launcher calls `DELETE /sessions/{id}`, and the game token stops working.

If the launcher is killed, nobody deletes the session. The game token then lives until `expires_in` runs out, counted from the last create or extend. This is the reason that `extend_interval` is shorter than `expires_in`: a session survives a missed extend.

The `values` object of a created session carries extra placeholders for the profile. In the text of the profile, `${name}` is replaced with `values.name`. The built-in placeholders win over these when the names are equal. The names and the fields where placeholders are replaced are listed in [profile.md](profile.md), and the syntax is in [conventions.md](conventions.md). A backend that offers the Yggdrasil section passes the root URL of it as the value `auth_url`.

A session belongs to the account that created it. Another account cannot extend or delete it, and the backend answers `not_found` as if the session did not exist.

### POST /sessions

Called when the game is launched. The operation needs an access token.

Request fields:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `profile_id` | string | required | The id of the profile that is launched. |

Response fields:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `id` | string | required | The session id, used to extend and delete the session. |
| `game_token` | string | required | The per-launch token the game authenticates with. |
| `expires_in` | integer | required | Seconds until the session expires if it is not extended. |
| `extend_interval` | integer | required | Seconds between extend calls while the game runs. Shorter than `expires_in`. |
| `values` | object of strings | required | Extra profile placeholders. May be empty. |

Errors:

| Code | When |
| --- | --- |
| `400` `invalid_request` | The body is malformed. |
| `401` `unauthorized` | The access token is missing, invalid or expired. |
| `403` `forbidden` | The player may not start the profile. |
| `404` `not_found` | The profile does not exist. |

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
    "auth_url": "http://127.0.0.1:8080/yggdrasil"
  }
}
```

### POST /sessions/{id}/extend

Called every `extend_interval` seconds while the game runs. The session lives for another `expires_in` seconds. The operation needs an access token and has no request body. The path parameter `id` is the session id from `POST /sessions`.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `expires_in` | integer | required | Seconds until the session expires if it is not extended again. |

Errors:

| Code | When |
| --- | --- |
| `401` `unauthorized` | The access token is missing, invalid or expired. |
| `404` `not_found` | There is no such live session of this account. This includes an expired session. |

```json extended-session
{
  "expires_in": 120
}
```

### DELETE /sessions/{id}

Called when the game exits. The game token stops working. The operation needs an access token and has no request body. The path parameter `id` is the session id from `POST /sessions`. The response has no body: `204`.

Errors:

| Code | When |
| --- | --- |
| `401` `unauthorized` | The access token is missing, invalid or expired. |
| `404` `not_found` | There is no such live session of this account. This includes an expired session. |

## Yggdrasil section

The optional Yggdrasil section serves authlib-injector or a patched authlib. It is a separate set of endpoints under `/yggdrasil`, with its own error format and without the spec version header. The game authenticates there with its game token. It is described in [yggdrasil.md](yggdrasil.md).
