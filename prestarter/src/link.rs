//! The link to the running launcher over its channel.
//!
//! Starting the launcher process, telling a Linux conflict from a normal
//! start, and the two requests the prestarter sends to the primary:
//! `check-finished` and `close-for-update`.

use std::fs::{self, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use equil_format::channel::{LOCK_FILE, MAX_LINE_BYTES, Reply, Request};
use equil_format::install::{APPIMAGE_ENV, ARG_DEBUG, ARG_FROM_PRESTARTER};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::time::{Instant, sleep, timeout};

/// Pause between connect attempts while the launcher starts up.
const CONNECT_RETRY: Duration = Duration::from_millis(50);
/// Pause between probes of `launcher.lock`.
const LOCK_PROBE: Duration = Duration::from_millis(100);
/// Pause between polls of the child's exit status.
const EXIT_POLL: Duration = Duration::from_millis(25);
/// Linux shells report a command that cannot be run with this status.
const EXIT_CONFLICT: i32 = 127;

#[derive(Debug, Error)]
pub enum LinkError {
    /// The file exists but cannot be run here: a missing loader or a bad
    /// executable format. On Linux that is the sign of a conflict.
    #[error("the launcher {} cannot be run here: {source}", path.display())]
    Conflict { path: PathBuf, source: io::Error },
    #[error("cannot start the launcher {}: {source}", path.display())]
    Spawn { path: PathBuf, source: io::Error },
}

/// A launcher process started by the prestarter.
#[derive(Debug)]
pub struct Launched {
    child: Child,
    status: Option<ExitStatus>,
}

/// How long to wait for the endpoint and for the answer.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// Connect retries stop after this long.
    pub connect: Duration,
    /// A reply not read within this long means `busy`.
    pub reply: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(30),
            reply: Duration::from_secs(15),
        }
    }
}

/// What the launcher said to `close-for-update`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAnswer {
    /// The launcher is shutting down.
    Closing,
    /// The launcher stays: a game runs, a Play or a data move is under way.
    /// Also the verdict when no reply came in time.
    Busy,
    /// No launcher to ask.
    NoLauncher,
}

/// The command that starts the launcher at `path`.
fn launcher_command(path: &Path, debug: bool) -> Command {
    let mut command = Command::new(path);
    command.arg(ARG_FROM_PRESTARTER);
    if debug {
        command.arg(ARG_DEBUG);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    for name in APPIMAGE_ENV {
        command.env_remove(name);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own group: a signal to the prestarter's group must not reach it.
        command.process_group(0);
    }
    command
}

/// `ENOEXEC`: the same number on Linux and macOS.
#[cfg(unix)]
const EXEC_FORMAT_ERROR: i32 = 8;
/// `ERROR_BAD_EXE_FORMAT`
#[cfg(windows)]
const EXEC_FORMAT_ERROR: i32 = 193;

fn is_conflict(error: &io::Error, path: &Path) -> bool {
    let cannot_run =
        error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(EXEC_FORMAT_ERROR);
    // A missing file is a plain error; an existing one that will not run is
    // a missing loader or a bad format.
    cannot_run && path.exists()
}

/// The startup log line: whole milliseconds since the prestarter started.
fn launcher_started_line(elapsed: Duration) -> String {
    format!("startup: launcher started after {} ms", elapsed.as_millis())
}

/// Starts the launcher with `--from-prestarter` (and `--debug`).
pub fn start_launcher(path: &Path, debug: bool) -> Result<Launched, LinkError> {
    match launcher_command(path, debug).spawn() {
        Ok(child) => {
            if let Some(elapsed) = crate::app::since_start() {
                tracing::info!("{}", launcher_started_line(elapsed));
            }
            Ok(Launched {
                child,
                status: None,
            })
        }
        Err(source) if is_conflict(&source, path) => Err(LinkError::Conflict {
            path: path.to_owned(),
            source,
        }),
        Err(source) => Err(LinkError::Spawn {
            path: path.to_owned(),
            source,
        }),
    }
}

impl Launched {
    /// Whether the process has exited. Asking again is cheap.
    pub fn has_exited(&mut self) -> bool {
        self.exit_status().is_some()
    }

    fn exit_status(&mut self) -> Option<ExitStatus> {
        if self.status.is_none() {
            // An error here leaves the process "running": the safe answer.
            self.status = self.child.try_wait().ok().flatten();
        }
        self.status
    }

    /// On Linux: whether the process exited with status 127 within `window`,
    /// which is how a launcher that cannot run here (a missing library or
    /// loader) shows itself. Always false elsewhere.
    pub async fn conflict(&mut self, window: Duration) -> bool {
        if !cfg!(target_os = "linux") {
            return false;
        }
        let deadline = Instant::now() + window;
        loop {
            if let Some(status) = self.exit_status() {
                return status.code() == Some(EXIT_CONFLICT);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            sleep(left.min(EXIT_POLL)).await;
        }
    }
}

/// Tells the launcher that the update check is over. True when delivered.
pub async fn send_check_finished(
    root: &Path,
    child: Option<&mut Launched>,
    timeouts: Timeouts,
) -> bool {
    let Some(mut stream) = connect(root, child, timeouts.connect).await else {
        return false;
    };
    send(&mut stream, Request::CheckFinished).await.is_ok()
}

/// Asks the launcher to close for an update and reads its answer.
pub async fn close_for_update(
    root: &Path,
    child: Option<&mut Launched>,
    timeouts: Timeouts,
) -> CloseAnswer {
    let Some(mut stream) = connect(root, child, timeouts.connect).await else {
        return CloseAnswer::NoLauncher;
    };
    if send(&mut stream, Request::CloseForUpdate).await.is_err() {
        return CloseAnswer::NoLauncher;
    }
    match read_reply(stream, timeouts.reply).await {
        Some(Reply::Closing) => CloseAnswer::Closing,
        // An unknown line, a closed connection and silence all mean "not now".
        Some(Reply::Busy) | None => CloseAnswer::Busy,
    }
}

/// Waits until no launcher holds `launcher.lock` in `root`. The lock is taken
/// for one probe only and released at once: a launcher that is starting would
/// otherwise take itself for a secondary.
pub async fn wait_launcher_exit(root: &Path, timeout: Duration) -> bool {
    let path = root.join(LOCK_FILE);
    let file = match fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
    {
        Ok(file) => file,
        // No root, no launcher.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    };
    let deadline = Instant::now() + timeout;
    loop {
        match file.try_lock() {
            // Dropping the file releases the lock.
            Ok(()) => return true,
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(_)) => return false,
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        sleep(left.min(LOCK_PROBE)).await;
    }
}

async fn send<W: AsyncWrite + Unpin>(stream: &mut W, request: Request) -> io::Result<()> {
    stream.write_all(request.line()).await?;
    stream.flush().await
}

async fn read_reply<R: AsyncRead + Unpin>(stream: R, wait: Duration) -> Option<Reply> {
    let mut reader = BufReader::new(stream.take(MAX_LINE_BYTES));
    let mut line = Vec::new();
    match timeout(wait, reader.read_until(b'\n', &mut line)).await {
        Ok(Ok(n)) if n > 0 => Reply::parse(&line),
        _ => None,
    }
}

/// Connects to the launcher of `root`, retrying while it starts. Gives up
/// when `limit` is over, or when our own launcher process has exited and the
/// connection still fails.
async fn connect(
    root: &Path,
    mut child: Option<&mut Launched>,
    limit: Duration,
) -> Option<endpoint::Stream> {
    let endpoint = endpoint::Endpoint::new(root);
    let deadline = Instant::now() + limit;
    loop {
        if let Ok(stream) = endpoint.connect().await {
            return Some(stream);
        }
        if child.as_deref_mut().is_some_and(Launched::has_exited) {
            return None;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        sleep(left.min(CONNECT_RETRY)).await;
    }
}

#[cfg(unix)]
mod endpoint {
    use super::*;
    use equil_format::channel::{check_socket_dir, default_socket_path};
    use tokio::net::UnixStream;

    pub(super) type Stream = UnixStream;

    pub(super) struct Endpoint {
        root: PathBuf,
        socket: PathBuf,
    }

    impl Endpoint {
        pub(super) fn new(root: &Path) -> Self {
            Self {
                root: root.to_owned(),
                socket: default_socket_path(root),
            }
        }

        pub(super) async fn connect(&self) -> io::Result<Stream> {
            // Never talk through a directory another user could control.
            check_socket_dir(&self.root, &self.socket)?;
            UnixStream::connect(&self.socket).await
        }
    }
}

#[cfg(windows)]
mod endpoint {
    use super::*;
    use equil_format::channel::pipe_name;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};

    pub(super) type Stream = NamedPipeClient;

    pub(super) struct Endpoint {
        name: String,
    }

    impl Endpoint {
        pub(super) fn new(root: &Path) -> Self {
            Self {
                name: pipe_name(root),
            }
        }

        pub(super) async fn connect(&self) -> io::Result<Stream> {
            // A busy pipe (all instances taken) fails like a missing one and
            // is retried by the caller.
            ClientOptions::new().open(&self.name)
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::test_support::{launch, stub_script};
    use tokio::net::UnixListener;

    const FAST: Timeouts = Timeouts {
        connect: Duration::from_secs(5),
        reply: Duration::from_secs(5),
    };

    /// A fake primary: answers every connection with `reply` (if any) and
    /// sends each request line it reads down the channel.
    fn fake_primary(
        listener: UnixListener,
        reply: Option<&'static [u8]>,
    ) -> tokio::sync::mpsc::UnboundedReceiver<Vec<u8>> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let tx = tx.clone();
                tokio::spawn(async move {
                    let mut line = Vec::new();
                    let mut reader = BufReader::new(&mut stream);
                    if reader.read_until(b'\n', &mut line).await.is_ok() {
                        let _ = tx.send(line);
                    }
                    if let Some(reply) = reply {
                        let _ = stream.write_all(reply).await;
                    } else {
                        // Silence: hold the connection open.
                        let mut rest = Vec::new();
                        let _ = stream.read_to_end(&mut rest).await;
                    }
                });
            }
        });
        rx
    }

    fn socket(root: &Path) -> PathBuf {
        equil_format::channel::default_socket_path(root)
    }

    #[tokio::test]
    async fn check_finished_arrives_when_the_primary_listens_late() {
        let root = tempfile::tempdir().unwrap();
        let path = socket(root.path());
        let late = tokio::spawn(async move {
            sleep(Duration::from_millis(300)).await;
            fake_primary(UnixListener::bind(path).unwrap(), None)
        });
        assert!(send_check_finished(root.path(), None, FAST).await);
        let mut lines = late.await.unwrap();
        assert_eq!(lines.recv().await.unwrap(), b"check-finished\n");
    }

    /// Removes the fallback directory of a test, whatever the test does.
    struct DirGuard(PathBuf);

    impl Drop for DirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn an_open_fallback_dir_is_not_connected_through() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("d".repeat(120)).join("data");
        fs::create_dir_all(&root).unwrap();
        let path = socket(&root);
        assert!(!path.starts_with(&root));
        let dir = path.parent().unwrap().to_owned();
        let _guard = DirGuard(dir.clone());
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        let stray = std::os::unix::net::UnixListener::bind(&path).unwrap();
        stray.set_nonblocking(true).unwrap();

        let limit = Duration::from_millis(300);
        assert!(connect(&root, None, limit).await.is_none());
        assert_eq!(
            stray.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock,
            "the prestarter reached the stray listener"
        );
    }

    #[tokio::test]
    async fn check_finished_gives_up_when_nobody_listens() {
        let root = tempfile::tempdir().unwrap();
        let short = Timeouts {
            connect: Duration::from_millis(200),
            reply: FAST.reply,
        };
        assert!(!send_check_finished(root.path(), None, short).await);
    }

    #[tokio::test]
    async fn close_for_update_reads_closing_and_busy() {
        for (reply, want) in [
            (&b"closing\n"[..], CloseAnswer::Closing),
            (b"busy\n", CloseAnswer::Busy),
            (b"what\n", CloseAnswer::Busy),
        ] {
            let root = tempfile::tempdir().unwrap();
            let listener = UnixListener::bind(socket(root.path())).unwrap();
            let mut lines = fake_primary(listener, Some(reply));
            assert_eq!(close_for_update(root.path(), None, FAST).await, want);
            assert_eq!(lines.recv().await.unwrap(), b"close-for-update\n");
        }
    }

    #[tokio::test]
    async fn close_for_update_without_a_reply_is_busy() {
        let root = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(socket(root.path())).unwrap();
        let _lines = fake_primary(listener, None);
        let quick = Timeouts {
            connect: FAST.connect,
            reply: Duration::from_millis(200),
        };
        let started = std::time::Instant::now();
        assert_eq!(
            close_for_update(root.path(), None, quick).await,
            CloseAnswer::Busy
        );
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    #[tokio::test]
    async fn close_for_update_without_a_launcher_is_no_launcher() {
        let root = tempfile::tempdir().unwrap();
        let short = Timeouts {
            connect: Duration::from_millis(200),
            reply: FAST.reply,
        };
        assert_eq!(
            close_for_update(root.path(), None, short).await,
            CloseAnswer::NoLauncher
        );
    }

    #[tokio::test]
    async fn an_exited_child_ends_the_wait_early() {
        let root = tempfile::tempdir().unwrap();
        let script = stub_script(root.path(), "launcher", "exit 0\n");
        let mut child = launch(&script, false).unwrap();
        while !child.has_exited() {
            sleep(Duration::from_millis(10)).await;
        }
        let started = std::time::Instant::now();
        // The limit is long; the exited child must cut it short.
        assert_eq!(
            close_for_update(root.path(), Some(&mut child), FAST).await,
            CloseAnswer::NoLauncher
        );
        assert!(!send_check_finished(root.path(), Some(&mut child), FAST).await);
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    #[tokio::test]
    async fn a_running_child_does_not_cut_the_wait() {
        let root = tempfile::tempdir().unwrap();
        let script = stub_script(root.path(), "launcher", "exec sleep 5\n");
        let mut child = launch(&script, false).unwrap();
        let path = socket(root.path());
        let late = tokio::spawn(async move {
            sleep(Duration::from_millis(200)).await;
            fake_primary(UnixListener::bind(path).unwrap(), None)
        });
        assert!(send_check_finished(root.path(), Some(&mut child), FAST).await);
        let _ = late.await;
        let _ = child.child.kill();
        let _ = child.child.wait();
    }

    #[tokio::test]
    async fn a_launcher_exiting_with_127_is_a_conflict_on_linux_only() {
        let dir = tempfile::tempdir().unwrap();
        let script = stub_script(dir.path(), "launcher", "exit 127\n");
        let mut child = launch(&script, false).unwrap();
        assert_eq!(
            child.conflict(Duration::from_secs(5)).await,
            cfg!(target_os = "linux")
        );
    }

    #[tokio::test]
    async fn a_running_or_otherwise_exited_launcher_is_no_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let script = stub_script(dir.path(), "running", "exec sleep 5\n");
        let mut running = launch(&script, false).unwrap();
        assert!(!running.conflict(Duration::from_millis(300)).await);
        let _ = running.child.kill();
        let _ = running.child.wait();

        let script = stub_script(dir.path(), "failed", "exit 1\n");
        let mut failed = launch(&script, false).unwrap();
        assert!(!failed.conflict(Duration::from_secs(5)).await);
    }

    #[tokio::test]
    async fn the_child_gets_its_args_and_no_stale_env() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args");
        let body = format!(
            "echo \"$@\" > '{}.tmp'\nmv '{0}.tmp' '{0}'\n",
            out.display()
        );
        let script = stub_script(dir.path(), "launcher", &body);
        let mut child = launch(&script, true).unwrap();
        while !child.has_exited() {
            sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            fs::read_to_string(&out).unwrap().trim(),
            "--from-prestarter --debug"
        );

        let command = launcher_command(&script, false);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["--from-prestarter"]);
        for name in APPIMAGE_ENV {
            let removed = command
                .get_envs()
                .any(|(key, value)| key == name && value.is_none());
            assert!(removed, "{name} must be removed");
        }
    }

    #[test]
    fn the_hand_over_line_counts_whole_milliseconds() {
        assert_eq!(
            launcher_started_line(Duration::from_micros(250_900)),
            "startup: launcher started after 250 ms"
        );
    }

    #[test]
    fn a_missing_file_is_a_plain_spawn_error() {
        let dir = tempfile::tempdir().unwrap();
        let error = start_launcher(&dir.path().join("nope"), false).unwrap_err();
        assert!(matches!(error, LinkError::Spawn { .. }), "{error:?}");
    }

    #[test]
    fn an_existing_file_with_a_missing_interpreter_is_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("launcher");
        crate::test_support::write_executable(
            &script,
            "#!/nonexistent/loader/for/this/test\nexit 0\n",
        );
        let error = crate::test_support::launch(&script, false).unwrap_err();
        assert!(matches!(error, LinkError::Conflict { .. }), "{error:?}");
    }

    #[tokio::test]
    async fn waiting_returns_once_a_held_lock_is_dropped() {
        let root = tempfile::tempdir().unwrap();
        let held = fs::File::create(root.path().join(LOCK_FILE)).unwrap();
        held.lock().unwrap();
        assert!(!wait_launcher_exit(root.path(), Duration::from_millis(250)).await);
        let release = tokio::spawn(async move {
            sleep(Duration::from_millis(300)).await;
            drop(held);
        });
        assert!(wait_launcher_exit(root.path(), Duration::from_secs(5)).await);
        release.await.unwrap();
    }

    #[tokio::test]
    async fn the_probe_does_not_keep_the_lock() {
        let root = tempfile::tempdir().unwrap();
        assert!(wait_launcher_exit(root.path(), Duration::from_secs(1)).await);
        let file = fs::File::open(root.path().join(LOCK_FILE)).unwrap();
        file.try_lock().unwrap();
    }

    #[tokio::test]
    async fn a_missing_root_means_no_launcher() {
        let root = tempfile::tempdir().unwrap();
        let gone = root.path().join("absent");
        assert!(wait_launcher_exit(&gone, Duration::from_millis(100)).await);
    }
}
