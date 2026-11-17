//! A signed pointer to an immutable object (a manifest or a release manifest).

use serde::{Deserialize, Serialize};

use crate::hash::{Blake3Hash, hash_bytes};
use crate::manifest::ObjectRef;
use crate::sign::{PublicKey, SecretKey, SignError, Signature, verify};
use crate::{FORMAT_VERSION, FormatError, encode_json, parse_json};

#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    #[error("size mismatch: expected {expected} bytes, got {actual}")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("BLAKE3 hash mismatch")]
    HashMismatch,
    #[error(transparent)]
    Signature(#[from] SignError),
}

/// `hash` and `size` describe the target bytes; `signature` is Ed25519 over
/// exactly those bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedRef {
    pub format: u32,
    pub hash: Blake3Hash,
    pub size: u64,
    pub signature: Signature,
}

impl SignedRef {
    pub fn create(target: &[u8], key: &SecretKey) -> Self {
        Self {
            format: FORMAT_VERSION,
            hash: hash_bytes(target),
            size: target.len() as u64,
            signature: key.sign(target),
        }
    }

    /// Checks size, then hash, then the signature against `trusted`.
    pub fn open(&self, target: &[u8], trusted: &[PublicKey]) -> Result<(), VerifyError> {
        check_object(target, self.size, &self.hash)?;
        verify(target, &self.signature, trusted)?;
        Ok(())
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, FormatError> {
        parse_json(bytes)
    }

    pub fn to_json(&self) -> Vec<u8> {
        encode_json(self)
    }
}

/// Checks downloaded object bytes against the size and hash that name them.
pub fn verify_object(bytes: &[u8], expected: &ObjectRef) -> Result<(), VerifyError> {
    check_object(bytes, expected.size, &expected.hash)
}

fn check_object(bytes: &[u8], size: u64, hash: &Blake3Hash) -> Result<(), VerifyError> {
    let actual = bytes.len() as u64;
    if actual != size {
        return Err(VerifyError::SizeMismatch {
            expected: size,
            actual,
        });
    }
    if hash_bytes(bytes) != *hash {
        return Err(VerifyError::HashMismatch);
    }
    Ok(())
}
