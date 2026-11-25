//! What the demo build keeps of its backend: `<data>/demo.json` with the URL
//! and the pinned signing key, the key comparison and the URL check.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use equil_core::data_dir::Layout;
use equil_format::sign::{PublicKey, SignError};
use serde::{Deserialize, Serialize};
use url::Url;

const DEMO_FILE: &str = "demo.json";

/// The backend and the key the demo build trusts, written on the first
/// successful connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoConfig {
    pub backend_url: Url,
    pub public_key: PublicKey,
}

/// Where the demo's backend is kept.
pub fn demo_path(layout: &Layout) -> PathBuf {
    layout.root().join(DEMO_FILE)
}

/// `demo.json` could not be read, decoded or written.
#[derive(Debug)]
pub enum DemoFileError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Decode {
        path: PathBuf,
        source: serde_json::Error,
    },
}

impl fmt::Display for DemoFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Decode { path, source } => {
                write!(f, "{} is unreadable: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for DemoFileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Decode { source, .. } => Some(source),
        }
    }
}

/// Reads `demo.json`. A missing file is `None`: the demo was never connected.
pub fn load(path: &Path) -> Result<Option<DemoConfig>, DemoFileError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(DemoFileError::Io {
                path: path.to_owned(),
                source,
            });
        }
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|source| DemoFileError::Decode {
            path: path.to_owned(),
            source,
        })
}

/// Writes `demo.json` through a temp file, so a crash never leaves half of it.
pub fn save(path: &Path, config: &DemoConfig) -> Result<(), DemoFileError> {
    let io_error = |source| DemoFileError::Io {
        path: path.to_owned(),
        source,
    };
    let bytes = serde_json::to_vec_pretty(config).map_err(|source| DemoFileError::Decode {
        path: path.to_owned(),
        source,
    })?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, bytes).map_err(io_error)?;
    fs::rename(&temp, path).map_err(|source| {
        let _ = fs::remove_file(&temp);
        io_error(source)
    })
}

/// What the key the backend reports means for the pinned one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyCheck {
    /// Nothing is pinned yet: this key is the one to pin.
    Pin(PublicKey),
    /// The pinned key: go on.
    Trusted,
    /// Another key than the pinned one.
    Changed {
        pinned: PublicKey,
        reported: PublicKey,
    },
}

/// The backend's `/meta` has no usable key.
#[derive(Debug, PartialEq, Eq)]
pub enum KeyProblem {
    Missing,
    Invalid(String),
}

impl fmt::Display for KeyProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => f.write_str("the backend reports no public_key"),
            Self::Invalid(reason) => write!(f, "the backend's public_key is invalid: {reason}"),
        }
    }
}

/// Compares the key `/meta` reports with the pinned one, if any.
pub fn check_key(
    pinned: Option<&PublicKey>,
    reported: Option<&str>,
) -> Result<KeyCheck, KeyProblem> {
    let text = reported.ok_or(KeyProblem::Missing)?;
    let reported: PublicKey = text
        .parse()
        .map_err(|error: SignError| KeyProblem::Invalid(error.to_string()))?;
    Ok(match pinned {
        None => KeyCheck::Pin(reported),
        Some(pinned) if *pinned == reported => KeyCheck::Trusted,
        Some(pinned) => KeyCheck::Changed {
            pinned: *pinned,
            reported,
        },
    })
}

/// The technical text of the key-changed error: both keys and the file to
/// delete.
pub fn key_changed_details(pinned: &PublicKey, reported: &PublicKey, path: &Path) -> String {
    format!(
        "pinned key: {pinned}\nbackend key: {reported}\nsettings file: {}",
        path.display()
    )
}

/// The text of the URL field is not an http(s) address.
#[derive(Debug, PartialEq, Eq)]
pub struct InvalidUrl;

/// The backend address typed by the player: an `http` or `https` URL with a
/// host.
pub fn parse_backend_url(text: &str) -> Result<Url, InvalidUrl> {
    let url = Url::parse(text.trim()).map_err(|_| InvalidUrl)?;
    let web = matches!(url.scheme(), "http" | "https");
    if web && url.host().is_some() {
        Ok(url)
    } else {
        Err(InvalidUrl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> PublicKey {
        PublicKey([byte; 32])
    }

    fn config() -> DemoConfig {
        DemoConfig {
            backend_url: "http://127.0.0.1:8080/".parse().unwrap(),
            public_key: key(7),
        }
    }

    #[test]
    fn demo_json_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DEMO_FILE);
        assert_eq!(load(&path).unwrap(), None);
        save(&path, &config()).unwrap();
        assert_eq!(load(&path).unwrap(), Some(config()));
        // No temp file stays behind.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn demo_json_has_the_two_documented_fields() {
        let text = serde_json::to_string(&config()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["backend_url"], "http://127.0.0.1:8080/");
        assert_eq!(value["public_key"], key(7).to_string());
        assert_eq!(value.as_object().unwrap().len(), 2);
    }

    #[test]
    fn a_broken_demo_json_is_an_error_not_a_fresh_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DEMO_FILE);
        fs::write(&path, "{").unwrap();
        assert!(matches!(load(&path), Err(DemoFileError::Decode { .. })));
    }

    #[test]
    fn no_pinned_key_pins_the_reported_one() {
        let reported = key(1).to_string();
        assert_eq!(check_key(None, Some(&reported)), Ok(KeyCheck::Pin(key(1))));
    }

    #[test]
    fn the_pinned_key_goes_on_and_another_one_is_a_change() {
        let reported = key(1).to_string();
        assert_eq!(
            check_key(Some(&key(1)), Some(&reported)),
            Ok(KeyCheck::Trusted)
        );
        assert_eq!(
            check_key(Some(&key(2)), Some(&reported)),
            Ok(KeyCheck::Changed {
                pinned: key(2),
                reported: key(1)
            })
        );
    }

    #[test]
    fn a_missing_or_unreadable_key_is_a_problem() {
        assert_eq!(check_key(None, None), Err(KeyProblem::Missing));
        assert_eq!(check_key(Some(&key(1)), None), Err(KeyProblem::Missing));
        assert!(matches!(
            check_key(None, Some("not a key")),
            Err(KeyProblem::Invalid(_))
        ));
    }

    #[test]
    fn the_key_change_lists_both_keys_and_the_file() {
        let text = key_changed_details(&key(1), &key(2), Path::new("/data/demo.json"));
        assert!(text.contains(&key(1).to_string()));
        assert!(text.contains(&key(2).to_string()));
        assert!(text.contains("/data/demo.json"));
    }

    #[test]
    fn only_http_addresses_with_a_host_are_accepted() {
        for good in [
            "http://127.0.0.1:8080/",
            " https://example.org/api ",
            "http://localhost",
        ] {
            assert!(parse_backend_url(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "127.0.0.1:8080",
            "localhost:8080",
            "ftp://example.org/",
            "file:///x",
            "http://",
            "mailto:a@b.example",
            "not a url",
        ] {
            assert_eq!(parse_backend_url(bad), Err(InvalidUrl), "{bad}");
        }
    }
}
