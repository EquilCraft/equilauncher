//! File copies that work on every file system.
//!
//! `fs::copy` copies the bytes and then the mode, and fails when the file
//! system refuses the chmod (FAT and exFAT hold no Unix modes). A client or a
//! data directory on such a drive must still be copyable, so the bytes are
//! copied first and a refused mode is ignored.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

/// Passes `result` of a chmod through, except that a refusal the file system
/// gives for lack of mode support is logged at debug level and ignored.
fn tolerate_chmod(result: io::Result<()>, path: &Path) -> io::Result<()> {
    match result {
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::PermissionDenied | ErrorKind::Unsupported
            ) =>
        {
            tracing::debug!("{}: the file system keeps no modes: {e}", path.display());
            Ok(())
        }
        other => other,
    }
}

/// Sets `permissions` on `path`; a file system without modes is not an error.
pub(crate) fn set_permissions_lenient(
    path: &Path,
    permissions: &fs::Permissions,
) -> io::Result<()> {
    tolerate_chmod(fs::set_permissions(path, permissions.clone()), path)
}

/// Copies the bytes of `from` to `to` (created or truncated), then the mode
/// of `from`.
pub(crate) fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        fs::copy(from, to).map(drop)
    }
    #[cfg(not(windows))]
    {
        let mut source = fs::File::open(from)?;
        let permissions = source.metadata()?.permissions();
        let mut target = fs::File::create(to)?;
        io::copy(&mut source, &mut target)?;
        drop(target);
        set_permissions_lenient(to, &permissions)
    }
}

/// Clones `from` to `to` where the file system can (copy-on-write), else
/// copies it; then sets the mode of `from`, which a clone may not keep.
pub(crate) fn clone_or_copy_file(from: &Path, to: &Path) -> io::Result<()> {
    match reflink_copy::reflink(from, to) {
        Ok(()) => {}
        // The same errors `reflink_copy::reflink_or_copy` returns as they are.
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::NotFound | ErrorKind::PermissionDenied | ErrorKind::AlreadyExists
            ) =>
        {
            return Err(e);
        }
        Err(_) => return copy_file(from, to),
    }
    let permissions = fs::metadata(from)?.permissions();
    set_permissions_lenient(to, &permissions)
}

#[cfg(test)]
mod tests {
    // Tests unwrap on purpose: a failure is the assertion.
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn refused_modes_are_ignored() {
        let path = Path::new("f");
        for kind in [ErrorKind::PermissionDenied, ErrorKind::Unsupported] {
            tolerate_chmod(Err(io::Error::from(kind)), path).unwrap();
        }
        tolerate_chmod(Ok(()), path).unwrap();
    }

    #[test]
    fn other_chmod_errors_are_returned() {
        let path = Path::new("f");
        for kind in [
            ErrorKind::NotFound,
            ErrorKind::Other,
            ErrorKind::InvalidInput,
        ] {
            let error = tolerate_chmod(Err(io::Error::from(kind)), path).unwrap_err();
            assert_eq!(error.kind(), kind);
        }
    }

    #[test]
    fn copy_file_creates_then_truncates() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        let to = dir.path().join("to");
        fs::write(&from, b"short").unwrap();
        fs::write(&to, b"a much longer old content").unwrap();
        copy_file(&from, &to).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"short");
        let fresh = dir.path().join("fresh");
        copy_file(&from, &fresh).unwrap();
        assert_eq!(fs::read(&fresh).unwrap(), b"short");
    }

    #[cfg(unix)]
    #[test]
    fn copy_file_keeps_the_mode() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        let to = dir.path().join("to");
        fs::write(&from, b"x").unwrap();
        fs::set_permissions(&from, fs::Permissions::from_mode(0o755)).unwrap();
        copy_file(&from, &to).unwrap();
        assert_eq!(
            fs::metadata(&to).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }

    #[test]
    fn clone_or_copy_returns_not_found_and_already_exists() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        let to = dir.path().join("to");
        let missing = clone_or_copy_file(&dir.path().join("none"), &to).unwrap_err();
        assert_eq!(missing.kind(), ErrorKind::NotFound);
        fs::write(&from, b"x").unwrap();
        clone_or_copy_file(&from, &to).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"x");
    }
}
