//! What the push services' tokens are made of: key files, PEM keys, base64url and compact JWTs
//! signed with ring through [`opensecond_push::JwtSigner`].

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use opensecond_core::Clock;
use opensecond_push::{
    JwtSigner, SigningError, base64url_encode, encode_jwt_signing_input, parse_pkcs8_pem,
};
use ring::rand::SystemRandom;
use ring::signature::{
    ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, RSA_PKCS1_SHA256, RsaKeyPair,
};
use serde_json::Value;

/// Why a signed token could not be made.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum KeyError {
    /// The key's file could not be read.
    #[error("the key file could not be read")]
    Read(#[source] std::io::Error),
    /// The text is not a PEM `PRIVATE KEY` block (PKCS #8).
    #[error("not a PEM private key (PKCS #8)")]
    NotPem,
    /// The key is not one of the kind the service signs with.
    #[error("the key was not accepted: {0}")]
    Rejected(String),
    /// Signing failed.
    #[error("signing failed")]
    Sign,
}

/// Maps an [`opensecond_push::SigningError`] to [`KeyError`].
pub(crate) fn key_error_from_signing(err: SigningError) -> KeyError {
    match err {
        SigningError::InvalidKey(reason) => KeyError::Rejected(reason),
        _ => KeyError::Sign,
    }
}

/// `ring`-backed [`JwtSigner`] producing `ES256` (APNs) and `RS256` (FCM) signatures.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RingJwtSigner;

impl JwtSigner for RingJwtSigner {
    fn sign_es256(&self, pkcs8_der: &[u8], input: &[u8]) -> Result<Vec<u8>, SigningError> {
        let random = SystemRandom::new();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8_der, &random)
            .map_err(|rejected| SigningError::InvalidKey(rejected.to_string()))?;
        let signature = key
            .sign(&random, input)
            .map_err(|_| SigningError::SignFailed("ES256 signing failed".to_owned()))?;
        Ok(signature.as_ref().to_vec())
    }

    fn sign_rs256(&self, pkcs8_der: &[u8], input: &[u8]) -> Result<Vec<u8>, SigningError> {
        let key = RsaKeyPair::from_pkcs8(pkcs8_der)
            .map_err(|rejected| SigningError::InvalidKey(rejected.to_string()))?;
        let mut signature = vec![0; key.public().modulus_len()];
        key.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            input,
            &mut signature,
        )
        .map_err(|_| SigningError::SignFailed("RS256 signing failed".to_owned()))?;
        Ok(signature)
    }
}

/// The DER bytes of the PEM `PRIVATE KEY` block in `text` (a PKCS #8 key, as Apple's `.p8`
/// files and Google's service account keys hold).
///
/// # Errors
///
/// [`KeyError::NotPem`] when `text` holds no valid PKCS #8 PEM block.
pub fn pkcs8_der(text: &str) -> Result<Vec<u8>, KeyError> {
    parse_pkcs8_pem(text)
        .map(|der| der.to_vec())
        .map_err(|_| KeyError::NotPem)
}

/// `bytes` in base64url without padding, as JWTs write them.
#[must_use]
pub fn base64url(bytes: &[u8]) -> String {
    base64url_encode(bytes)
}

/// The signed part of a compact JWT: its header and claims, each base64url-encoded JSON,
/// joined by a dot.
#[must_use]
pub fn signing_input(header: &Value, claims: &Value) -> String {
    encode_jwt_signing_input(header, claims).unwrap_or_default()
}

/// How long a key file's text, once read, is used before the file is read again.
pub const KEY_RECHECK: Duration = Duration::from_secs(60);

/// How long a missing/unreadable key lookup is cached before hitting disk again.
pub const KEY_MISSING_RECHECK: Duration = Duration::from_secs(15);

#[derive(Debug)]
enum CachedKey {
    Present {
        text: Arc<str>,
        read_at: Timestamp,
    },
    Missing {
        kind: std::io::ErrorKind,
        checked_at: Timestamp,
    },
}

fn is_fresh(now: Timestamp, since: Timestamp, ttl: Duration) -> bool {
    let elapsed = now.duration_since(since);
    elapsed >= SignedDuration::ZERO
        && elapsed < SignedDuration::try_from(ttl).unwrap_or(SignedDuration::MAX)
}

/// A key file in the secrets directory. It is read with tokio's file system calls, which run
/// off the async workers. Its text is kept for [`KEY_RECHECK`], and a missing/unreadable outcome
/// is kept for [`KEY_MISSING_RECHECK`], so state polls do not hit the disk repeatedly while a key
/// added later is still picked up without a restart.
#[derive(Debug)]
pub(crate) struct KeyFile {
    path: PathBuf,
    clock: Arc<dyn Clock>,
    kept: Mutex<Option<CachedKey>>,
}

impl KeyFile {
    /// The key file at `path`, telling cache expiry with `clock`, not read yet.
    pub(crate) fn new(path: PathBuf, clock: Arc<dyn Clock>) -> Self {
        Self {
            path,
            clock,
            kept: Mutex::new(None),
        }
    }

    /// Its text: the text kept from a read within [`KEY_RECHECK`], a cached read error within
    /// [`KEY_MISSING_RECHECK`], or the file's contents read now.
    ///
    /// # Errors
    ///
    /// [`KeyError::Read`] when the file can't be read (it isn't there yet, most often).
    pub(crate) async fn text(&self) -> Result<Arc<str>, KeyError> {
        let now = self.clock.now();
        match self.kept().as_ref() {
            Some(CachedKey::Present { text, read_at }) if is_fresh(now, *read_at, KEY_RECHECK) => {
                return Ok(Arc::clone(text));
            }
            Some(CachedKey::Missing { kind, checked_at })
                if is_fresh(now, *checked_at, KEY_MISSING_RECHECK) =>
            {
                return Err(KeyError::Read(std::io::Error::new(
                    *kind,
                    "cached missing key file",
                )));
            }
            _ => {}
        }
        match tokio::fs::read_to_string(&self.path).await {
            Ok(text) => {
                let text: Arc<str> = text.into();
                *self.kept() = Some(CachedKey::Present {
                    text: Arc::clone(&text),
                    read_at: self.clock.now(),
                });
                Ok(text)
            }
            Err(error) => {
                *self.kept() = Some(CachedKey::Missing {
                    kind: error.kind(),
                    checked_at: self.clock.now(),
                });
                Err(KeyError::Read(error))
            }
        }
    }

    /// Drops the kept result, so the next use reads the file again (the service refused the
    /// key, or a token made with it).
    pub(crate) fn forget(&self) {
        *self.kept() = None;
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Option<CachedKey>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn missing_key_error_is_cached_until_forget_or_ttl() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.p8");
        let clock = Arc::new(opensecond_core::ManualClock::new(
            Timestamp::from_second(1_800_000_000).unwrap(),
        ));
        let key = KeyFile::new(path.clone(), Arc::clone(&clock) as _);

        assert!(matches!(key.text().await, Err(KeyError::Read(_))));
        // Creating the file within KEY_MISSING_RECHECK must still return the cached error.
        tokio::fs::write(&path, "key-material").await.unwrap();
        assert!(matches!(key.text().await, Err(KeyError::Read(_))));

        // After forget(), the file is read immediately.
        key.forget();
        assert_eq!(key.text().await.unwrap().as_ref(), "key-material");

        // Deleting the file within KEY_RECHECK keeps returning cached text; forget() reloads err.
        tokio::fs::remove_file(&path).await.unwrap();
        assert_eq!(key.text().await.unwrap().as_ref(), "key-material");
        key.forget();
        assert!(matches!(key.text().await, Err(KeyError::Read(_))));

        // Advancing the clock past KEY_MISSING_RECHECK forces a re-read and picks up a new file.
        clock.advance(SignedDuration::try_from(KEY_MISSING_RECHECK).unwrap());
        tokio::fs::write(&path, "reloaded-key").await.unwrap();
        assert_eq!(key.text().await.unwrap().as_ref(), "reloaded-key");
    }
}
