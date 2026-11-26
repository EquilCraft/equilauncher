# Client repository template

This repository holds the client files of one project and publishes them to the project's storage. Copy it, add your files and push: a workflow hashes every file, uploads what the storage is missing and signs one manifest per profile. The format is described in the [repository guide](equilauncher/docs/en/spec/repository.md) and the [profile guide](equilauncher/docs/en/spec/profile.md) of the submodule. Writing the repository, the keys and the CI are explained in [the publishing guide](equilauncher/docs/en/guides/publishing.md).

## Layout

```
publisher.toml           settings of the repository (contact lines)
classic/profile.toml     Minecraft 1.7.10 with Forge 10.13.4.1614
classic/client/          the client files of `classic`
latest/profile.toml      Minecraft 26.3, vanilla
latest/client/           the client files of `latest`
runtimes/java8-<os>-<arch>/    Java 8, one folder per platform
runtimes/java25-<os>-<arch>/   Java 25, one folder per platform
equilauncher/            git submodule: this launcher's repository
.github/workflows/       the workflow for GitHub
.gitea/workflows/        the workflow for Gitea
```

A folder of the root that holds a `profile.toml` is a profile, and its name is the profile id. The two profiles are examples: edit them, or delete one and copy the other for a new profile. The comments of each `profile.toml` say which files go under `client/` and where the runtimes go. Keep only the workflow folder of your host.

Big files (jars, runtimes) should be stored with Git LFS: the workflows check out with `lfs: true`.

## The submodule

The workflows build the publisher from the repository of the launcher, which is a git submodule at `equilauncher/`:

```sh
git submodule add <url of the equilauncher repository> equilauncher
git commit -m "Add the equilauncher submodule"
```

Pin the submodule to the release that your launcher is built from, so that the publisher and the launcher agree on the spec version. A release is the tag `vX.Y.Z`: `git -C equilauncher checkout v1.0.0`, then `git add equilauncher`. `CHANGELOG.md` of the launcher's repository lists the changes of each release, and every 1.x release speaks spec version 1. The release also has this template as `equilauncher-client-template-<version>.zip`, which can replace copying the folder.

## Secrets and variables

Set these in the settings of the repository (Actions secrets and variables).

| Name | Kind | Meaning |
| --- | --- | --- |
| `EQUIL_SIGNING_KEY` | secret | The Ed25519 secret key made by `equil-publisher keygen`. Its public key is compiled into the launcher. |
| `EQUIL_STORAGE` | variable | Where to publish: `s3://bucket[/prefix]` or a local directory. |
| `AWS_ACCESS_KEY_ID` | secret | The access key of the bucket. |
| `AWS_SECRET_ACCESS_KEY` | secret | The secret key of the bucket. |
| `AWS_ENDPOINT` | secret | The S3 endpoint, when the storage is not Amazon's. |
| `AWS_REGION` | secret | The region of the bucket. |
| `EQUIL_WEBHOOK` | secret | Optional. A URL that the publisher calls with a POST when everything is published. The workflow passes `--webhook` only when this secret is set. |

Never commit the signing key or the storage keys.

## Try it locally

Build the publisher once from the submodule, then publish to a local directory and serve it with the in-memory demo backend:

```sh
cargo install --path equilauncher/crates/equil-publisher
export EQUIL_SIGNING_KEY=<the secret key>
equil-publisher publish --repo . --storage ./storage
equil-publisher serve --memory --storage ./storage
```

`equil-publisher keygen <file>` makes a key pair; it writes the secret key to the file and prints the public key. The demo backend listens on `127.0.0.1:8080` and accepts any password. `./storage` is ignored by git.

## Test servers

A profile with `test = true` in its `profile.toml` is a test profile. The publisher keeps its reference under `test/`, so that the backend can show it to testers only. Remove the line to open the profile to everyone.

## The attach mechanism

The first JVM argument of both profiles is `-XX:+DisableAttachMechanism`. It stops other programs from attaching to the game process. It is the admin's choice: remove it from `jvm_args` when you need profilers or similar tools.
