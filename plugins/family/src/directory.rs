//! Household device-key directory verification with short-lived caching.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::Value;
use tokio::time::Instant;

/// How long the household server's answer about a key is kept.
const KEPT: Duration = Duration::from_secs(60);

/// How many answers are kept before stale ones are dropped.
const KEEP_AT_MOST: usize = 500;

/// How long the household server gets to answer.
const ASK_WITHIN: Duration = Duration::from_secs(5);

/// The longest answer read from the household server: `{ role, person }`.
const ANSWER_LIMIT: usize = 64 << 10;

/// Who a device key belongs to: a family member's name, or no one.
pub trait FamilyDirectory: fmt::Debug + Send + Sync {
    /// Returns the family member `key` belongs to; `None` for anyone else, or when the directory
    /// cannot be asked.
    fn who_is<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Option<String>>;
}

/// No household server: no one is a family member.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFamily;

impl FamilyDirectory for NoFamily {
    fn who_is<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }
}

/// The household server's `GET /api/whoami`, asked with the key as the bearer: a key whose
/// answer is `{ role: "family", person }` (a lowercase name) is that person's.
pub struct HttpFamilyDirectory {
    client: reqwest::Client,
    url: reqwest::Url,
    known: Mutex<Known>,
}

/// Cached answers keyed by SHA-256 of the device key.
type Known = HashMap<Vec<u8>, (Option<String>, Instant)>;

impl fmt::Debug for HttpFamilyDirectory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpFamilyDirectory")
            .field("url", &self.url.as_str())
            .finish_non_exhaustive()
    }
}

impl HttpFamilyDirectory {
    /// Creates a directory pointing at `url` (for example `http://127.0.0.1:8798`), using `client`.
    #[must_use]
    pub fn new(client: reqwest::Client, url: reqwest::Url) -> Self {
        Self {
            client,
            url,
            known: Mutex::default(),
        }
    }

    async fn ask(&self, key: &str) -> Result<Option<String>, reqwest::Error> {
        let url = format!("{}/api/whoami", self.url.as_str().trim_end_matches('/'));
        let response = self
            .client
            .get(url)
            .bearer_auth(key)
            .timeout(ASK_WITHIN)
            .send()
            .await?;
        let ok = response.status().is_success();
        let bytes = read_limited_body(response, ANSWER_LIMIT).await?;
        let answer: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Ok(ok.then(|| family_member(&answer)).flatten())
    }
}

async fn read_limited_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, reqwest::Error> {
    let mut out = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        let remaining = limit - out.len();
        if chunk.len() > remaining {
            out.extend_from_slice(&chunk[..remaining]);
            break;
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

impl FamilyDirectory for HttpFamilyDirectory {
    fn who_is<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move {
            if !is_key(key) {
                return None;
            }
            let digest = ring::digest::digest(&ring::digest::SHA256, key.as_bytes())
                .as_ref()
                .to_vec();
            let now = Instant::now();
            {
                let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some((person, at)) = known.get(&digest)
                    && now.duration_since(*at) < KEPT
                {
                    return person.clone();
                }
            }
            // The household server down: refused, and not remembered.
            let person = match self.ask(key).await {
                Ok(person) => person,
                Err(error) => {
                    tracing::warn!(%error, "the household server could not be asked about a key");
                    return None;
                }
            };
            if person.is_none() {
                tracing::info!("a family sign-in was refused: not a family member's key");
            }
            let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
            if known.len() > KEEP_AT_MOST {
                known.retain(|_, (_, at)| now.duration_since(*at) < KEPT);
            }
            known.insert(digest, (person.clone(), now));
            person
        })
    }
}

/// Whether `key` can be a device key at all: 32 to 128 characters, no whitespace.
#[must_use]
pub fn is_key(key: &str) -> bool {
    (32..=128).contains(&key.chars().count()) && !key.chars().any(char::is_whitespace)
}

/// Extracts the family member from a `whoami` answer: role `family`, and a person's name of a
/// lowercase letter followed by 1 to 30 lowercase letters or dashes.
#[must_use]
pub fn family_member(answer: &Value) -> Option<String> {
    let role = answer.get("role").and_then(Value::as_str)?;
    let person = answer.get("person").and_then(Value::as_str)?;
    let mut chars = person.chars();
    let named = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && (2..=31).contains(&person.len())
        && chars.all(|c| c.is_ascii_lowercase() || c == '-');
    (role == "family" && named).then(|| person.to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_a_family_role_with_a_plain_name_is_a_family_member() {
        let member = |answer| family_member(&answer);
        assert_eq!(
            member(json!({ "role": "family", "person": "sam" })).as_deref(),
            Some("sam")
        );
        assert_eq!(member(json!({ "role": "owner", "person": "sam" })), None);
        assert_eq!(member(json!({ "role": "family", "person": "Sam" })), None);
        assert_eq!(member(json!({ "role": "family", "person": "s" })), None);
        assert_eq!(member(json!({ "role": "family" })), None);
        assert_eq!(member(json!(null)), None);
        assert!(is_key(&"k".repeat(32)));
        assert!(!is_key(&"k".repeat(31)));
        assert!(!is_key(&format!("{} x", "k".repeat(40))));
    }

    #[tokio::test]
    async fn no_family_always_returns_none() {
        assert_eq!(NoFamily.who_is(&"k".repeat(40)).await, None);
    }
}
