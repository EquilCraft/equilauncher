//! The local endpoint of the running launcher and the lines clients send to
//! it: shared by the launcher and the prestarter. No socket I/O here, only
//! names and the line codec; the one exception is the Unix check that the
//! private directory of a fallback socket is safe to use (a few `stat`s and
//! one `mkdir`).
//!
//! One request line per connection. Only `close-for-update` is answered.

use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::{fs, io};

/// The lock file in the default root. It stays there when the data moves.
pub const LOCK_FILE: &str = "launcher.lock";
/// The name of the Unix socket in the default root. It stays there when the
/// data moves. Not gated: the data dir reserves the name on every OS.
pub const SOCKET_FILE: &str = "launcher.sock";

/// A longer line from a client is dropped.
pub const MAX_LINE_BYTES: u64 = 64;

/// The longest socket path, in bytes: `sun_path` holds 104 bytes with the NUL
/// on the smallest of our Unix targets.
#[cfg(unix)]
const MAX_SOCKET_PATH_BYTES: usize = 103;

/// The first 16 hex digits of BLAKE3 of the root path: tells roots apart in
/// the names of the shared endpoints (the pipe, the fallback socket).
pub fn root_tag(root: &Path) -> String {
    let hash = blake3::hash(root.to_string_lossy().as_bytes()).to_hex();
    hash.as_str()[..16].to_owned()
}

/// Where the socket of the launcher of `root` lives: `<root>/launcher.sock`
/// when that path fits `sun_path`, else
/// `<runtime>/equilauncher-<tag>/launcher.sock`, in a directory of its own
/// that [`prepare_socket_dir`] makes private.
#[cfg(unix)]
pub fn socket_path(root: &Path, runtime: &Path) -> PathBuf {
    let in_root = root.join(SOCKET_FILE);
    if in_root.as_os_str().len() <= MAX_SOCKET_PATH_BYTES {
        in_root
    } else {
        runtime
            .join(format!("equilauncher-{}", root_tag(root)))
            .join(SOCKET_FILE)
    }
}

/// For the listener: makes the private directory of a fallback `socket` (mode
/// `0o700`, not recursive: the runtime dir must exist) and checks it with
/// [`check_socket_dir`]. A socket in `root` needs no directory.
#[cfg(unix)]
pub fn prepare_socket_dir(root: &Path, socket: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    if let Some(dir) = fallback_dir(root, socket) {
        match fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            // Whoever made it before is judged by the check below.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    check_socket_dir(root, socket)
}

/// Whether the directory of `socket` may be trusted: a socket in `root` is
/// always fine; a fallback one needs a real directory (not a link) that is
/// owned by the owner of `root` and closed to group and others. Else
/// `PermissionDenied` naming the directory.
#[cfg(unix)]
pub fn check_socket_dir(root: &Path, socket: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;

    let Some(dir) = fallback_dir(root, socket) else {
        return Ok(());
    };
    let denied = |why: &str| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("the socket directory {} {why}", dir.display()),
        )
    };
    let meta = fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() {
        return Err(denied("is not a plain directory"));
    }
    if meta.uid() != fs::metadata(root)?.uid() {
        return Err(denied("belongs to another user"));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(denied("is open to other users"));
    }
    Ok(())
}

/// The private directory of `socket` when it is not in `root`.
#[cfg(unix)]
fn fallback_dir<'a>(root: &Path, socket: &'a Path) -> Option<&'a Path> {
    socket.parent().filter(|dir| *dir != root)
}

/// [`socket_path`] with the runtime directory of this process:
/// `$XDG_RUNTIME_DIR` when it is set and absolute, else the temp directory.
#[cfg(unix)]
pub fn default_socket_path(root: &Path) -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(std::env::temp_dir);
    socket_path(root, &runtime)
}

/// The named pipe of the launcher of `root` on Windows:
/// `\\.\pipe\equilauncher-<tag>`.
pub fn pipe_name(root: &Path) -> String {
    format!(r"\\.\pipe\equilauncher-{}", root_tag(root))
}

/// What a client asks the primary launcher to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// Bring the window up.
    Show,
    /// The prestarter's update check is over; Play may go on.
    CheckFinished,
    /// An update is waiting: close the launcher, or answer `busy`.
    CloseForUpdate,
}

impl Request {
    /// The line to send, with its newline.
    pub const fn line(self) -> &'static [u8] {
        match self {
            Self::Show => b"show\n",
            Self::CheckFinished => b"check-finished\n",
            Self::CloseForUpdate => b"close-for-update\n",
        }
    }

    /// Reads a line, ignoring surrounding ASCII whitespace.
    pub fn parse(line: &[u8]) -> Option<Self> {
        match line.trim_ascii() {
            b"show" => Some(Self::Show),
            b"check-finished" => Some(Self::CheckFinished),
            b"close-for-update" => Some(Self::CloseForUpdate),
            _ => None,
        }
    }
}

/// The answer to [`Request::CloseForUpdate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// The launcher is shutting down.
    Closing,
    /// A game runs, a Play is under way or a data move runs.
    Busy,
}

impl Reply {
    /// The line to send, with its newline.
    pub const fn line(self) -> &'static [u8] {
        match self {
            Self::Closing => b"closing\n",
            Self::Busy => b"busy\n",
        }
    }

    /// Reads a line, ignoring surrounding ASCII whitespace.
    pub fn parse(line: &[u8]) -> Option<Self> {
        match line.trim_ascii() {
            b"closing" => Some(Self::Closing),
            b"busy" => Some(Self::Busy),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_request_line_round_trips() {
        for request in [
            Request::Show,
            Request::CheckFinished,
            Request::CloseForUpdate,
        ] {
            assert!(request.line().ends_with(b"\n"));
            assert!(request.line().len() as u64 <= MAX_LINE_BYTES);
            assert_eq!(Request::parse(request.line()), Some(request));
        }
        assert_eq!(Request::Show.line(), b"show\n");
        assert_eq!(Request::CheckFinished.line(), b"check-finished\n");
        assert_eq!(Request::CloseForUpdate.line(), b"close-for-update\n");
    }

    #[test]
    fn every_reply_line_round_trips() {
        for reply in [Reply::Closing, Reply::Busy] {
            assert!(reply.line().ends_with(b"\n"));
            assert_eq!(Reply::parse(reply.line()), Some(reply));
        }
        assert_eq!(Reply::Closing.line(), b"closing\n");
        assert_eq!(Reply::Busy.line(), b"busy\n");
    }

    #[test]
    fn parsing_trims_whitespace_and_rejects_the_rest() {
        assert_eq!(Request::parse(b"  show \r\n"), Some(Request::Show));
        assert_eq!(Reply::parse(b"\tbusy\r\n"), Some(Reply::Busy));
        for bad in [
            &b""[..],
            b"\n",
            b"Show\n",
            b"shows\n",
            b"busy\n",
            b"show now\n",
        ] {
            assert_eq!(Request::parse(bad), None, "{bad:?}");
        }
        for bad in [&b""[..], b"\n", b"Busy\n", b"show\n", b"close\n"] {
            assert_eq!(Reply::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_pipe_name_carries_the_root_tag() {
        let root = Path::new("/home/player/.demo");
        assert_eq!(
            pipe_name(root),
            format!(r"\\.\pipe\equilauncher-{}", root_tag(root))
        );
        assert_eq!(root_tag(root).len(), 16);
    }

    #[cfg(unix)]
    mod unix {
        use super::*;

        #[test]
        fn a_short_root_keeps_the_socket_in_the_root() {
            let root = Path::new("/home/player/.demo");
            let runtime = Path::new("/run/user/1000");
            assert_eq!(
                socket_path(root, runtime),
                Path::new("/home/player/.demo/launcher.sock")
            );
        }

        #[test]
        fn the_limit_is_103_bytes() {
            let runtime = Path::new("/run/user/1000");
            let pad = MAX_SOCKET_PATH_BYTES - "/launcher.sock".len();
            let fits = PathBuf::from(format!("/{}", "a".repeat(pad - 1)));
            assert_eq!(socket_path(&fits, runtime).as_os_str().len(), 103);
            assert!(socket_path(&fits, runtime).starts_with(&fits));
            let over = PathBuf::from(format!("/{}", "a".repeat(pad)));
            assert!(socket_path(&over, runtime).starts_with(runtime));
        }

        fn mode(path: &Path) -> u32 {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(path).unwrap().permissions().mode() & 0o777
        }

        fn set_mode(path: &Path, mode: u32) {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }

        /// A root, a runtime dir and the fallback socket path for them.
        fn fallback() -> (tempfile::TempDir, PathBuf, PathBuf) {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("r".repeat(120));
            fs::create_dir(&root).unwrap();
            let runtime = tmp.path().join("run");
            fs::create_dir(&runtime).unwrap();
            let socket = socket_path(&root, &runtime);
            assert!(!socket.starts_with(&root));
            (tmp, root, socket)
        }

        #[test]
        fn prepare_makes_a_private_dir_and_accepts_it_again() {
            let (_tmp, root, socket) = fallback();
            let dir = socket.parent().unwrap();
            prepare_socket_dir(&root, &socket).unwrap();
            assert_eq!(mode(dir), 0o700);
            prepare_socket_dir(&root, &socket).unwrap();
            check_socket_dir(&root, &socket).unwrap();
        }

        #[test]
        fn prepare_does_not_create_a_missing_runtime_dir() {
            let (tmp, root, _) = fallback();
            let socket = socket_path(&root, &tmp.path().join("absent"));
            let error = prepare_socket_dir(&root, &socket).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
        }

        #[test]
        fn check_rejects_an_open_dir() {
            let (_tmp, root, socket) = fallback();
            let dir = socket.parent().unwrap();
            prepare_socket_dir(&root, &socket).unwrap();
            for open in [0o755, 0o707, 0o770, 0o777] {
                set_mode(dir, open);
                let error = check_socket_dir(&root, &socket).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{open:o}");
                assert!(error.to_string().contains(&dir.display().to_string()));
                // Preparing does not repair a dir it did not make.
                let error = prepare_socket_dir(&root, &socket).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{open:o}");
            }
            set_mode(dir, 0o700);
            check_socket_dir(&root, &socket).unwrap();
        }

        #[test]
        fn check_rejects_a_link_to_a_private_dir() {
            let (tmp, root, socket) = fallback();
            let target = tmp.path().join("target");
            fs::DirBuilder::new().create(&target).unwrap();
            set_mode(&target, 0o700);
            std::os::unix::fs::symlink(&target, socket.parent().unwrap()).unwrap();
            for result in [
                check_socket_dir(&root, &socket),
                prepare_socket_dir(&root, &socket),
            ] {
                let error = result.unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            }
        }

        #[test]
        fn check_rejects_a_missing_dir() {
            let (_tmp, root, socket) = fallback();
            let error = check_socket_dir(&root, &socket).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
        }

        #[test]
        fn check_rejects_a_file_in_place_of_the_dir() {
            let (_tmp, root, socket) = fallback();
            fs::write(socket.parent().unwrap(), b"").unwrap();
            let error = check_socket_dir(&root, &socket).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }

        #[test]
        fn a_socket_in_the_root_needs_no_dir() {
            let tmp = tempfile::tempdir().unwrap();
            let socket = socket_path(tmp.path(), Path::new("/nonexistent"));
            assert_eq!(socket, tmp.path().join(SOCKET_FILE));
            check_socket_dir(tmp.path(), &socket).unwrap();
            prepare_socket_dir(tmp.path(), &socket).unwrap();
            // Not even the root has to exist for the check.
            let gone = tmp.path().join("gone");
            check_socket_dir(&gone, &gone.join(SOCKET_FILE)).unwrap();
        }

        #[test]
        fn a_long_root_uses_a_tagged_dir_under_the_runtime_dir() {
            let root = PathBuf::from(format!("/home/{}", "x".repeat(120)));
            let runtime = Path::new("/run/user/1000");
            let path = socket_path(&root, runtime);
            assert_eq!(path.file_name().unwrap(), SOCKET_FILE);
            let dir = path.parent().unwrap();
            assert_eq!(dir.parent(), Some(runtime));
            let tag = dir
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .strip_prefix("equilauncher-")
                .unwrap();
            assert_eq!(tag.len(), 16);
            assert!(tag.bytes().all(|b| b.is_ascii_hexdigit()));
            assert_eq!(tag, root_tag(&root));
        }

        #[test]
        fn roots_differ_and_one_root_is_stable() {
            let runtime = Path::new("/run/user/1000");
            let a = PathBuf::from(format!("/home/{}/a", "x".repeat(120)));
            let b = PathBuf::from(format!("/home/{}/b", "x".repeat(120)));
            assert_ne!(socket_path(&a, runtime), socket_path(&b, runtime));
            assert_eq!(socket_path(&a, runtime), socket_path(&a, runtime));
        }
    }
}
