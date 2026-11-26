//! Measures the sync of a big client against a local `serve` on 127.0.0.1:
//! the cold download into an empty data directory and the warm full
//! verification of what it left.
//!
//! ```text
//! cargo run --release -p equil-core --example sync_bench -- \
//!     [--files 2000] [--file-kib 512] [--parallel 10]
//! ```
//!
//! It prints exactly three lines:
//!
//! ```text
//! files: <n>, bytes: <b>
//! cold sync: <s> s, <x> MiB/s
//! warm verify: <s> s, <x> MiB/s
//! ```
//!
//! `files` and `bytes` count the library files; the small Java runtime that
//! every sync needs is synced too but not counted. MiB/s is
//! `bytes / 2^20 / seconds`.

use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use clap::Parser;
use equil_core::data_dir::Layout;
use equil_core::download::{Downloader, Progress};
use equil_core::sync::{
    ModSelection, SyncOutcome, SyncRequest, VerifyMode, fetch_manifest, sync_profile,
};
use equil_format::paths::ProfileId;
use equil_format::platform::Platform;
use equil_format::sign::SecretKey;
use equil_publisher::publish::{PublishOptions, publish};
use equil_publisher::serve::{ServeOptions, spawn};
use equil_publisher::storage::open_store;
use tokio::sync::watch;

const PROFILE: &str = r#"
main_class = "net.minecraft.Main"
classpath = ["libraries/lib.jar"]
strict = ["libraries"]

[java]
dir = "runtimes/java17"
executable = "bin/java"
"#;

/// The signing key of the benchmark's publication; it protects nothing.
const KEY: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";

#[derive(Parser)]
struct Args {
    /// How many files `client/libraries/` holds.
    #[arg(long, default_value_t = 2000)]
    files: usize,
    /// The size of each file in KiB.
    #[arg(long, default_value_t = 512)]
    file_kib: usize,
    /// Parallel downloads.
    #[arg(long, default_value_t = 10)]
    parallel: usize,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    let platform = Platform::current().ok_or("this platform is not supported")?;
    let key = SecretKey::from_base64(KEY)?;

    let work = tempfile::tempdir()?;
    let repo = work.path().join("repo");
    write_repo(&repo, &args, platform)?;
    let storage = work.path().join("storage");
    fs::create_dir(&storage)?;
    let store = open_store(storage.to_str().ok_or("the temp path is not UTF-8")?)?;
    publish(store, &PublishOptions::new(repo, key.clone())).await?;

    let server = spawn(ServeOptions {
        storage_dir: storage,
        bind: "127.0.0.1:0".parse()?,
        extra_step: None,
        access_ttl: Duration::from_secs(900),
        session_ttl: Duration::from_secs(300),
        testers: Default::default(),
        ref_key_ttl: Duration::from_secs(300),
    })
    .await?;

    let layout = Layout::new(work.path().join("data"));
    let storage_url = server.base_url.join("storage/")?;
    let manifest_url = storage_url.join("profiles/main/current.json")?;
    let dl = Downloader::new(vec![storage_url], args.parallel)?;
    let id: ProfileId = "main".parse()?;
    let (manifest, _) =
        fetch_manifest(&dl, &manifest_url, &id, &[key.public_key()], &layout).await?;
    let selection = ModSelection::defaults(&manifest);
    let (tx, _rx) = watch::channel(Progress::default());
    let run = |mode| {
        let request = SyncRequest {
            manifest: &manifest,
            platform,
            selection: &selection,
            mode,
            keep: &[],
        };
        let (dl, layout, tx) = (&dl, &layout, &tx);
        async move {
            let started = Instant::now();
            let outcome = sync_profile(dl, layout, &request, tx).await?;
            Ok::<_, Box<dyn Error>>((started.elapsed(), outcome))
        }
    };

    let bytes = args.files * args.file_kib * 1024;
    println!("files: {}, bytes: {bytes}", args.files);
    let (cold, outcome) = run(VerifyMode::Full).await?;
    expect_downloads(&outcome, true)?;
    drop(outcome);
    println!("{}", result_line("cold sync", bytes, cold));
    let (warm, outcome) = run(VerifyMode::Full).await?;
    expect_downloads(&outcome, false)?;
    println!("{}", result_line("warm verify", bytes, warm));
    Ok(())
}

/// A cold sync must download files and a warm one none; otherwise the numbers
/// would measure something else.
fn expect_downloads(outcome: &SyncOutcome, any: bool) -> Result<(), Box<dyn Error>> {
    let downloaded = outcome.report.downloaded;
    if (downloaded > 0) == any {
        Ok(())
    } else {
        Err(format!("unexpected sync: {downloaded} files downloaded").into())
    }
}

/// `<label>: <s> s, <x> MiB/s`
fn result_line(label: &str, bytes: usize, elapsed: Duration) -> String {
    let seconds = elapsed.as_secs_f64();
    let mib_per_s = bytes as f64 / f64::from(1_u32 << 20) / seconds;
    format!("{label}: {seconds:.3} s, {mib_per_s:.1} MiB/s")
}

/// One profile `main` with `args.files` strict library files of distinct
/// content, plus the Java runtime of `platform`.
fn write_repo(repo: &Path, args: &Args, platform: Platform) -> Result<(), Box<dyn Error>> {
    let main = repo.join("main");
    fs::create_dir_all(&main)?;
    fs::write(main.join("profile.toml"), PROFILE)?;
    let libraries = main.join("client/libraries");
    for index in 0..args.files {
        let dir = libraries.join(format!("d{}", index % 100));
        fs::create_dir_all(&dir)?;
        fs::write(
            dir.join(format!("f{index}.bin")),
            content(index, args.file_kib * 1024),
        )?;
    }
    let runtime = repo.join(format!("runtimes/java17-{platform}"));
    fs::create_dir_all(runtime.join("bin"))?;
    fs::create_dir_all(runtime.join("lib"))?;
    let java = runtime.join("bin/java");
    fs::write(&java, b"#!/bin/sh\n")?;
    fs::write(runtime.join("lib/modules"), b"java modules")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&java, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// `len` bytes of xorshift noise seeded by `seed`: every file hashes
/// differently and none compresses.
fn content(seed: usize, len: usize) -> Vec<u8> {
    let mut state = (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(len);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_line_gives_seconds_and_mib_per_second() {
        assert_eq!(
            result_line("cold sync", 10 << 20, Duration::from_secs(2)),
            "cold sync: 2.000 s, 5.0 MiB/s"
        );
    }

    #[test]
    fn contents_differ_by_seed_and_have_the_asked_length() {
        assert_eq!(content(1, 1000).len(), 1000);
        assert_ne!(content(1, 64), content(2, 64));
    }
}
