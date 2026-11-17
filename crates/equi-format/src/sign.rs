//! Ed25519 signing and verification with a compiled-in trusted key list.

use std::fmt;
use std::str::FromStr;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{SigningKey, VerifyingKey};
use serde::de;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum SignError {
    #[error("random number generator failed: {0}")]
    Random(getrandom::Error),
    #[error("invalid base64")]
    Base64,
    #[error("key must be {expected} bytes, got {actual}")]
    Length { expected: usize, actual: usize },
    #[error("signing key is not trusted")]
    UntrustedKey,
    #[error("signature does not match")]
    BadSignature,
}

fn decode_exact<const N: usize>(s: &str) -> Result<[u8; N], SignError> {
    let bytes = STANDARD.decode(s).map_err(|_| SignError::Base64)?;
    let actual = bytes.len();
    bytes.try_into().map_err(|_| SignError::Length {
        expected: N,
        actual,
    })
}

/// An Ed25519 public key, text form is standard base64.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicKey(pub [u8; 32]);

impl PublicKey {
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&STANDARD.encode(self.0))
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({self})")
    }
}

impl FromStr for PublicKey {
    type Err = SignError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        decode_exact::<32>(s).map(PublicKey)
    }
}

impl Serialize for PublicKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PublicKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(de::Error::custom)
    }
}

/// An Ed25519 secret key (32-byte seed). Never printed.
#[derive(Clone)]
pub struct SecretKey(SigningKey);

impl SecretKey {
    pub fn generate() -> Result<Self, SignError> {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(SignError::Random)?;
        Ok(Self(SigningKey::from_bytes(&seed)))
    }

    /// Parses the base64 of the 32-byte seed.
    pub fn from_base64(s: &str) -> Result<Self, SignError> {
        let seed = decode_exact::<32>(s.trim())?;
        Ok(Self(SigningKey::from_bytes(&seed)))
    }

    pub fn to_base64(&self) -> String {
        STANDARD.encode(self.0.to_bytes())
    }

    pub fn public_key(&self) -> PublicKey {
        PublicKey(self.0.verifying_key().to_bytes())
    }

    pub fn sign(&self, msg: &[u8]) -> Signature {
        use ed25519_dalek::Signer;
        Signature {
            public_key: self.public_key(),
            signature: self.0.sign(msg).to_bytes(),
        }
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(***)")
    }
}

/// A signature together with the public key that claims to have made it.
#[derive(Clone, PartialEq, Eq)]
pub struct Signature {
    pub public_key: PublicKey,
    pub signature: [u8; 64],
}

impl fmt::Debug for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Signature")
            .field("public_key", &self.public_key)
            .field("signature", &STANDARD.encode(self.signature))
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
struct SignatureRepr {
    public_key: PublicKey,
    signature: String,
}

impl Serialize for Signature {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SignatureRepr {
            public_key: self.public_key,
            signature: STANDARD.encode(self.signature),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Signature {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let repr = SignatureRepr::deserialize(deserializer)?;
        let signature = decode_exact::<64>(&repr.signature).map_err(de::Error::custom)?;
        Ok(Signature {
            public_key: repr.public_key,
            signature,
        })
    }
}

/// Checks `sig` over `msg`, accepting only keys from `trusted`.
pub fn verify(msg: &[u8], sig: &Signature, trusted: &[PublicKey]) -> Result<(), SignError> {
    if !trusted.contains(&sig.public_key) {
        return Err(SignError::UntrustedKey);
    }
    let key =
        VerifyingKey::from_bytes(sig.public_key.as_bytes()).map_err(|_| SignError::BadSignature)?;
    let signature = ed25519_dalek::Signature::from_bytes(&sig.signature);
    key.verify_strict(msg, &signature)
        .map_err(|_| SignError::BadSignature)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SecretKey {
        SecretKey::from_base64(&STANDARD.encode([7u8; 32])).unwrap()
    }

    #[test]
    fn sign_verify_round_trip() {
        let sk = key();
        let sig = sk.sign(b"hello");
        assert_eq!(sig.public_key, sk.public_key());
        verify(b"hello", &sig, &[sk.public_key()]).unwrap();
    }

    #[test]
    fn generated_keys_work_and_differ() {
        let a = SecretKey::generate().unwrap();
        let b = SecretKey::generate().unwrap();
        assert_ne!(a.public_key(), b.public_key());
        let sig = a.sign(b"m");
        verify(b"m", &sig, &[a.public_key(), b.public_key()]).unwrap();
    }

    #[test]
    fn flipped_message_byte_is_bad_signature() {
        let sk = key();
        let sig = sk.sign(b"hello");
        assert!(matches!(
            verify(b"hellp", &sig, &[sk.public_key()]),
            Err(SignError::BadSignature)
        ));
    }

    #[test]
    fn flipped_signature_byte_is_bad_signature() {
        let sk = key();
        let mut sig = sk.sign(b"hello");
        sig.signature[0] ^= 1;
        assert!(matches!(
            verify(b"hello", &sig, &[sk.public_key()]),
            Err(SignError::BadSignature)
        ));
    }

    #[test]
    fn untrusted_key() {
        let sk = key();
        let other = SecretKey::generate().unwrap();
        let sig = sk.sign(b"hello");
        assert!(matches!(
            verify(b"hello", &sig, &[other.public_key()]),
            Err(SignError::UntrustedKey)
        ));
        assert!(matches!(
            verify(b"hello", &sig, &[]),
            Err(SignError::UntrustedKey)
        ));
    }

    #[test]
    fn key_text_round_trip() {
        let sk = key();
        let again = SecretKey::from_base64(&sk.to_base64()).unwrap();
        assert_eq!(again.public_key(), sk.public_key());
        assert_eq!(again.to_base64(), sk.to_base64());

        let pk = sk.public_key();
        assert_eq!(pk.to_string().parse::<PublicKey>().unwrap(), pk);
    }

    #[test]
    fn bad_key_text_rejected() {
        assert!(matches!(
            "not base64!".parse::<PublicKey>(),
            Err(SignError::Base64)
        ));
        assert!(matches!(
            STANDARD.encode([1u8; 31]).parse::<PublicKey>(),
            Err(SignError::Length {
                expected: 32,
                actual: 31
            })
        ));
        assert!(SecretKey::from_base64("").is_err());
    }

    #[test]
    fn secret_key_debug_is_redacted() {
        let sk = key();
        assert_eq!(format!("{sk:?}"), "SecretKey(***)");
    }

    #[test]
    fn signature_json_shape() {
        let sk = key();
        let sig = sk.sign(b"x");
        let json = serde_json::to_value(&sig).unwrap();
        assert_eq!(json["public_key"], sk.public_key().to_string());
        assert_eq!(json["signature"], STANDARD.encode(sig.signature));
        assert_eq!(json.as_object().unwrap().len(), 2);
        let back: Signature = serde_json::from_value(json).unwrap();
        assert_eq!(back, sig);
    }

    #[test]
    fn signature_json_rejects_wrong_length() {
        let sk = key();
        let json = serde_json::json!({
            "public_key": sk.public_key().to_string(),
            "signature": STANDARD.encode([0u8; 63]),
        });
        assert!(serde_json::from_value::<Signature>(json).is_err());
    }

    #[test]
    fn public_key_serde_is_string() {
        let pk = key().public_key();
        let json = serde_json::to_string(&pk).unwrap();
        assert_eq!(json, format!("\"{pk}\""));
        assert_eq!(serde_json::from_str::<PublicKey>(&json).unwrap(), pk);
    }
}
