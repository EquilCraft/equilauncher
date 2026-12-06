//! Running the game: spawning Java, relaying its output, keeping the game
//! session alive and killing the game when a protected file changes.
//!
//! The launcher writes no game logs. In debug mode the output lines go into
//! the caller's `GameLog`, which keeps them in memory only; otherwise they are
//! drained and dropped. The console starts with a [`GameEvent::Started`] and
//! ends with a [`GameEvent::Exited`], both with their time; the game's own
//! lines get no time of ours.

use std::io;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use equil_api::client::ApiClient;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval_at, timeout};

use crate::accounts::ActiveAccount;
use crate::cancel::CancelToken;
use crate::game_log::GameLog;
use crate::instance::PlayPhase;
use crate::launch::CommandSpec;
use crate::verify::TamperGuard;

/// The shortest pause between two session extends, whatever the backend says.
const MIN_EXTEND_INTERVAL: Duration = Duration::from_secs(1);
/// How long the output readers get after the game exited. A lingering child
/// process of the game can keep the pipes open.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum GameError {
    #[error("cannot create the working directory {path}: {source}")]
    WorkingDir { path: PathBuf, source: io::Error },
    #[error("cannot start {program}: {source}")]
    Spawn { program: PathBuf, source: io::Error },
    #[error("waiting for the game failed: {0}")]
    Wait(io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
    /// A marker of the launcher, not a line of the game.
    Event(GameEvent),
}

/// A moment in the life of a game that the console shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameEvent {
    /// The process has spawned.
    Started { at: SystemTime },
    /// The process has exited and its output is drained.
    Exited {
        at: SystemTime,
        /// `None` when the game was killed by a signal.
        code: Option<i32>,
        /// The player stopped the game.
        stopped: bool,
        /// A protected file changed and the launcher killed the game.
        tampered: bool,
    },
}

/// One line the game printed, without the line break; empty for an
/// [`OutputStream::Event`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameOutputLine {
    pub stream: OutputStream,
    pub line: String,
}

impl GameOutputLine {
    fn event(event: GameEvent) -> Self {
        Self {
            stream: OutputStream::Event(event),
            line: String::new(),
        }
    }
}

/// What keeps the game session of one run alive.
#[derive(Clone)]
pub struct SessionKeeper {
    pub account: ActiveAccount,
    pub api: ApiClient,
    pub session_id: String,
    /// Pause between extends.
    pub extend_interval: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameExit {
    /// `None` when the game was killed by a signal.
    pub code: Option<i32>,
    /// The protected path whose change made the launcher kill the game.
    pub tampered: Option<PathBuf>,
    /// The player stopped the game through the stop token.
    pub stopped: bool,
    /// Every extend and the final revoke succeeded.
    pub session_ok: bool,
}

/// `CREATE_NO_WINDOW` of the Win32 process creation flags.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The process to spawn: the working directory, the removed environment
/// variables, then the added ones in order (so an added variable survives a
/// removal of the same name), piped output and no stdin. The game dies with the handle.
/// On Windows it gets no console window.
pub fn command(spec: &CommandSpec) -> Command {
    let mut command = Command::new(&spec.program);
    command
        .args(&spec.args)
        .current_dir(&spec.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // A launcher built for the GUI subsystem has no console, so Windows would
    // open a new console window for `java.exe`. The output is piped anyway.
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    for name in &spec.env_remove {
        command.env_remove(name);
    }
    for (name, value) in &spec.env {
        command.env(name, value);
    }
    command
}

/// Runs the game to its end. The session is extended every
/// `keeper.extend_interval` (a failure is logged and the game keeps running),
/// a change reported by `guard` or a cancelled `stop` kills the game (a `stop`
/// already set at spawn kills it at once), and the session is revoked once the
/// game has exited. The `guard` lives as long as the game. `phase` gets
/// [`PlayPhase::Running`] as soon as the process has spawned; the `log` gets
/// [`GameEvent::Started`] right after, and [`GameEvent::Exited`] once the
/// output is drained, before the session is revoked.
pub async fn run(
    spec: &CommandSpec,
    guard: (TamperGuard, mpsc::UnboundedReceiver<PathBuf>),
    keeper: SessionKeeper,
    log: Option<GameLog>,
    phase: &watch::Sender<PlayPhase>,
    stop: &CancelToken,
) -> Result<GameExit, GameError> {
    let (_guard, mut tamper) = guard;
    // A `working_dir` below the client may not exist yet; spawning needs it.
    if let Err(source) = tokio::fs::create_dir_all(&spec.cwd).await {
        revoke(&keeper).await;
        return Err(GameError::WorkingDir {
            path: spec.cwd.clone(),
            source,
        });
    }
    let mut child = match command(spec).spawn() {
        Ok(child) => child,
        Err(source) => {
            revoke(&keeper).await;
            return Err(GameError::Spawn {
                program: spec.program.clone(),
                source,
            });
        }
    };
    phase.send_replace(PlayPhase::Running);
    if let Some(log) = &log {
        log.push(GameOutputLine::event(GameEvent::Started {
            at: SystemTime::now(),
        }));
    }
    let readers: Vec<_> = [
        child
            .stdout
            .take()
            .map(|pipe| spawn_reader(pipe, OutputStream::Stdout, log.clone())),
        child
            .stderr
            .take()
            .map(|pipe| spawn_reader(pipe, OutputStream::Stderr, log.clone())),
    ]
    .into_iter()
    .flatten()
    .collect();

    let extends_ok = Arc::new(AtomicBool::new(true));
    let extender = tokio::spawn(keep_alive(keeper.clone(), Arc::clone(&extends_ok)));

    let mut tampered = None;
    let mut stopped = false;
    let status = tokio::select! {
        // A stop that is already set wins over everything else.
        biased;
        () = stop.cancelled() => {
            stopped = true;
            kill_and_wait(&mut child).await
        }
        Some(path) = tamper.recv() => {
            tampered = Some(path);
            kill_and_wait(&mut child).await
        }
        status = child.wait() => status,
    };

    extender.abort();
    for mut reader in readers {
        if timeout(OUTPUT_GRACE, &mut reader).await.is_err() {
            reader.abort();
        }
    }
    // The exit is stamped and pushed before the revoke, whose wait is not
    // part of the game's run.
    let code = status.as_ref().ok().and_then(ExitStatus::code);
    if let Some(log) = &log {
        log.push(GameOutputLine::event(GameEvent::Exited {
            at: SystemTime::now(),
            code,
            stopped,
            tampered: tampered.is_some(),
        }));
    }
    let revoked = revoke(&keeper).await;
    status.map_err(GameError::Wait)?;
    Ok(GameExit {
        code,
        tampered,
        stopped,
        session_ok: revoked && extends_ok.load(Ordering::SeqCst),
    })
}

async fn kill_and_wait(child: &mut tokio::process::Child) -> io::Result<ExitStatus> {
    // A failed kill means the game just exited; waiting tells the rest.
    let _ = child.kill().await;
    child.wait().await
}

fn spawn_reader(
    pipe: impl AsyncRead + Unpin + Send + 'static,
    stream: OutputStream,
    log: Option<GameLog>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut reader = BufReader::new(pipe);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            // The pipe is drained even without a log, so the game never
            // blocks on a full pipe.
            let Some(log) = &log else { continue };
            while matches!(buf.last(), Some(b'\n' | b'\r')) {
                buf.pop();
            }
            let line = String::from_utf8_lossy(&buf).into_owned();
            log.push(GameOutputLine { stream, line });
        }
    })
}

/// Extends the session on every tick; a failure clears `ok` and goes on.
async fn keep_alive(keeper: SessionKeeper, ok: Arc<AtomicBool>) {
    let period = keeper.extend_interval.max(MIN_EXTEND_INTERVAL);
    let mut ticker = interval_at(Instant::now() + period, period);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let result = keeper
            .account
            .authorized(|token| {
                let api = keeper.api.clone();
                let id = keeper.session_id.clone();
                async move { api.extend_session(&token, &id).await }
            })
            .await;
        if let Err(error) = result {
            tracing::warn!("extending the game session failed: {error}");
            ok.store(false, Ordering::SeqCst);
        }
    }
}

/// Revokes the session; true when the backend accepted it.
async fn revoke(keeper: &SessionKeeper) -> bool {
    let result = keeper
        .account
        .authorized(|token| {
            let api = keeper.api.clone();
            let id = keeper.session_id.clone();
            async move { api.revoke_session(&token, &id).await }
        })
        .await;
    match result {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!("revoking the game session failed: {error}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsStr;
    use std::path::Path;

    use equil_api::Secret;
    use equil_format::manifest::{JavaRef, Launch};
    use equil_format::paths::RelPath;
    use equil_format::platform::{Arch, Os, Platform};
    use uuid::Uuid;

    use super::*;
    use crate::launch::{LaunchContext, build_command};

    // Tests unwrap on purpose: a failure is the assertion.
    #[allow(clippy::unwrap_used)]
    fn spec() -> CommandSpec {
        let launch = Launch {
            main_class: "Main".to_owned(),
            classpath: Vec::new(),
            module_path: Vec::new(),
            jvm_args: Vec::new(),
            game_args: Vec::new(),
            natives_dir: None,
            working_dir: None,
            auth_jvm_arg: None,
            java: Some(JavaRef {
                dir: RelPath::new("jre").unwrap(),
                executable: RelPath::new("bin/java").unwrap(),
            }),
            platforms: Vec::new(),
        };
        let ctx = LaunchContext {
            platform: Platform {
                os: Os::Linux,
                arch: Arch::X86_64,
            },
            game_dir: PathBuf::from("/data/clients/p"),
            java_root: PathBuf::from("/data/java"),
            assets: None,
            username: "Steve".to_owned(),
            uuid: Uuid::nil(),
            game_token: Secret::new("tok"),
            max_memory_mib: 1024,
            session_values: BTreeMap::new(),
        };
        build_command(&launch, &ctx).unwrap()
    }

    #[test]
    fn command_removes_the_injection_variables() {
        let spec = spec();
        let command = command(&spec);
        let std = command.as_std();
        // Compared as paths: on Windows the joined parts are separated by `\`.
        assert_eq!(
            Path::new(std.get_program()),
            Path::new("/data/java/jre-linux-x86_64/bin/java")
        );
        assert_eq!(
            std.get_current_dir(),
            Some(PathBuf::from("/data/clients/p").as_path())
        );
        let removed: Vec<_> = std
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(removed.len(), 3, "{removed:?}");
        for name in ["JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS"] {
            assert!(removed.iter().any(|r| r == name), "{name} is not removed");
        }
    }

    #[test]
    fn command_applies_env_after_the_removals_and_the_last_value_wins() {
        let mut spec = spec();
        spec.env = vec![
            ("EQUIL_A".to_owned(), "1".to_owned()),
            ("JAVA_TOOL_OPTIONS".to_owned(), "-Xfoo".to_owned()),
            ("EQUIL_A".to_owned(), "2".to_owned()),
        ];
        let command = command(&spec);
        let envs: BTreeMap<_, _> = command
            .as_std()
            .get_envs()
            .map(|(name, value)| (name.to_owned(), value.map(OsStr::to_owned)))
            .collect();
        let value = |name: &str| envs.get(OsStr::new(name)).cloned();
        assert_eq!(value("EQUIL_A"), Some(Some("2".into())));
        // Removed by default, then set by a plugin: the set wins.
        assert_eq!(value("JAVA_TOOL_OPTIONS"), Some(Some("-Xfoo".into())));
        assert_eq!(value("_JAVA_OPTIONS"), Some(None));
    }

    #[test]
    fn debug_of_a_spec_lists_env_names_only() {
        let mut spec = spec();
        spec.env = vec![("EQUIL_SECRET".to_owned(), "hunter2".to_owned())];
        let shown = format!("{spec:?}");
        assert!(shown.contains("EQUIL_SECRET"), "{shown}");
        assert!(!shown.contains("hunter2"), "{shown}");
    }
}
