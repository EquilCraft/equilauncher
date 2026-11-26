//! `<data>/launcher.toml`: what this machine has learned about itself.
//! Today one key, `secret_store`: `"file"` skips the OS secret store, `"os"`
//! tries it on every start. The first probe writes whichever it found, so
//! only that very first probe can switch a machine to the file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::atomic::write_atomic;

const FILE_NAME: &str = "launcher.toml";
const KEY: &str = "secret_store";

/// The value of `secret_store`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SecretStorePref {
    /// No file or no key: probe, and remember the result.
    Unset,
    /// Never touch the OS store.
    File,
    /// Always probe; never write the file again.
    Os,
}

pub(super) fn path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// Reads the preference. A file that cannot be used is a warning naming it,
/// and counts as `"os"`: the player's file is never rewritten over a typo.
pub(super) fn read_pref(dir: &Path) -> SecretStorePref {
    let path = path(dir);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return SecretStorePref::Unset,
        Err(e) => return unusable(&path, &e),
    };
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(e) => return unusable(&path, &e),
    };
    match table.get(KEY) {
        None => SecretStorePref::Unset,
        Some(toml::Value::String(value)) if value == "file" => SecretStorePref::File,
        Some(toml::Value::String(value)) if value == "os" => SecretStorePref::Os,
        Some(other) => unusable(
            &path,
            &format_args!("{KEY} must be \"file\" or \"os\", found {other}"),
        ),
    }
}

fn unusable(path: &Path, why: &dyn std::fmt::Display) -> SecretStorePref {
    tracing::warn!(
        "{} cannot be used ({why}); trying the OS secret store",
        path.display()
    );
    SecretStorePref::Os
}

/// Records `secret_store = "file"` or `"os"`, keeping other keys. Only warns
/// on failure. `Unset` has nothing to record and does nothing. Call it only
/// after [`read_pref`] returned [`SecretStorePref::Unset`].
pub(super) fn remember(dir: &Path, pref: SecretStorePref) {
    let value = match pref {
        SecretStorePref::Unset => return,
        SecretStorePref::File => "file",
        SecretStorePref::Os => "os",
    };
    let path = path(dir);
    let mut table = match fs::read_to_string(&path) {
        Ok(text) => match text.parse::<toml::Table>() {
            Ok(table) => table,
            // Not ours to overwrite.
            Err(e) => {
                tracing::warn!("cannot parse {}: {e}", path.display());
                return;
            }
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => toml::Table::new(),
        Err(e) => {
            tracing::warn!("cannot read {}: {e}", path.display());
            return;
        }
    };
    table.insert(KEY.to_owned(), toml::Value::String(value.to_owned()));
    let text = match toml::to_string(&table) {
        Ok(text) => text,
        Err(e) => {
            tracing::warn!("cannot encode {}: {e}", path.display());
            return;
        }
    };
    if let Err(e) = write_atomic(&path, text.as_bytes(), false) {
        tracing::warn!(
            "cannot remember the secret store in {}: {e}",
            path.display()
        );
    }
}
