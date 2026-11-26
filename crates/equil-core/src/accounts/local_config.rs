//! `<data>/launcher.toml`: what this machine has learned about itself.
//! Today one key, `secret_store`: `"file"` skips the OS secret store, `"os"`
//! tries it on every start. The first working probe writes `"os"`; any failed
//! probe writes `"file"`, also over `"os"` or an invalid value, so the machine
//! stays on the file until the player writes `"os"` by hand.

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
    /// Probe at every start. A working probe leaves the file alone; a failed
    /// one replaces the value with `"file"`.
    Os,
}

pub(super) fn path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// Reads the preference. A file that cannot be used is a warning naming it,
/// and counts as `"os"`. A file that cannot be read or parsed is never
/// rewritten by [`remember`]; an invalid value may be, after a failed probe.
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
/// on failure. `Unset` has nothing to record and does nothing. It replaces an
/// existing `secret_store` value, and skips a file it cannot read or parse.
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
