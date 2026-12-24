//! What the push services' tokens are made of: key files, PEM keys, base64url and compact JWTs
//! signed with ring.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jiff::{SignedDuration, Timestamp};
use opensecond_core::Clock;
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

/// The DER bytes of the PEM `PRIVATE KEY` block in `text` (a PKCS #8 key, as Apple's `.p8`
/// files and Google's service account keys hold).
///
/// # Errors
///
/// [`KeyError::NotPem`] when `text` holds no such block, or its body is not base64.
pub fn pkcs8_der(text: &str) -> Result<Vec<u8>, KeyError> {
    const BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
    const END: &str = "-----END PRIVATE KEY-----";
    let start = text.find(BEGIN).ok_or(KeyError::NotPem)? + BEGIN.len();
    let length = text[start..].find(END).ok_or(KeyError::NotPem)?;
    let body: String = text[start..start + length]
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    STANDARD.decode(body).map_err(|_| KeyError::NotPem)
}

/// `bytes` in base64url without padding, as JWTs write them.
#[must_use]
pub fn base64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// The signed part of a compact JWT: its header and claims, each base64url-encoded JSON,
/// joined by a dot.
#[must_use]
pub fn signing_input(header: &Value, claims: &Value) -> String {
    format!(
        "{}.{}",
        base64url(header.to_string().as_bytes()),
        base64url(claims.to_string().as_bytes())
    )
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
