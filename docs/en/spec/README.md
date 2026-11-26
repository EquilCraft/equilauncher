# Specification

This is the index of the specification that a project backend, a client repository and the publisher follow. It covers spec version 1 and format version 1, frozen for every 1.x release (see [Versions](conventions.md#versions)). The HTTP API is defined by [openapi.yaml](../../openapi.yaml), which is the single machine-readable source of truth for it. The pages below explain the API in prose and define every other format. A launcher and a backend must speak exactly the same spec version: there is no negotiation.

Russian version: [Спецификация](../../ru/spec/README.md).

The guides and the rest of the documentation are indexed in [the documentation index](../README.md).

## Pages

| Page | Summary |
| --- | --- |
| [conventions.md](conventions.md) | Versions, JSON, hashes, keys, signatures, paths, platforms, placeholders and contact lines. |
| [repository.md](repository.md) | The client repository: the directory tree that an admin writes and the publisher reads. |
| [profile.md](profile.md) | The `profile.toml` file: every key, the editions, the sections and the placeholders. |
| [storage.md](storage.md) | The layout of the static storage, the signed ref, the publishing order, the webhook and how a launcher reads. |
| [manifest.md](manifest.md) | The profile manifest: launch description, files, Java runtime, mod groups and assets. |
| [release.md](release.md) | The release manifest that describes one build of the launcher and the prestarter. |
| [api.md](api.md) | The launcher API that a backend implements: handshake, login, tokens, account, profiles and sessions. |
| [yggdrasil.md](yggdrasil.md) | The optional Yggdrasil section of the backend API for authlib-injector. |
