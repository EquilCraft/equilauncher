//! How `KeyringStore` writes a value into the Windows Credential Manager.
//!
//! A credential blob holds at most 2560 bytes. keyring's `set_password` stores
//! the UTF-16LE of the text there, so a value fits up to 1280 UTF-16 code
//! units, which is 1280 ASCII characters. This module stores `MARKER` plus the
//! UTF-8 of the value through keyring's byte API instead: 2558 ASCII
//! characters fit, twice as many.
//!
//! Values written by 1.0.0 are plain UTF-16LE and must still be read. The
//! marker tells the two apart: it is the UTF-16LE of U+DC00, a low surrogate.
//! A valid UTF-16 string never starts with a low surrogate, so a legacy value
//! never begins with the marker and a marked value is never read as legacy.

use super::{Result, SecretError};

/// The UTF-16LE of the lone low surrogate U+DC00.
pub(super) const MARKER: [u8; 2] = [0x00, 0xDC];

/// `MARKER`, then the UTF-8 of `value`.
pub(super) fn encode(value: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(MARKER.len() + value.len());
    bytes.extend_from_slice(&MARKER);
    bytes.extend_from_slice(value.as_bytes());
    bytes
}

/// A marked blob is UTF-8 after the marker; any other blob is the legacy
/// UTF-16LE of 1.0.0. The error never quotes the bytes.
pub(super) fn decode(bytes: &[u8]) -> Result<String> {
    if let Some(rest) = bytes.strip_prefix(&MARKER) {
        return String::from_utf8(rest.to_vec()).map_err(|_| {
            SecretError::Corrupt(
                "the Credential Manager holds a marked value that is not valid UTF-8".to_owned(),
            )
        });
    }
    if !bytes.len().is_multiple_of(2) {
        return Err(SecretError::Corrupt(
            "the Credential Manager holds an unmarked value of odd length".to_owned(),
        ));
    }
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    String::from_utf16(&units).map_err(|_| {
        SecretError::Corrupt(
            "the Credential Manager holds an unmarked value that is not valid UTF-16".to_owned(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The most bytes a Credential Manager blob holds.
    const BLOB_LIMIT: usize = 2560;

    fn utf16le(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn round_trips() {
        for value in ["", "refresh-abc", "токен-обновления", "key \u{1F511}"] {
            let bytes = encode(value);
            assert!(bytes.starts_with(&MARKER), "{value}");
            assert_eq!(decode(&bytes).unwrap(), value);
        }
    }

    #[test]
    fn reads_legacy_utf16() {
        for value in ["refresh-abc", "ab", "\u{1F511}", "токен"] {
            assert_eq!(decode(&utf16le(value)).unwrap(), value);
        }
        assert_eq!(decode(&[]).unwrap(), "");
    }

    #[test]
    fn legacy_never_looks_marked() {
        for value in [
            "",
            "a",
            "refresh",
            "токен",
            "\u{FFFF}",
            "\u{10000}",
            "\u{D7FF}",
            "\u{E000}",
        ] {
            assert!(!utf16le(value).starts_with(&MARKER), "{value:?}");
        }
    }

    #[test]
    fn sizes() {
        assert_eq!(encode(&"a".repeat(2558)).len(), BLOB_LIMIT);
        assert_eq!(encode(&"a".repeat(2559)).len(), BLOB_LIMIT + 1);
        assert_eq!(utf16le(&"a".repeat(1280)).len(), BLOB_LIMIT);
        assert_eq!(utf16le(&"a".repeat(1281)).len(), BLOB_LIMIT + 2);
        let token = "a".repeat(2000);
        assert_eq!(utf16le(&token).len(), 4000);
        assert_eq!(encode(&token).len(), 2002);
    }

    #[test]
    fn corrupt_blobs() {
        let mut marked = MARKER.to_vec();
        marked.extend_from_slice(b"secret-token");
        marked.push(0xFF);
        for blob in [vec![0x61, 0x00, 0x62], vec![0x00, 0xD8], marked] {
            let err = decode(&blob).unwrap_err();
            assert!(matches!(err, SecretError::Corrupt(_)));
            let message = err.to_string();
            assert!(message.contains("Credential Manager"), "{message}");
            assert!(!message.contains("secrets file"), "{message}");
            assert!(!message.contains("secret-token"), "{message}");
            assert!(!format!("{err:?}").contains("secret-token"));
        }
    }
}
