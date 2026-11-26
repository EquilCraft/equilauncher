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
//!
//! With `--ready <TEXT>` the harness tells when a game has started: the first
//! output line (stdout or stderr) that contains the text means the game is
//! ready, for example `Sound engine started` for the main menu. The harness
//! then stops the game and exits with 0. It exits with 2 when the game ends
//! first, with 3 when `--ready-timeout-secs` (counted from the start of Play)
//! pass first, and with 1 on any error.

use std::collections::BTreeMap;
use std::error::Error;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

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
use tokio::time::Instant;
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
    /// Text of a game output line that means the game is ready; the harness
    /// then stops the game.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    ready: Option<String>,
    /// How long to wait for the ready line, from the start of Play.
    #[arg(long, default_value_t = 600)]
    ready_timeout_secs: u64,
}

/// How a `--ready` watch ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Ready,
    /// The game ended before the ready line.
    Exited,
    TimedOut,
}

/// Decides whether the watch is over. `new_lines` are the lines that arrived
/// since the last call, `game_ended` is read before they are taken, so a game
/// that ended has all its lines here. A matching line wins over the end of the
/// game, which wins over the timeout.
fn decide(
    ready: &str,
    new_lines: &[GameOutputLine],
    game_ended: bool,
    elapsed: Duration,
    timeout: Duration,
) -> Option<Verdict> {
    let matches = new_lines.iter().any(|l| {
        matches!(l.stream, OutputStream::Stdout | OutputStream::Stderr) && l.line.contains(ready)
    });
    if matches {
        Some(Verdict::Ready)
    } else if game_ended {
        Some(Verdict::Exited)
    } else if elapsed >= timeout {
        Some(Verdict::TimedOut)
    } else {
        None
    }
}

/// The line that reports a verdict, and the exit code that goes with it.
fn report(verdict: Verdict, elapsed: Duration, timeout_secs: u64) -> (String, u8) {
    match verdict {
        Verdict::Ready => (format!("ready after {:.1} s", elapsed.as_secs_f64()), 0),
        Verdict::Exited => ("not ready: the game exited".to_owned(), 2),
        Verdict::TimedOut => (format!("not ready: timed out after {timeout_secs} s"), 3),
    }
}

/// Watches the game's output until [`decide`] ends the watch. A ready line or
/// a timeout stops the game (and Play, if the game has not started yet).
async fn watch_ready(
    log: GameLog,
    ready: &str,
    timeout: Duration,
    started: Instant,
    mut ended: watch::Receiver<bool>,
    stops: [CancelToken; 2],
) -> (Verdict, Duration) {
    let mut total = log.subscribe();
    let mut seen = 0;
    loop {
        // Read before the lines: the game's last lines are pushed before it ends.
        let game_ended = *ended.borrow_and_update();
        let (lines, pushed) = log.since(seen);
        seen = pushed;
        let elapsed = started.elapsed();
        if let Some(verdict) = decide(ready, &lines, game_ended, elapsed, timeout) {
            if verdict != Verdict::Exited {
                for token in &stops {
                    token.cancel();
                }
            }
            return (verdict, elapsed);
        }
        tokio::select! {
            // Either sender lives as long as this loop, or the game is over.
            _ = total.changed() => {}
            _ = ended.changed() => {}
            () = tokio::time::sleep_until(started + timeout) => {}
        }
    }
}

#[tokio::main]
async fn main() -> Result<ExitCode, Box<dyn Error>> {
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
    let stop = CancelToken::new();
    let events = PlayEvents {
        progress: progress_tx,
        phase: phase_tx,
        cancel: cancel.clone(),
        log: Some(log.clone()),
        stop: stop.clone(),
        alt_warnings: None,
    };
    let started = Instant::now();
    let (ended_tx, ended_rx) = watch::channel(false);
    let play = async {
        let played = instance.play(&account, request, events).await;
        ended_tx.send_replace(true);
        played
    };
    let timeout = Duration::from_secs(args.ready_timeout_secs);
    let watch = async {
        match &args.ready {
            Some(text) => {
                let stops = [stop, cancel];
                Some(watch_ready(log.clone(), text, timeout, started, ended_rx, stops).await)
            }
            None => None,
        }
    };
    let (played, verdict) = tokio::join!(play, watch);
    interrupt.abort();
    // The senders are gone now, so their printers finish.
    progress.await?;
    phases.await?;
    // A timeout may cancel Play before the game starts: that is still a timeout.
    if let (Err(e), Some((Verdict::TimedOut, _))) = (&played, &verdict) {
        eprintln!("{e}");
        let _ = stop_tx.send(());
        output.await?;
        return Ok(finish(Verdict::TimedOut, timeout, &args));
    }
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
    Ok(match verdict {
        Some((verdict, elapsed)) => finish(verdict, elapsed, &args),
        None => ExitCode::SUCCESS,
    })
}

/// Prints the verdict and gives the exit code.
fn finish(verdict: Verdict, elapsed: Duration, args: &Args) -> ExitCode {
    let (line, code) = report(verdict, elapsed, args.ready_timeout_secs);
    println!("{line}");
    ExitCode::from(code)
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

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(10);
    const SOON: Duration = Duration::from_secs(1);

    fn line(stream: OutputStream, text: &str) -> GameOutputLine {
        GameOutputLine {
            stream,
            line: text.to_owned(),
        }
    }

    #[test]
    fn nothing_matches_yet() {
        let lines = [line(OutputStream::Stdout, "Loading")];
        assert_eq!(decide("Sound", &lines, false, SOON, LIMIT), None);
        assert_eq!(decide("Sound", &[], false, SOON, LIMIT), None);
    }

    #[test]
    fn a_substring_of_stdout_or_stderr_is_ready() {
        let out = [line(OutputStream::Stdout, "[Client] Sound engine started")];
        let err = [line(OutputStream::Stderr, "Sound engine started!")];
        for lines in [&out, &err] {
            assert_eq!(
                decide("Sound engine started", lines, false, SOON, LIMIT),
                Some(Verdict::Ready)
            );
        }
    }

    #[test]
    fn a_launcher_event_is_never_ready() {
        let event = GameOutputLine {
            stream: OutputStream::Event(equil_core::game::GameEvent::Exited {
                at: std::time::SystemTime::UNIX_EPOCH,
                code: Some(0),
                stopped: false,
                tampered: false,
            }),
            line: "Sound".to_owned(),
        };
        assert_eq!(decide("Sound", &[event], false, SOON, LIMIT), None);
    }

    #[test]
    fn the_game_ending_first_is_exited() {
        let lines = [line(OutputStream::Stdout, "Crash")];
        assert_eq!(
            decide("Sound", &lines, true, SOON, LIMIT),
            Some(Verdict::Exited)
        );
    }

    #[test]
    fn the_ready_line_of_a_game_that_ended_still_counts() {
        let lines = [line(OutputStream::Stdout, "Sound engine started")];
        assert_eq!(
            decide("Sound", &lines, true, SOON, LIMIT),
            Some(Verdict::Ready)
        );
    }

    #[test]
    fn the_timeout_counts_from_its_limit_on() {
        assert_eq!(
            decide("Sound", &[], false, LIMIT, LIMIT),
            Some(Verdict::TimedOut)
        );
        assert_eq!(
            decide("Sound", &[], false, LIMIT - Duration::from_millis(1), LIMIT),
            None
        );
    }

    #[test]
    fn the_end_of_the_game_wins_over_the_timeout() {
        assert_eq!(
            decide("Sound", &[], true, LIMIT * 2, LIMIT),
            Some(Verdict::Exited)
        );
    }

    #[test]
    fn the_verdicts_print_their_lines_and_exit_codes() {
        let t = Duration::from_millis(12_340);
        assert_eq!(
            report(Verdict::Ready, t, 600),
            ("ready after 12.3 s".to_owned(), 0)
        );
        assert_eq!(
            report(Verdict::Exited, t, 600),
            ("not ready: the game exited".to_owned(), 2)
        );
        assert_eq!(
            report(Verdict::TimedOut, t, 600),
            ("not ready: timed out after 600 s".to_owned(), 3)
        );
    }
}
