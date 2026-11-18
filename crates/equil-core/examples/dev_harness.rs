//! A command-line harness that plays one profile through `equil-core`.
//!
//! This is the manual real-client check of the core: publish a client repo
//! with `equil-publisher publish`, start `equil-publisher serve --memory` over
//! its storage, then run the harness against that backend:
//!
//! ```text
//! cargo run -p equil-core --example dev_harness -- \
//!     --backend http://127.0.0.1:8080/ --data /tmp/equil-data \
//!     --public-key <base64 key of the publisher> --profile main \
//!     --username Steve --password secret
//! ```
//!
//! Password fields of the login form get `--password`, other form fields get
//! `--username`. Steps that are not forms (an image or an external page) are
//! shown and answered on stdin. The game's output is printed.

use std::collections::BTreeMap;
use std::error::Error;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use equil_api::client::ApiClient;
use equil_api::wire::{FieldKind, Step, StepKind};
use equil_core::accounts::{Accounts, FileStore, LoginProgress};
use equil_core::config::CoreConfig;
use equil_core::data_dir::Layout;
use equil_core::download::Progress;
use equil_core::game::{GameOutputLine, OutputStream};
use equil_core::instance::{Instance, PlayEvents, PlayRequest};
use equil_format::platform::Platform;
use equil_format::sign::PublicKey;
use tokio::sync::{mpsc, watch};
use url::Url;

#[derive(Parser)]
struct Args {
    /// The backend's root URL.
    #[arg(long)]
    backend: Url,
    /// The player data directory.
    #[arg(long)]
    data: PathBuf,
    /// The publisher's Ed25519 public key, base64.
    #[arg(long)]
    public_key: String,
    /// The id of the profile to play.
    #[arg(long)]
    profile: String,
    #[arg(long)]
    username: String,
    #[arg(long)]
    password: String,
    #[arg(long, default_value_t = 2048)]
    max_memory_mib: u32,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    let key: PublicKey = args.public_key.parse()?;
    let api = ApiClient::new(args.backend.clone())?;
    let meta = api.meta().await?;
    let config = CoreConfig::new(meta.project.name, args.backend.clone(), vec![key]);
    std::fs::create_dir_all(&args.data)?;

    let secrets = Arc::new(FileStore::new(args.data.join("secrets.json")));
    let accounts = Accounts::new(api.clone(), args.data.clone(), secrets, config.max_accounts);
    let account = log_in(&accounts, &args).await?;
    println!("logged in as {}", account.info().username);

    let token = account.access_token().await?;
    let profiles = api.profiles(&token).await?;
    let Some(profile) = profiles.iter().find(|p| p.id == args.profile) else {
        let known: Vec<_> = profiles.iter().map(|p| p.id.as_str()).collect();
        return Err(format!("no profile {:?}; the backend has {known:?}", args.profile).into());
    };

    let platform = Platform::current().ok_or("this platform is not supported")?;
    let instance = Instance::open(config, Layout::new(&args.data), platform)?;

    let (progress_tx, progress_rx) = watch::channel(Progress::default());
    let (output_tx, output_rx) = mpsc::channel(256);
    let progress = tokio::spawn(print_progress(progress_rx));
    let output = tokio::spawn(print_output(output_rx));

    let request = PlayRequest {
        profile: profile.clone(),
        selection: None,
        max_memory_mib: args.max_memory_mib,
    };
    let events = PlayEvents {
        progress: progress_tx,
        output: Some(output_tx),
    };
    let outcome = instance.play(&account, request, events).await?;
    // Both senders are gone now, so the printers finish.
    progress.await?;
    output.await?;

    println!(
        "synced: {} hashed, {} downloaded, {} deleted",
        outcome.sync.hashed, outcome.sync.downloaded, outcome.sync.deleted
    );
    println!(
        "game exited with {:?}, tampered: {:?}, session ok: {}",
        outcome.exit.code, outcome.exit.tampered, outcome.exit.session_ok
    );
    Ok(())
}

async fn log_in(
    accounts: &Accounts,
    args: &Args,
) -> Result<equil_core::accounts::ActiveAccount, Box<dyn Error>> {
    let mut flow = accounts.begin_login();
    let mut progress = flow.start().await?;
    loop {
        match progress {
            LoginProgress::Done(account) => return Ok(account),
            LoginProgress::Step(step) => {
                let values = answer(&step, args)?;
                progress = flow.submit(values).await?;
            }
        }
    }
}

/// Fills a form from the command line; any other step goes to stdin.
fn answer(step: &Step, args: &Args) -> Result<BTreeMap<String, String>, Box<dyn Error>> {
    let mut values = BTreeMap::new();
    if step.kind == StepKind::Form {
        for field in &step.fields {
            let value = if field.kind == FieldKind::Password {
                &args.password
            } else {
                &args.username
            };
            values.insert(field.id.clone(), value.clone());
        }
        return Ok(values);
    }
    if let Some(title) = &step.title {
        println!("{title}");
    }
    if let Some(message) = &step.message {
        println!("{message}");
    }
    if let Some(url) = &step.url {
        println!("open {url}");
    }
    if let Some(image) = &step.image {
        println!(
            "(an image of type {} is part of this step; this harness does not show it)",
            image.media_type
        );
    }
    if step.fields.is_empty() {
        prompt("press Enter when done")?;
    }
    for field in &step.fields {
        values.insert(field.id.clone(), prompt(&field.label)?);
    }
    Ok(values)
}

fn prompt(label: &str) -> io::Result<String> {
    print!("{label}: ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

async fn print_progress(mut rx: watch::Receiver<Progress>) {
    while rx.changed().await.is_ok() {
        let p = *rx.borrow_and_update();
        println!(
            "downloading: {} / {} bytes ({} B/s)",
            p.done_bytes, p.total_bytes, p.bytes_per_sec
        );
    }
}

async fn print_output(mut rx: mpsc::Receiver<GameOutputLine>) {
    while let Some(GameOutputLine { stream, line }) = rx.recv().await {
        match stream {
            OutputStream::Stdout => println!("{line}"),
            OutputStream::Stderr => eprintln!("{line}"),
        }
    }
}
