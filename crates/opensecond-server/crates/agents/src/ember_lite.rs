//! Ember Lite: the small hosted model (`ember-lite`) the server reaches with its owner's sign-in.
//!
//! The apps forward their fresh sign-in token (`PUT /api/account/lite-token`, or the
//! [`LITE_TOKEN_HEADER`] on a turn); it is held in memory only, never written to the database
//! or to disk, and forgotten when it grows old or Ember Lite turns it away. Without one, every
//! use abstains with [`LiteError::SignedOut`].

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Where Ember Lite answers when `OPENSECOND_LITE_URL` doesn't say otherwise.
pub const DEFAULT_LITE_URL: &str = "https://lite.opensecond.ai/v1/chat/completions";

/// The model id asked for.
pub const LITE_MODEL: &str = "ember-lite";

/// The header carrying what a request is for (`focus`, `setup`).
pub const PURPOSE_HEADER: &str = "x-ember-purpose";

/// The header an app may send its sign-in token in, on a turn.
pub const LITE_TOKEN_HEADER: &str = "x-ember-lite-token";

/// How long a forwarded token is used before the server waits for a fresh one.
const TOKEN_MAX_AGE: Duration = Duration::from_mins(15);

/// The longest token taken.
const TOKEN_MAX_LEN: usize = 8 << 10;

/// Most bytes of an answer read.
const ANSWER_LIMIT: usize = 64 << 10;

/// Why Ember Lite didn't answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LiteError {
    /// No fresh sign-in is held.
    #[error("Sign in to use Ember Lite")]
    SignedOut,
    /// It couldn't be reached, or answered with an error.
    #[error("Ember Lite is unavailable: {0}")]
    Unavailable(String),
    /// Its answer wasn't a chat completion.
    #[error("Ember Lite answered something unreadable: {0}")]
    Malformed(String),
}

struct Held {
    token: String,
    at: Instant,
}

struct Inner {
    url: String,
    client: reqwest::Client,
    token: Mutex<Option<Held>>,
}

/// Ember Lite, as this server reaches it. Cheap to clone; clones share the held token.
#[derive(Clone)]
pub struct EmberLite {
    inner: Arc<Inner>,
}

impl fmt::Debug for EmberLite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmberLite")
            .field("url", &self.inner.url)
            .field("signed_in", &self.signed_in())
            .finish_non_exhaustive()
    }
}

impl Default for EmberLite {
    fn default() -> Self {
        let client = opensecond_server_foundation::http::shared_client()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self::new(client, DEFAULT_LITE_URL)
    }
}

impl EmberLite {
    /// Ember Lite at `url` (a chat completions address; `/chat/completions` is added to a base).
    #[must_use]
    pub fn new(client: reqwest::Client, url: &str) -> Self {
        let base = url.trim().trim_end_matches('/');
        let base = if base.is_empty() {
            DEFAULT_LITE_URL
        } else {
            base
        };
        let url = if base.ends_with("/chat/completions") {
            base.to_owned()
        } else {
            format!("{base}/chat/completions")
        };
        Self {
            inner: Arc::new(Inner {
                url,
                client,
                token: Mutex::new(None),
            }),
        }
    }

    /// Where it is reached.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.inner.url
    }

    /// Holds `token` (none, or blank: forgets the one held). A token too long to be one is
    /// refused; whether one is held after.
    pub fn set_token(&self, token: Option<&str>) -> bool {
        let token = token.map(str::trim).filter(|t| !t.is_empty());
        let mut held = self
            .inner
            .token
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match token {
            Some(t) if t.len() <= TOKEN_MAX_LEN && t.bytes().all(|b| b.is_ascii_graphic()) => {
                *held = Some(Held {
                    token: t.to_owned(),
                    at: Instant::now(),
                });
            }
            Some(_) => {}
            None => *held = None,
        }
        held.is_some()
    }

    /// The held token, while it is fresh.
    fn token(&self) -> Option<String> {
        let mut held = self
            .inner
            .token
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if held
            .as_ref()
            .is_some_and(|h| h.at.elapsed() > TOKEN_MAX_AGE)
        {
            *held = None;
        }
        held.as_ref().map(|h| h.token.clone())
    }

    /// Whether a fresh sign-in is held.
    #[must_use]
    pub fn signed_in(&self) -> bool {
        self.token().is_some()
    }

    /// Asks Ember Lite for one answer to `messages` for `purpose`, within `timeout`, and
    /// returns its text. `json_object` asks for a JSON object back.
    ///
    /// # Errors
    ///
    /// [`LiteError`]; a token Ember Lite turns away is forgotten.
    pub async fn complete(
        &self,
        purpose: &str,
        messages: Value,
        max_tokens: u32,
        json_object: bool,
        timeout: Duration,
    ) -> Result<String, LiteError> {
        let token = self.token().ok_or(LiteError::SignedOut)?;
        let mut body = json!({
            "model": LITE_MODEL,
            "temperature": 0,
            "max_tokens": max_tokens,
            "messages": messages,
        });
        if json_object {
            body["response_format"] = json!({ "type": "json_object" });
        }
        let call = async {
            let response = self
                .inner
                .client
                .post(&self.inner.url)
                .bearer_auth(&token)
                .header(PURPOSE_HEADER, purpose)
                .json(&body)
                .send()
                .await
                .map_err(|err| LiteError::Unavailable(err.without_url().to_string()))?;
            let status = response.status();
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                self.forget(&token);
                return Err(LiteError::SignedOut);
            }
            let bytes = response
                .bytes()
                .await
                .map_err(|err| LiteError::Unavailable(err.without_url().to_string()))?;
            if !status.is_success() {
                return Err(LiteError::Unavailable(format!("it answered {status}")));
            }
            if bytes.len() > ANSWER_LIMIT {
                return Err(LiteError::Malformed("answer too long".to_owned()));
            }
            content_of(&bytes)
        };
        tokio::time::timeout(timeout, call)
            .await
            .unwrap_or_else(|_| {
                Err(LiteError::Unavailable(format!(
                    "no answer within {} s",
                    timeout.as_secs()
                )))
            })
    }

    /// Forgets `token` if it is still the one held.
    fn forget(&self, token: &str) {
        let mut held = self
            .inner
            .token
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if held.as_ref().is_some_and(|h| h.token == token) {
            *held = None;
        }
    }
}

/// The first choice's message content of a chat completions answer.
///
/// # Errors
///
/// [`LiteError::Malformed`] when the response body is not valid JSON or lacks
/// `/choices/0/message/content`.
pub fn content_of(bytes: &[u8]) -> Result<String, LiteError> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|err| LiteError::Malformed(err.to_string()))?;
    value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| LiteError::Malformed("no message content in the answer".to_owned()))
}

#[cfg(test)]
mod tests {
    use axum::Json;
    use axum::http::HeaderMap;
    use axum::routing::post;

    use super::*;

    #[expect(
        clippy::disallowed_methods,
        reason = "a stand-in model endpoint for the test, not an API route"
    )]
    async fn serve(status: u16) -> String {
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            post(
                move |headers: HeaderMap, Json(body): Json<Value>| async move {
                    assert_eq!(body["model"], LITE_MODEL);
                    assert_eq!(headers[PURPOSE_HEADER], "focus");
                    assert_eq!(headers["authorization"], "Bearer tok-1");
                    (
                        axum::http::StatusCode::from_u16(status).unwrap(),
                        Json(json!({ "choices": [{ "message": { "content": "{\"ok\":true}" } }] })),
                    )
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}/v1")
    }

    #[tokio::test]
    async fn without_a_sign_in_it_abstains() {
        let client = opensecond_server_foundation::http::shared_client().unwrap();
        let lite = EmberLite::new(client, "http://127.0.0.1:9/v1");
        assert!(!lite.signed_in());
        let err = lite
            .complete("focus", json!([]), 10, true, Duration::from_secs(1))
            .await
            .unwrap_err();
        assert_eq!(err, LiteError::SignedOut);
    }

    #[tokio::test]
    async fn answers_with_the_purpose_and_the_held_token() {
        let client = opensecond_server_foundation::http::shared_client().unwrap();
        let lite = EmberLite::new(client, &serve(200).await);
        assert!(lite.set_token(Some(" tok-1 ")));
        let text = lite
            .complete("focus", json!([]), 10, true, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(text, "{\"ok\":true}");
        assert!(lite.url().ends_with("/v1/chat/completions"));
    }

    #[tokio::test]
    async fn a_refused_token_is_forgotten() {
        let client = opensecond_server_foundation::http::shared_client().unwrap();
        let lite = EmberLite::new(client, &serve(401).await);
        lite.set_token(Some("tok-1"));
        let err = lite
            .complete("focus", json!([]), 10, true, Duration::from_secs(5))
            .await
            .unwrap_err();
        assert_eq!(err, LiteError::SignedOut);
        assert!(!lite.signed_in());
    }

    #[test]
    fn blank_and_odd_tokens() {
        let lite = EmberLite::default();
        assert!(!lite.set_token(Some("   ")));
        assert!(!lite.set_token(Some("has space")));
        assert!(lite.set_token(Some("abc.def")));
        assert!(!lite.set_token(None));
        assert_eq!(lite.url(), DEFAULT_LITE_URL);
        assert!(!format!("{lite:?}").contains("abc"));
    }
}
