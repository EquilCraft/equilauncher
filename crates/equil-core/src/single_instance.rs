//! One launcher process per data directory, and a channel for the next start
//! to reach the running one.
//!
//! The primary holds an exclusive lock on `<default_root>/launcher.lock` while
//! it lives and listens on a local endpoint: a named pipe on Windows, or a Unix
//! socket `<default_root>/launcher.sock` when that path fits `sun_path`, else
//! `equilauncher-<tag>.sock` in `$XDG_RUNTIME_DIR` or the temp dir (names in
//! `equil_format::channel`). A secondary sends one line per connection,
//! `show\n`; other and unknown lines are ignored.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep, timeout};

pub use equil_format::channel::default_socket_path;
use equil_format::channel::{LOCK_FILE, MAX_LINE_BYTES, Request};

/// How long [`Secondary::send`] keeps trying to connect.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_RETRY: Duration = Duration::from_millis(50);
/// A client that stalls or sends more than this per connection is dropped.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum SingleInstanceError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> SingleInstanceError {
    let path = path.to_owned();
    move |source| SingleInstanceError::Io { path, source }
}

/// What a secondary launcher asks the primary to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Bring the window up.
    Show,
}

impl Signal {
    const fn request(self) -> Request {
        match self {
            Self::Show => Request::Show,
        }
    }

    /// Other requests of the channel are not handled yet and are ignored.
    fn parse(line: &[u8]) -> Option<Self> {
        match Request::parse(line)? {
            Request::Show => Some(Self::Show),
            Request::CheckFinished | Request::CloseForUpdate => None,
        }
    }
}

/// The outcome of [`claim`].
#[derive(Debug)]
pub enum Claim {
    Primary(Primary),
    Secondary(Secondary),
}

/// The one launcher of a data directory. Dropping it frees the directory.
#[derive(Debug)]
pub struct Primary {
    endpoint: Endpoint,
    listener: Mutex<Option<AbortHandle>>,
    // Held for the lock; released when the file closes.
    _lock: File,
}

/// A launcher that found the primary already running.
#[derive(Debug)]
pub struct Secondary {
    endpoint: Endpoint,
}

/// Takes the lock of `default_root`: the first caller is the primary, any
/// other one while it lives is a secondary.
pub fn claim(default_root: &Path) -> Result<Claim, SingleInstanceError> {
    fs::create_dir_all(default_root).map_err(io_err(default_root))?;
    let path = default_root.join(LOCK_FILE);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(io_err(&path))?;
    let endpoint = Endpoint::new(default_root);
    match file.try_lock() {
        Ok(()) => Ok(Claim::Primary(Primary {
            endpoint,
            listener: Mutex::new(None),
            _lock: file,
        })),
        Err(TryLockError::WouldBlock) => Ok(Claim::Secondary(Secondary { endpoint })),
        Err(TryLockError::Error(e)) => Err(io_err(&path)(e)),
    }
}

impl Primary {
    /// Starts listening on `rt` and returns the signals secondaries send.
    /// Calling it again replaces the earlier listener. The listener ends when
    /// the receiver is dropped or this primary is.
    pub fn listen(&self, rt: &Handle) -> Result<UnboundedReceiver<Signal>, SingleInstanceError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let task = self.endpoint.listen(rt, tx)?;
        let mut slot = self
            .listener
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(old) = slot.replace(task) {
            old.abort();
        }
        Ok(rx)
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        let slot = self
            .listener
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(task) = slot.take() {
            task.abort();
        }
        self.endpoint.cleanup();
    }
}

impl Secondary {
    /// Delivers `signal` to the primary, retrying the connect for up to 5 s
    /// (the primary may not be listening yet).
    pub async fn send(&self, signal: Signal) -> Result<(), SingleInstanceError> {
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        loop {
            match self.endpoint.connect().await {
                Ok(mut stream) => {
                    return write_signal(&mut stream, signal)
                        .await
                        .map_err(|e| self.endpoint.err(e));
                }
                Err(e) if Instant::now() >= deadline => return Err(self.endpoint.err(e)),
                Err(_) => sleep(CONNECT_RETRY).await,
            }
        }
    }
}

async fn write_signal<W: AsyncWrite + Unpin>(stream: &mut W, signal: Signal) -> io::Result<()> {
    stream.write_all(signal.request().line()).await?;
    stream.flush().await
}

/// Reads one line from a client and forwards it when it is a known signal.
/// A broken or hostile client only ends its own connection.
async fn serve_connection<R: AsyncRead + Unpin>(stream: R, tx: UnboundedSender<Signal>) {
    let mut reader = BufReader::new(stream.take(MAX_LINE_BYTES));
    let mut line = Vec::new();
    let read = timeout(READ_TIMEOUT, reader.read_until(b'\n', &mut line)).await;
    if !matches!(read, Ok(Ok(n)) if n > 0) {
        return;
    }
    if let Some(signal) = Signal::parse(&line) {
        // The receiver may be gone; nobody is left to show anything to.
        let _ = tx.send(signal);
    }
}

#[cfg(unix)]
use unix::Endpoint;
#[cfg(windows)]
use windows::Endpoint;

#[cfg(unix)]
mod unix {
    use super::*;
    use tokio::net::{UnixListener, UnixStream};

    #[derive(Debug)]
    pub(super) struct Endpoint {
        socket: PathBuf,
    }

    impl Endpoint {
        pub(super) fn new(root: &Path) -> Self {
            Self {
                socket: default_socket_path(root),
            }
        }

        pub(super) fn err(&self, source: io::Error) -> SingleInstanceError {
            io_err(&self.socket)(source)
        }

        pub(super) fn listen(
            &self,
            rt: &Handle,
            tx: UnboundedSender<Signal>,
        ) -> Result<AbortHandle, SingleInstanceError> {
            // Holding the lock, no other launcher uses the socket: whatever
            // is there is left over from a crashed one.
            match fs::remove_file(&self.socket) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(self.err(e)),
            }
            // Binding registers with the reactor of the current runtime.
            let _guard = rt.enter();
            let listener = UnixListener::bind(&self.socket).map_err(|e| self.err(e))?;
            let task = rt.spawn(async move {
                loop {
                    tokio::select! {
                        () = tx.closed() => break,
                        accepted = listener.accept() => match accepted {
                            Ok((stream, _)) => {
                                tokio::spawn(serve_connection(stream, tx.clone()));
                            }
                            // E.g. out of descriptors: wait, do not spin.
                            Err(_) => sleep(Duration::from_millis(100)).await,
                        },
                    }
                }
            });
            Ok(task.abort_handle())
        }

        pub(super) async fn connect(&self) -> io::Result<UnixStream> {
            UnixStream::connect(&self.socket).await
        }

        pub(super) fn cleanup(&self) {
            // Best effort: a leftover socket is removed by the next primary.
            let _ = fs::remove_file(&self.socket);
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use equil_format::channel::pipe_name;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, ServerOptions};

    #[derive(Debug)]
    pub(super) struct Endpoint {
        /// `\\.\pipe\equilauncher-<16 hex of BLAKE3 of the root path>`
        name: String,
        /// For error messages.
        path: PathBuf,
    }

    impl Endpoint {
        pub(super) fn new(root: &Path) -> Self {
            let name = pipe_name(root);
            Self {
                path: PathBuf::from(&name),
                name,
            }
        }

        pub(super) fn err(&self, source: io::Error) -> SingleInstanceError {
            io_err(&self.path)(source)
        }

        pub(super) fn listen(
            &self,
            rt: &Handle,
            tx: UnboundedSender<Signal>,
        ) -> Result<AbortHandle, SingleInstanceError> {
            let _guard = rt.enter();
            let name = self.name.clone();
            // Only one launcher runs per root, so this is the first instance.
            let mut server = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&name)
                .map_err(|e| self.err(e))?;
            let task = rt.spawn(async move {
                loop {
                    let connected = tokio::select! {
                        () = tx.closed() => break,
                        r = server.connect() => r,
                    };
                    // A pipe instance serves one client; make the next one
                    // before handing this one off.
                    let next = ServerOptions::new().create(&name);
                    match (connected, next) {
                        (Ok(()), Ok(next)) => {
                            let done = std::mem::replace(&mut server, next);
                            tokio::spawn(serve_connection(done, tx.clone()));
                        }
                        (_, Ok(next)) => server = next,
                        (_, Err(_)) => sleep(Duration::from_millis(100)).await,
                    }
                }
            });
            Ok(task.abort_handle())
        }

        pub(super) async fn connect(&self) -> io::Result<NamedPipeClient> {
            // A busy pipe (all instances taken) is retried by the caller.
            ClientOptions::new().open(&self.name)
        }

        pub(super) fn cleanup(&self) {}
    }
}
