use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use equil_publisher::keygen::{SIGNING_KEY_ENV, generate_key_file, load_signing_key};
use equil_publisher::publish::{
    ArtifactSpec, MojangUrls, PublishOptions, ReleaseOptions, publish, publish_release,
};
use equil_publisher::serve::{ExtraStep, ServeOptions, spawn};
use equil_publisher::storage::open_store;
use tracing_subscriber::EnvFilter;
use url::Url;

#[derive(Parser)]
#[command(version, about = "Publishes equilauncher client repositories")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generates an Ed25519 signing key and prints its public key.
    Keygen {
        /// Where to write the secret key; an existing file is never overwritten.
        secret_file: PathBuf,
    },
    /// Hashes a client repository and uploads what storage is missing.
    Publish {
        /// The client repository: one `<id>/profile.toml` per profile.
        #[arg(long)]
        repo: PathBuf,
        /// A local directory, or `s3://bucket[/prefix]`.
        #[arg(long)]
        storage: String,
        /// The secret key file; falls back to the EQUIL_SIGNING_KEY variable.
        #[arg(long)]
        key_file: Option<PathBuf>,
        /// Called with a POST once everything is published. Its failure makes
        /// the command fail, but the profiles are already switched.
        #[arg(long, value_name = "URL")]
        webhook: Option<String>,
        /// Test hook: replaces Mojang's version manifest URL.
        #[arg(long, hide = true, value_name = "URL")]
        mojang_version_manifest: Option<String>,
        /// Test hook: replaces the Mojang asset objects base URL.
        #[arg(long, hide = true, value_name = "URL")]
        mojang_resources: Option<String>,
    },
    /// Publishes a launcher release: uploads the artifacts and signs the
    /// release manifest at `launcher/current.json`.
    PublishLauncher {
        /// A local directory, or `s3://bucket[/prefix]`.
        #[arg(long)]
        storage: String,
        /// The secret key file; falls back to the EQUIL_SIGNING_KEY variable.
        #[arg(long)]
        key_file: Option<PathBuf>,
        /// The project's build number, assigned by its CI.
        #[arg(long, allow_negative_numbers = true)]
        build: i64,
        /// `<kind>:<os>:<arch>=<path>`; repeatable.
        #[arg(long = "artifact", value_name = "KIND:OS:ARCH=PATH")]
        artifacts: Vec<ArtifactSpec>,
    },
    /// Runs the in-memory demo backend over a published storage directory.
    ///
    /// It serves game sessions and a Yggdrasil section for authlib-injector,
    /// without textures or the certificates endpoint (no RSA support). A
    /// local Minecraft server must set `enforce-secure-profile=false`.
    Serve {
        /// Required: the demo backend accepts any password and keeps its
        /// state in memory.
        #[arg(long, required = true)]
        memory: bool,
        /// A storage directory made by `publish`.
        #[arg(long)]
        storage: PathBuf,
        #[arg(long, default_value = "127.0.0.1:8080")]
        bind: SocketAddr,
        /// One more login step after the username and password.
        #[arg(long, value_enum)]
        extra_step: Option<ExtraStep>,
        #[arg(long, default_value_t = 900, value_name = "SECONDS")]
        access_ttl_secs: u64,
        #[arg(long, default_value_t = 300, value_name = "SECONDS")]
        session_ttl_secs: u64,
        /// A username that sees test profiles and may play them; repeatable.
        #[arg(long = "tester", value_name = "USERNAME")]
        testers: Vec<String>,
        /// How long the key in a test profile's manifest URL works.
        #[arg(long, default_value_t = 300, value_name = "SECONDS")]
        ref_key_ttl_secs: u64,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    match cli.command {
        Command::Keygen { secret_file } => {
            let public_key = generate_key_file(&secret_file)?;
            println!("public key: {public_key}");
        }
        Command::Publish {
            repo,
            storage,
            key_file,
            webhook,
            mojang_version_manifest,
            mojang_resources,
        } => {
            let env_key = std::env::var(SIGNING_KEY_ENV).ok();
            let signing_key = load_signing_key(key_file.as_deref(), env_key.as_deref())?;
            let store = open_store(&storage)?;
            let defaults = MojangUrls::default();
            let options = PublishOptions {
                repo,
                signing_key,
                mojang: MojangUrls {
                    version_manifest: parse_url(
                        "--mojang-version-manifest",
                        mojang_version_manifest,
                    )?
                    .unwrap_or(defaults.version_manifest),
                    resources: parse_url("--mojang-resources", mojang_resources)?
                        .unwrap_or(defaults.resources),
                },
                // Not echoed on failure: the URL may carry a secret.
                webhook: parse_url("--webhook", webhook)?,
            };
            let report = publish(store, &options)
                .await
                .context("publishing failed")?;
            for profile in &report.profiles {
                let state = if profile.changed {
                    "published"
                } else {
                    "unchanged"
                };
                println!("{}: sequence {} ({state})", profile.id, profile.sequence);
            }
            println!("uploaded {}, skipped {}", report.uploaded, report.skipped);
        }
        Command::PublishLauncher {
            storage,
            key_file,
            build,
            artifacts,
        } => {
            let env_key = std::env::var(SIGNING_KEY_ENV).ok();
            let signing_key = load_signing_key(key_file.as_deref(), env_key.as_deref())?;
            let store = open_store(&storage)?;
            let options = ReleaseOptions {
                build,
                artifacts,
                signing_key,
            };
            let report = publish_release(store, &options)
                .await
                .context("publishing the release failed")?;
            let state = if report.changed {
                "published"
            } else {
                "unchanged"
            };
            println!(
                "release: build {}, sequence {} ({state})",
                report.build, report.sequence
            );
            println!("uploaded {}, skipped {}", report.uploaded, report.skipped);
        }
        Command::Serve {
            memory: _,
            storage,
            bind,
            extra_step,
            access_ttl_secs,
            session_ttl_secs,
            testers,
            ref_key_ttl_secs,
        } => {
            eprintln!("demo backend: accepts any password, not for production");
            let server = spawn(ServeOptions {
                storage_dir: storage,
                bind,
                extra_step,
                access_ttl: Duration::from_secs(access_ttl_secs),
                session_ttl: Duration::from_secs(session_ttl_secs),
                testers: testers.into_iter().collect(),
                ref_key_ttl: Duration::from_secs(ref_key_ttl_secs),
            })
            .await
            .context("cannot start the demo backend")?;
            println!("listening on {}", server.base_url);
            tokio::signal::ctrl_c()
                .await
                .context("cannot wait for Ctrl-C")?;
            server.shutdown().await;
        }
    }
    Ok(())
}

/// Parses an optional URL option. The value is not part of the error: it may
/// be a secret webhook address.
fn parse_url(option: &str, value: Option<String>) -> anyhow::Result<Option<Url>> {
    value
        .map(|text| Url::parse(&text))
        .transpose()
        .map_err(|e| anyhow::anyhow!("{option} is not a valid URL: {e}"))
}
