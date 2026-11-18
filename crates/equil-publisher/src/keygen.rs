//! Signing key files: generation and loading.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use equil_format::sign::{PublicKey, SecretKey, SignError};

/// Environment variable that holds the base64 seed when no key file is given.
pub const SIGNING_KEY_ENV: &str = "EQUIL_SIGNING_KEY";

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("{} already exists, refusing to overwrite it", .0.display())]
    Exists(PathBuf),
    #[error("cannot write key file {}: {source}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("cannot read key file {}: {source}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("invalid signing key: {0}")]
    Invalid(#[from] SignError),
    #[error("no signing key: pass --key-file or set {SIGNING_KEY_ENV}")]
    Missing,
}

/// Writes a fresh key as base64 seed plus a newline, readable by the owner
/// only on Unix. Never overwrites an existing file. Returns the public key.
pub fn generate_key_file(path: &Path) -> Result<PublicKey, KeyError> {
    let key = SecretKey::generate()?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let write_err = |source| KeyError::Write {
        path: path.to_owned(),
        source,
    };
    let mut file = options.open(path).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            KeyError::Exists(path.to_owned())
        } else {
            write_err(e)
        }
    })?;
    writeln!(file, "{}", key.to_base64()).map_err(write_err)?;
    Ok(key.public_key())
}

/// The key from `key_file`, else from `env_value`, else an error.
pub fn load_signing_key(
    key_file: Option<&Path>,
    env_value: Option<&str>,
) -> Result<SecretKey, KeyError> {
    if let Some(path) = key_file {
        let text = std::fs::read_to_string(path).map_err(|source| KeyError::Read {
            path: path.to_owned(),
            source,
        })?;
        return Ok(SecretKey::from_base64(&text)?);
    }
    match env_value {
        Some(text) => Ok(SecretKey::from_base64(text)?),
        None => Err(KeyError::Missing),
    }
}
