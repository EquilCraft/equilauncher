# Yggdrasil section

This page defines the optional Yggdrasil section of the backend API. The paths and status codes of the section are also in [openapi.yaml](../../openapi.yaml), under `/yggdrasil`, which is the machine-readable source of truth. The launcher API itself is described in [api.md](api.md), and the primitives used here (JSON, versions) are in [conventions.md](conventions.md).

## When it is needed

A backend implements this section only when the project's game clients or servers use authlib-injector or a patched authlib. These tools talk to a Yggdrasil-compatible API, and this section is that API. A project that does not use them leaves the section out: the launcher never calls it, and the rest of the spec does not depend on it.

The launcher does not use the section either. It only hands the base URL to the game: the backend returns the URL of the section root in the `values` of a game session, for example under the key `auth_url`, and the profile passes it to the game through a placeholder. The game then calls the section directly.

## Base path and JSON

- The base path is `/yggdrasil`. Every path below is relative to the API root of the backend.
- The section root answers both `/yggdrasil` and `/yggdrasil/`, because authlib-injector may add a trailing slash.
- Requests and responses are JSON. Unlike the launcher API, the keys are written in `camelCase`, as the Yggdrasil protocol defines them.
- The section does not use the `Equil-Spec-Version` header of the launcher API. The only endpoint with authentication is the certificates endpoint, which takes a game token as a bearer token.
- A reader ignores keys it does not know, as everywhere in the spec.

## UUIDs

A player is identified by a UUID. In this section a UUID is always written without dashes, as 32 lowercase hex characters, for example `8667ba71b85a4004af54457a9734eed7`. This applies to the `selectedProfile` field, to the `id` field of profiles and to the `{uuid}` path parameter.

## Errors

A failure of this section does not use the error object of the launcher API. It uses the Yggdrasil error format, with a plain error class and a message:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `error` | string | required | The error class. |
| `errorMessage` | string | required | Human-readable text. |

```json ygg-error
{
  "error": "ForbiddenOperationException",
  "errorMessage": "Invalid token."
}
```

The error classes a backend uses:

| Class | Status | Meaning |
| --- | --- | --- |
| `ForbiddenOperationException` | `401` or `403` | The token is not valid, or it does not belong to the player. |
| `IllegalArgumentException` | `400` | The request is malformed: a body that is not valid, a missing parameter or a UUID that is not valid. |

A `500` answer, and a `404` answer of the section root, use the same body format. A status that is a normal answer is not an error: `204` means that there is nothing to return.

## The game token on join

A game session of the launcher API carries a game token (`game_token`). The game receives it and sends it back to this section as `accessToken` in the join request. The backend finds the game session by that token and checks that `selectedProfile` is the UUID of the account that owns the session. A token that belongs to no live game session, or to another player, is rejected with `403` and the class `ForbiddenOperationException`.

The certificates endpoint takes the same game token in the header `Authorization: Bearer <game token>`.

## Endpoints

| Method | Path | Purpose |
| --- | --- | --- |
| `GET` | `/yggdrasil` | The API metadata. |
| `POST` | `/yggdrasil/sessionserver/session/minecraft/join` | A client announces a join. |
| `GET` | `/yggdrasil/sessionserver/session/minecraft/hasJoined` | A game server checks a join. |
| `GET` | `/yggdrasil/sessionserver/session/minecraft/profile/{uuid}` | A profile by UUID. |
| `POST` | `/yggdrasil/api/profiles/minecraft` | Profiles by usernames. |
| `POST` | `/yggdrasil/minecraftservices/player/certificates` | A player key pair certificate. |

### Metadata

`GET /yggdrasil`. The metadata document that authlib-injector reads from the API root. It has no request body and no authentication.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `meta` | object | required | Server information. |
| `meta.serverName` | string | required | The server name. |
| `meta.implementationName` | string | required | The backend implementation. |
| `meta.implementationVersion` | string | required | The backend implementation version. |
| `skinDomains` | array of strings | required | Domains from which skin and cape textures may be loaded. |
| `signaturePublickey` | string | none | The PEM public key that verifies the signed profile properties. A backend that does not sign them leaves the key out. |

The launcher's own reader does not use `signaturePublickey`; the key is for authlib-injector.

| Status | Meaning |
| --- | --- |
| `200` | The metadata document. |
| `404`, `500` | A failure, in the Yggdrasil error format. |

```json ygg-metadata
{
  "meta": {
    "serverName": "Example",
    "implementationName": "equilauncher demo backend",
    "implementationVersion": "1"
  },
  "skinDomains": [
    "cdn.example.org"
  ]
}
```

### Join

`POST /yggdrasil/sessionserver/session/minecraft/join`. The game client calls it when it connects to a game server. The backend remembers the `serverId` for this player, so that `hasJoined` can confirm it. There is no other authentication than the game token in the body.

Request body:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `accessToken` | string | required | The game token of the game session. |
| `selectedProfile` | string | required | The UUID of the player, without dashes. |
| `serverId` | string | required | The server id hash that the client computed. |

| Status | Meaning |
| --- | --- |
| `204` | The join was recorded. The body is empty. |
| `400` | The body is not valid. |
| `403` | The token is not valid or does not belong to the profile. |
| `500` | A failure of the backend. |

```json ygg-join
{
  "accessToken": "g-9a7e",
  "selectedProfile": "8667ba71b85a4004af54457a9734eed7",
  "serverId": "3a5f0c5e1d"
}
```

### Has joined

`GET /yggdrasil/sessionserver/session/minecraft/hasJoined`. The game server calls it to check that a player joined. It answers `200` with the profile of the player if the player announced a join with the same `serverId`, and `204` otherwise.

Query parameters:

| Parameter | Type | Default | Meaning |
| --- | --- | --- | --- |
| `username` | string | required | The username of the player. |
| `serverId` | string | required | The server id that the client sent to `join`. |
| `ip` | string | none | The IP address of the client, when the game server checks it. |

| Status | Meaning |
| --- | --- |
| `200` | The player joined. The body is a profile, as in the next section. |
| `204` | The player did not join. The body is empty. |
| `400` | A required parameter is missing. |
| `500` | A failure of the backend. |

The profile in the `200` answer includes the textures property, when the backend has textures.

```json ygg-profile
{
  "id": "8667ba71b85a4004af54457a9734eed7",
  "name": "Steve",
  "properties": [
    {
      "name": "textures",
      "value": "eyJ0ZXh0dXJlcyI6e319",
      "signature": "c2lnbmF0dXJl"
    }
  ]
}
```

### Profile by UUID

`GET /yggdrasil/sessionserver/session/minecraft/profile/{uuid}`. It returns the profile of a player, with textures.

Path and query parameters:

| Parameter | Type | Default | Meaning |
| --- | --- | --- | --- |
| `uuid` | string | required | The UUID of the player, without dashes. |
| `unsigned` | boolean | `true` | When `false`, the textures property is signed. When it is omitted or `true`, it is not. |

The profile object:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `id` | string | required | The UUID, without dashes. |
| `name` | string | required | The player name. |
| `properties` | array of objects | empty | The profile properties, usually `textures`. |
| `properties[].name` | string | required | The property name. |
| `properties[].value` | string | required | The property value, base64. |
| `properties[].signature` | string | none | The signature of the value, base64. It is present only when the property is signed. |

A backend always writes `properties`, as `[]` when the player has no properties, because the Yggdrasil protocol always has the key. This is an exception to the rule in [conventions.md](conventions.md#json). A reader treats a missing key as empty.

| Status | Meaning |
| --- | --- |
| `200` | The profile. |
| `204` | There is no such player. The body is empty. |
| `400` | The UUID is not valid. |
| `500` | A failure of the backend. |

```json ygg-profile
{
  "id": "8667ba71b85a4004af54457a9734eed7",
  "name": "Steve",
  "properties": [
    {
      "name": "textures",
      "value": "eyJ0ZXh0dXJlcyI6e319"
    }
  ]
}
```

### Profiles by names

`POST /yggdrasil/api/profiles/minecraft`. It takes a list of usernames and returns the profiles that exist. Names that have no profile are left out, so the answer can be shorter than the request, or empty.

The request body is a JSON array of strings:

```json
[
  "Steve",
  "Alex"
]
```

The answer is a JSON array of profile references. A profile reference is a profile without properties:

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `id` | string | required | The UUID, without dashes. |
| `name` | string | required | The player name. |

| Status | Meaning |
| --- | --- |
| `200` | The matching profile references. |
| `400` | The body is not an array of strings. |
| `500` | A failure of the backend. |

```json ygg-profile-refs
[
  {
    "id": "8667ba71b85a4004af54457a9734eed7",
    "name": "Steve"
  },
  {
    "id": "ec561538f3fd461daff5086b22154bce",
    "name": "Alex"
  }
]
```

### Player certificates

`POST /yggdrasil/minecraftservices/player/certificates`. Game versions 1.19 and later call it for chat signing. The game authenticates with its game token as a bearer token, in the header `Authorization: Bearer <game token>`. There is no request body.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `keyPair` | object | required | The chat key pair of the player. |
| `keyPair.privateKey` | string | required | The PEM private key. |
| `keyPair.publicKey` | string | required | The PEM public key. |
| `publicKeySignature` | string | required | The signature of the public key, base64. |
| `publicKeySignatureV2` | string | required | The signature of the public key for 1.19.1 and later, base64. |
| `expiresAt` | string | required | When the key pair expires, a date and time in RFC 3339 form. |
| `refreshedAfter` | string | required | When the client should ask for a new key pair, a date and time in RFC 3339 form. |

| Status | Meaning |
| --- | --- |
| `200` | The certificate. |
| `401` | The game token is missing or not valid. |
| `500` | A failure of the backend. |

The example has no tag, because the launcher has no wire type for this answer. Its keys are fake placeholders.

```json
{
  "keyPair": {
    "privateKey": "-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END RSA PRIVATE KEY-----\n",
    "publicKey": "-----BEGIN RSA PUBLIC KEY-----\nAAAA\n-----END RSA PUBLIC KEY-----\n"
  },
  "publicKeySignature": "c2lnbmF0dXJl",
  "publicKeySignatureV2": "c2lnbmF0dXJlMg==",
  "expiresAt": "2030-01-01T00:00:00Z",
  "refreshedAfter": "2029-12-31T00:00:00Z"
}
```
