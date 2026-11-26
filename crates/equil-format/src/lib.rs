//! Wire and storage formats shared by the launcher, the publisher and the prestarter.

pub mod assets;
pub mod channel;
pub mod contacts;
pub mod hash;
pub mod install;
pub mod manifest;
pub mod paths;
pub mod placeholder;
pub mod platform;
pub mod profile;
pub mod project;
pub mod release;
pub mod sign;
pub mod signed_ref;
pub mod storage;

use serde::Serialize;
use serde::de::DeserializeOwned;

/// The only `format` number this crate reads and writes.
pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("unsupported format version {0}, expected {FORMAT_VERSION}")]
    UnsupportedFormat(u32),
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid TOML: {0}")]
    Toml(#[from] toml::de::Error),
}

/// Parses a versioned JSON document. The `format` number is checked before the
/// rest, so a future format is reported as such and not as a field error.
pub(crate) fn parse_json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, FormatError> {
    #[derive(serde::Deserialize)]
    struct Header {
        format: u32,
    }
    let header: Header = serde_json::from_slice(bytes)?;
    if header.format != FORMAT_VERSION {
        return Err(FormatError::UnsupportedFormat(header.format));
    }
    Ok(serde_json::from_slice(bytes)?)
}

/// Compact JSON in struct field order.
pub(crate) fn encode_json<T: Serialize>(value: &T) -> Vec<u8> {
    // Format types hold only strings, numbers and string-keyed maps, which
    // serde_json always serializes.
    #[allow(clippy::expect_used)]
    serde_json::to_vec(value).expect("format types always serialize to JSON")
}

pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}
