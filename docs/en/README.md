# Documentation

This is the documentation of equilauncher, a launcher for server projects. It has two kinds of pages. The guides explain how to do a job and why, and they link the spec for every definition. The spec defines the HTTP API and every file format, and it is the reference.

Russian version: [Документация](../ru/README.md).

## Who reads what

| You are | Read |
| --- | --- |
| An admin or a developer who writes the project backend. | [The backend guide](guides/backend.md), then the [launcher API](spec/api.md). |
| An admin who keeps the client files and publishes them. | [The publishing guide](guides/publishing.md), then the [repository](spec/repository.md) and [profile](spec/profile.md) pages. |
| An admin or a developer who builds the branded launcher. | [The launcher guide](guides/launcher.md). |
| A developer who extends the launcher. | [The plugins guide](guides/plugins.md). |
| A developer who writes a third-party backend or tool. | [The spec](spec/README.md). |

## The order for a new project

1. [Backend](guides/backend.md): write the server that logs players in and tells the launcher where the storage is.
2. [Publishing](guides/publishing.md): write the client repository, sign it and publish it to the storage.
3. [Launcher](guides/launcher.md): build the branded launcher from the template and release it.
4. [Plugins](guides/plugins.md): add your own behaviour to the launcher, if you need it.

## Pages

| Page | Summary |
| --- | --- |
| [guides/backend.md](guides/backend.md) | The backend: the calls in order, login and tokens, profiles, test servers with signed URLs, game sessions and how to try a backend. |
| [guides/publishing.md](guides/publishing.md) | The client repository, keys, the `publish` command, storage targets, caching, CI and the webhook. |
| [guides/launcher.md](guides/launcher.md) | The launcher template: `launcher.toml`, branding, builds and releases, and what happens on a player's machine. |
| [guides/plugins.md](guides/plugins.md) | Writing a plugin: the hooks, the servers and screens, the launch, the example plugin and testing. |
| [spec/README.md](spec/README.md) | The specification: the index of the API and the formats. |
| [compatibility.md](compatibility.md) | The Minecraft compatibility matrix and how to run each entry with the dev harness. |
