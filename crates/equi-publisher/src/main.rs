use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use clap::{Parser, Subcommand};
use equi_publisher::keygen::{SIGNING_KEY_ENV, generate_key_file, load_signing_key};
use equi_publisher::publish::{PublishOptions, publish};
use equi_publisher::storage::open_store;
use tracing_subscriber::EnvFilter;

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
        /// The secret key file; falls back to the EQUI_SIGNING_KEY variable.
        #[arg(long)]
        key_file: Option<PathBuf>,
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
        } => {
            let env_key = std::env::var(SIGNING_KEY_ENV).ok();
            let signing_key = load_signing_key(key_file.as_deref(), env_key.as_deref())?;
            let store = open_store(&storage)?;
            let options = PublishOptions { repo, signing_key };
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
    }
    Ok(())
}
