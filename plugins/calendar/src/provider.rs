//! Calendar provider seam (`CalendarProvider`, `NoCalendar`, `HttpMacCalendar`).

use std::fmt;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Map, Value};

/// The longest answer read from the Mac helper's calendar (a few months of events).
const ANSWER_LIMIT: usize = 8 << 20;
/// How long a tool waits for the Mac.
pub(crate) const TOOL_WAIT: Duration = Duration::from_secs(20);

/// Why the calendar's provider did not answer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CalendarError {
    /// No provider is set up on this server.
    #[error("no Mac helper is set up on this server")]
    NotSetUp,
    /// The provider didn't answer.
    #[error("{0}")]
    Unreachable(String),
    /// The provider answered with a refusal: its status and the start of what it said.
    #[error("the Mac answered {status}: {text}")]
    Refused {
        /// The answer's status.
        status: u16,
        /// The first 200 characters of its body.
        text: String,
    },
    /// The provider's answer was not what was asked for.
    #[error("{0}")]
    Unreadable(String),
}

/// Where the calendar and the reminders come from.
pub trait CalendarProvider: fmt::Debug + Send + Sync {
    /// The events of `from..=to` (a helper that ignores those reads `days` days from today):
    /// the answer as it came (a list of events).
    fn events(
        &self,
        days: i64,
        from: String,
        to: String,
        wait: Duration,
    ) -> BoxFuture<'_, Result<Value, CalendarError>>;

    /// The open reminders, as they came.
    fn reminders(&self) -> BoxFuture<'_, Result<Value, CalendarError>>;

    /// Adds an event (`title`, `start`, `end`, and `calendar`, `location`, `notes` when given):
    /// the answer, whose `ok` says what happened.
    fn add_event(&self, event: Map<String, Value>) -> BoxFuture<'_, Result<Value, CalendarError>>;

    /// Adds a reminder (`title`, and `due`, `list`, `notes` when given): the answer, as for an
    /// event.
    fn add_reminder(
        &self,
        reminder: Map<String, Value>,
    ) -> BoxFuture<'_, Result<Value, CalendarError>>;
}

/// No helper set up: every read and every addition says so.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoCalendar;

impl CalendarProvider for NoCalendar {
    fn events(
        &self,
        _days: i64,
        _from: String,
        _to: String,
        _wait: Duration,
    ) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async { Err(CalendarError::NotSetUp) })
    }

    fn reminders(&self) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async { Err(CalendarError::NotSetUp) })
    }

    fn add_event(&self, _event: Map<String, Value>) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async { Err(CalendarError::NotSetUp) })
    }

    fn add_reminder(
        &self,
        _reminder: Map<String, Value>,
    ) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async { Err(CalendarError::NotSetUp) })
    }
}

/// The calendar through the Mac helper, over HTTP.
pub struct HttpMacCalendar {
    client: reqwest::Client,
    url: reqwest::Url,
    token: String,
}

impl fmt::Debug for HttpMacCalendar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpMacCalendar")
            .field("url", &self.url.as_str())
            .finish_non_exhaustive()
    }
}

impl HttpMacCalendar {
    /// The helper at `url`, sent `token` as its bearer, reached with `client`.
    #[must_use]
    pub fn new(client: reqwest::Client, url: reqwest::Url, token: String) -> Self {
        Self { client, url, token }
    }

    /// `GET`s (no body) or `POST`s `body` to `path`, and reads the JSON answer.
    async fn ask(
        &self,
        path: &str,
        body: Option<Value>,
        wait: Duration,
    ) -> Result<Value, CalendarError> {
        let url = format!("{}{path}", self.url.as_str().trim_end_matches('/'));
        let request = match body {
            None => self.client.get(url),
            Some(body) => self
                .client
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.to_string()),
        };
        let unreachable = |error: reqwest::Error| {
            CalendarError::Unreachable(if error.is_timeout() {
                "the Mac took too long to answer".to_owned()
            } else {
                "the Mac could not be reached".to_owned()
            })
        };
        let response = request
            .bearer_auth(&self.token)
            .timeout(wait)
            .send()
            .await
            .map_err(unreachable)?;
        let status = response.status();
        let (bytes, cut) = read_body(response, ANSWER_LIMIT)
            .await
            .map_err(unreachable)?;
        if cut {
            return Err(CalendarError::Unreadable(
                "the Mac's answer is too long".to_owned(),
            ));
        }
        let text = String::from_utf8_lossy(&bytes);
        if !status.is_success() {
            return Err(CalendarError::Refused {
                status: status.as_u16(),
                text: text.chars().take(200).collect(),
            });
        }
        serde_json::from_str(&text)
            .map_err(|_| CalendarError::Unreadable("the Mac's answer isn't JSON".to_owned()))
    }
}

impl CalendarProvider for HttpMacCalendar {
    fn events(
        &self,
        days: i64,
        from: String,
        to: String,
        wait: Duration,
    ) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async move {
            self.ask(
                &format!("/calendar?days={days}&from={from}&to={to}"),
                None,
                wait,
            )
            .await
        })
    }

    fn reminders(&self) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async move { self.ask("/reminders", None, TOOL_WAIT).await })
    }

    fn add_event(&self, event: Map<String, Value>) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async move {
            self.ask("/calendar/add", Some(Value::Object(event)), TOOL_WAIT)
                .await
        })
    }

    fn add_reminder(
        &self,
        reminder: Map<String, Value>,
    ) -> BoxFuture<'_, Result<Value, CalendarError>> {
        Box::pin(async move {
            self.ask("/reminders/add", Some(Value::Object(reminder)), TOOL_WAIT)
                .await
        })
    }
}

/// Reads `response`'s body up to `limit` bytes, returning `(bytes, was_truncated)`.
async fn read_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<(Vec<u8>, bool), reqwest::Error> {
    let mut bytes = Vec::new();
    let mut cut = false;
    while let Some(chunk) = response.chunk().await? {
        let room = limit - bytes.len();
        if chunk.len() > room {
            bytes.extend_from_slice(&chunk[..room]);
            cut = true;
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((bytes, cut))
}
