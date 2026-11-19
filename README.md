# equilauncher

A light, reliable Minecraft launcher for server projects, a replacement for
GravitLauncher. It is built per project in Rust with GPUI; each project's own
backend implements our HTTP+JSON spec, and game files are served from static
storage and verified through signed manifests and BLAKE3 hashes.

## Status

Pre-alpha, see [ROADMAP.md](ROADMAP.md). Specification: [English](docs/en/spec/README.md), [Russian](docs/ru/spec/README.md).

## Layout

```
crates/equil-format     profile, manifests, storage layout, hashing, signatures, placeholders
crates/equil-api        launcher API + Yggdrasil wire types, HTTP client
crates/equil-core       headless: accounts, sync, verify, launch, sessions, alts
crates/equil-ui         GPUI views
crates/equilauncher    public lib + plugin API, demo bin
crates/equil-publisher  publish, publish-launcher, keygen, serve --memory
prestarter/            separate workspace
docs/openapi.yaml, docs/en/, docs/ru/   spec + third-party guides, mirrored
templates/             launcher and client repo templates
```

## Checks

Run in the repository root and in `prestarter/`:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # prestarter/: no --workspace
cargo test --workspace                                  # prestarter/: no --workspace
```

## License

GPL-3.0, see [LICENSE](LICENSE).
