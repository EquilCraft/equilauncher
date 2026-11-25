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
//! `--username`. Steps that are not forms (an external page) are
//! shown and answered on stdin. The game's output is printed, and so is every
//! phase of Play; Ctrl-C cancels Play until the game starts.

use std::collections::BTreeMap;
use std::error::Error;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use equil_api::client::ApiClient;
use equil_api::wire::{FieldKind, Step, StepKind};
use equil_core::accounts::{Accounts, FileStore, LoginProgress};
use equil_core::cancel::CancelToken;
use equil_core::config::CoreConfig;
use equil_core::data_dir::Layout;
use equil_core::download::Progress;
use equil_core::game::{GameOutputLine, OutputStream};
use equil_core::game_log::GameLog;
use equil_core::instance::{Instance, PlayEvents, PlayPhase, PlayRequest};
use equil_format::platform::Platform;
use equil_format::sign::PublicKey;
use tokio::sync::{oneshot, watch};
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
    let log = GameLog::new();
    let progress = tokio::spawn(print_progress(progress_rx));
    let (phase_tx, phase_rx) = watch::channel(PlayPhase::default());
    let phases = tokio::spawn(print_phases(phase_rx));
    let cancel = CancelToken::new();
    let interrupt = tokio::spawn({
        let cancel = cancel.clone();
        async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                println!("cancelling");
                cancel.cancel();
            }
        }
    });
    let (stop_tx, stop_rx) = oneshot::channel();
    let output = tokio::spawn(print_output(log.clone(), stop_rx));

    let request = PlayRequest {
        profile_id: profile.id.clone(),
        mods: BTreeMap::new(),
        max_memory_mib: args.max_memory_mib,
    };
    let events = PlayEvents {
        progress: progress_tx,
        phase: phase_tx,
        cancel,
        log: Some(log.clone()),
        stop: CancelToken::new(),
        alt_warnings: None,
    };
    let played = instance.play(&account, request, events).await;
    interrupt.abort();
    // The senders are gone now, so their printers finish.
    progress.await?;
    phases.await?;
    let outcome = played?;
    // Stop the live printer and print whatever it has not shown yet.
    let _ = stop_tx.send(());
    let seen = output.await?;
    print_lines(&log.since(seen).0);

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

async fn print_phases(mut rx: watch::Receiver<PlayPhase>) {
    println!("phase: {:?}", *rx.borrow_and_update());
    while rx.changed().await.is_ok() {
        println!("phase: {:?}", *rx.borrow_and_update());
    }
}

/// Prints the game's lines as they arrive; returns how many it has shown.
async fn print_output(log: GameLog, mut stop: oneshot::Receiver<()>) -> u64 {
    let mut total = log.subscribe();
    let mut seen = 0;
    loop {
        let (lines, pushed) = log.since(seen);
        print_lines(&lines);
        seen = pushed;
        tokio::select! {
            changed = total.changed() => {
                if changed.is_err() {
                    return seen;
                }
            }
            _ = &mut stop => return seen,
        }
    }
}

fn print_lines(lines: &[GameOutputLine]) {
    for GameOutputLine { stream, line } in lines {
        match stream {
            OutputStream::Stdout => println!("{line}"),
            OutputStream::Stderr => eprintln!("{line}"),
            OutputStream::Event(event) => println!("[{event:?}]"),
        }
    }
}
