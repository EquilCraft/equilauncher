//! BLAKE3 file hashing.

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::str::FromStr;

use serde::de;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A BLAKE3 digest, text form is 64 lowercase hex characters.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Blake3Hash(pub [u8; 32]);

/// Error parsing a [`Blake3Hash`] from text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HashParseError {
    #[error("hash must be 64 hex characters, got {0}")]
    Length(usize),
    #[error("hash must be lowercase hex")]
    InvalidChar,
}

impl Blake3Hash {
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Blake3Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Blake3Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Blake3Hash({self})")
    }
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

impl FromStr for Blake3Hash {
    type Err = HashParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = s.as_bytes();
        if bytes.len() != 64 {
            return Err(HashParseError::Length(bytes.len()));
        }
        let mut out = [0u8; 32];
        let (pairs, _) = bytes.as_chunks::<2>();
        for (dst, [hi, lo]) in out.iter_mut().zip(pairs) {
            let (Some(hi), Some(lo)) = (nibble(*hi), nibble(*lo)) else {
                return Err(HashParseError::InvalidChar);
            };
            *dst = (hi << 4) | lo;
        }
        Ok(Blake3Hash(out))
    }
}

impl Serialize for Blake3Hash {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Blake3Hash {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(de::Error::custom)
    }
}

/// Streaming hasher that also counts the bytes it has seen.
#[derive(Default)]
pub struct Hasher {
    inner: blake3::Hasher,
    len: u64,
}

impl Hasher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
        self.len += data.len() as u64;
    }

    pub fn finalize(self) -> (Blake3Hash, u64) {
        (Blake3Hash(*self.inner.finalize().as_bytes()), self.len)
    }
}

pub fn hash_bytes(data: &[u8]) -> Blake3Hash {
    Blake3Hash(*blake3::hash(data).as_bytes())
}

pub fn hash_reader(mut reader: impl Read) -> io::Result<(Blake3Hash, u64)> {
    let mut hasher = Hasher::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(hasher.finalize())
}

/// Hashes a file, memory-mapped and spread over the rayon pool for large inputs.
pub fn hash_file(path: &Path) -> io::Result<(Blake3Hash, u64)> {
    let len = File::open(path)?.metadata()?.len();
    let mut hasher = blake3::Hasher::new();
    hasher.update_mmap_rayon(path)?;
    Ok((Blake3Hash(*hasher.finalize().as_bytes()), len))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";

    #[test]
    fn empty_input_known_digest() {
        assert_eq!(hash_bytes(b"").to_string(), EMPTY);
        let (h, n) = Hasher::new().finalize();
        assert_eq!((h.to_string().as_str(), n), (EMPTY, 0));
    }

    #[test]
    fn streaming_equals_one_shot_equals_file() {
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let one_shot = hash_bytes(&data);

        let mut hasher = Hasher::new();
        for chunk in data.chunks(7919) {
            hasher.update(chunk);
        }
        assert_eq!(hasher.finalize(), (one_shot, data.len() as u64));

        assert_eq!(
            hash_reader(&data[..]).unwrap(),
            (one_shot, data.len() as u64)
        );

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.bin");
        std::fs::write(&path, &data).unwrap();
        assert_eq!(hash_file(&path).unwrap(), (one_shot, data.len() as u64));
    }

    #[test]
    fn empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty");
        std::fs::write(&path, b"").unwrap();
        let (h, n) = hash_file(&path).unwrap();
        assert_eq!((h.to_string().as_str(), n), (EMPTY, 0));
    }

    #[test]
    fn missing_file_is_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(hash_file(&dir.path().join("nope")).is_err());
    }

    #[test]
    fn hex_round_trip() {
        let h: Blake3Hash = EMPTY.parse().unwrap();
        assert_eq!(h, hash_bytes(b""));
        assert_eq!(h.to_string(), EMPTY);
    }

    #[test]
    fn bad_hex_rejected() {
        assert_eq!("".parse::<Blake3Hash>(), Err(HashParseError::Length(0)));
        assert_eq!(
            EMPTY[..63].parse::<Blake3Hash>(),
            Err(HashParseError::Length(63))
        );
        assert_eq!(
            format!("{EMPTY}0").parse::<Blake3Hash>(),
            Err(HashParseError::Length(65))
        );
        assert_eq!(
            EMPTY.to_uppercase().parse::<Blake3Hash>(),
            Err(HashParseError::InvalidChar)
        );
        let bad = format!("g{}", &EMPTY[1..]);
        assert_eq!(bad.parse::<Blake3Hash>(), Err(HashParseError::InvalidChar));
        // Multi-byte characters must not panic or slip through.
        let wide = "é".repeat(32);
        assert!(wide.parse::<Blake3Hash>().is_err());
    }

    #[test]
    fn serde_round_trip() {
        let h = hash_bytes(b"abc");
        let json = serde_json::to_string(&h).unwrap();
        assert_eq!(json, format!("\"{h}\""));
        assert_eq!(serde_json::from_str::<Blake3Hash>(&json).unwrap(), h);
        assert!(serde_json::from_str::<Blake3Hash>("\"abc\"").is_err());
        assert!(serde_json::from_str::<Blake3Hash>("5").is_err());
    }

    #[test]
    fn ordering_follows_bytes() {
        let a = Blake3Hash([0; 32]);
        let mut b = [0u8; 32];
        b[31] = 1;
        assert!(a < Blake3Hash(b));
    }
}
