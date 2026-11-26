//! The whole prestarter program: installs and updates the launcher, then
//! starts it. A project's prestarter crate calls [`run`] from its `main`.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use equil_format::install::ARG_DEBUG;
use equil_format::install::default_root_for;
use equil_format::platform::{Os, Platform};
use equil_format::project::Embedded;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

use crate::config::Config;
use crate::flow::{self, Env, WindowUi};
use crate::install::{Install, own_location};
use crate::ui;

/// What the flow's thread tells the main thread, which owns the window.
enum Event {
    OpenWindow,
    Done,
}

/// When [`run`] started; `link::start_launcher` measures the hand-over from it.
static STARTED: OnceLock<Instant> = OnceLock::new();

/// The time since [`run`] started; `None` before it.
pub(crate) fn since_start() -> Option<Duration> {
    STARTED.get().map(Instant::elapsed)
}

/// Runs the prestarter for the project `project` describes. Only `--debug`
/// means anything among the arguments; the rest are ignored.
pub fn run(project: Embedded) -> ExitCode {
    let _ = STARTED.set(Instant::now());
    let debug = std::env::args_os().skip(1).any(|a| a == ARG_DEBUG);
    match run_inner(&project, debug) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            tracing::error!("{message}");
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run_inner(project: &Embedded, debug: bool) -> Result<(), String> {
    let config = Config::from_embedded(project).map_err(|e| e.to_string())?;
    let platform = Platform::current().ok_or("this platform is not supported")?;
    let root = default_root(&config.project_name, platform.os)?;
    let install = Install::new(&root);
    let Some(_lock) = install.lock().map_err(|e| e.to_string())? else {
        // Another prestarter is at work.
        return Ok(());
    };
    let _log = init_logging(debug, install.dir());
    install.clean_leftovers();
    let own = own_location();
    match &own {
        Some(own) => flow::record_own_location(&install, own),
        None => tracing::warn!("cannot tell where the prestarter runs from"),
    }

    let lang = config.lang;
    let look = ui::Look::new(&config.project_name, &config.branding);
    let env = Env::new(config, root, platform, debug, own);
    let (handle, link) = ui::channel();
    let (events, inbox) = mpsc::channel();
    let open = events.clone();
    let worker = thread::Builder::new()
        .name("flow".into())
        .spawn(move || {
            let window = WindowUi::new(handle, move || {
                // The main thread may be gone only if the run is over.
                let _ = open.send(Event::OpenWindow);
            });
            match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => {
                    runtime.block_on(flow::run(&env, window));
                }
                Err(e) => tracing::error!("cannot start the runtime: {e}"),
            }
            let _ = events.send(Event::Done);
        })
        .map_err(|e| format!("cannot start the worker thread: {e}"))?;

    // eframe needs this thread. The flow asks for the window at its first
    // download; it closes when the flow is done or the player closes it.
    let mut window = Some((link, look));
    while let Ok(Event::OpenWindow) = inbox.recv() {
        if let Some((link, look)) = window.take()
            && let Err(e) = ui::run_window(look, lang, link)
        {
            tracing::error!("{e}");
        }
    }
    worker
        .join()
        .map_err(|_| "the worker thread panicked".to_owned())
}

fn default_root(project_name: &str, os: Os) -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or("cannot find the home directory")?;
    let roaming = if os == Os::Windows {
        dirs::config_dir().ok_or("cannot find the roaming directory")?
    } else {
        // Not used outside Windows.
        home.clone()
    };
    Ok(default_root_for(os, &home, &roaming, project_name))
}

/// Logs to stderr and, with `--debug`, to `<install_dir>/prestarter.log`.
/// Keep the guard alive: it flushes the file at exit.
fn init_logging(debug: bool, install_dir: &Path) -> Option<WorkerGuard> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(if debug { "debug" } else { "info" }));
    let (file_layer, guard) = if debug {
        let path = install_dir.join(equil_format::install::PRESTARTER_LOG);
        match OpenOptions::new().create(true).append(true).open(&path) {
            Ok(file) => {
                let (writer, guard) = tracing_appender::non_blocking(file);
                let layer = tracing_subscriber::fmt::layer()
                    .with_writer(writer)
                    .with_ansi(false)
                    .boxed();
                (Some(layer), Some(guard))
            }
            Err(e) => {
                eprintln!("cannot open {}: {e}", path.display());
                (None, None)
            }
        }
    } else {
        (None, None)
    };
    let stderr = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .boxed();
    // A second subscriber cannot be set; there is only one call.
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(stderr)
        .with(file_layer)
        .try_init();
    guard
}
