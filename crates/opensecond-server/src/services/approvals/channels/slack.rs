//! An approver's Slack DM: opened with the agent's bot token in the approver's workspace, the
//! request's files uploaded into it, then the request posted word for word with Approve and
//! Reject buttons. Slack calls the interactivity route when one is pressed; the message is then
//! updated to say what was decided, without its buttons.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_core::approvals::{Sha256Digest, SlackPost};
use serde_json::{Value, json};

use super::ChannelError;
use crate::services::messaging::web::{WebClient, WebRequest};

/// How long a call to Slack may take.
const CALL_WAIT: Duration = Duration::from_secs(20);
/// How long a file's upload may take.
const UPLOAD_WAIT: Duration = Duration::from_secs(120);

/// A file to upload into the DM, read by the server and checked against its hash.
#[derive(Clone, PartialEq, Eq)]
pub struct DmFile {
    /// Its name.
    pub name: String,
    /// Its bytes.
    pub bytes: Vec<u8>,
}

impl fmt::Debug for DmFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmFile")
            .field("name", &self.name)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// A request as its approver's DM shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmMessage {
    /// The approver's Slack user id.
    pub user: String,
    /// A previously verified DM channel (`D...`) for this bot and approver, if known.
    pub channel: Option<String>,
    /// One line: who asks, for what kind of action, where.
    pub heading: String,
    /// The agent's one line.
    pub summary: String,
    /// The exact words, shown as they are.
    pub text: Option<String>,
    /// One line per file: its name and size.
    pub file_lines: Vec<String>,
    /// The files to upload (those still matching their hash).
    pub files: Vec<DmFile>,
    /// The buttons' value: the request id and the payload hash.
    pub button_value: String,
}

/// Posts approval DMs and updates them.
pub trait SlackDm: fmt::Debug + Send + Sync {
    /// Opens a DM with `message.user` with the bot `token`, uploads the files into it and posts
    /// the request with its buttons. Where the message is.
    fn post<'a>(
        &'a self,
        token: &'a str,
        message: &'a DmMessage,
    ) -> BoxFuture<'a, Result<SlackPost, ChannelError>>;

    /// Replaces the message at `post` with `outcome`, without its buttons.
    fn update<'a>(
        &'a self,
        token: &'a str,
        post: &'a SlackPost,
        outcome: &'a str,
    ) -> BoxFuture<'a, Result<(), ChannelError>>;
}

/// No Slack on this server.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoSlackDm;

impl SlackDm for NoSlackDm {
    fn post<'a>(
        &'a self,
        _: &'a str,
        _: &'a DmMessage,
    ) -> BoxFuture<'a, Result<SlackPost, ChannelError>> {
        Box::pin(async { Err(ChannelError::NotSetUp) })
    }

    fn update<'a>(
        &'a self,
        _: &'a str,
        _: &'a SlackPost,
        _: &'a str,
    ) -> BoxFuture<'a, Result<(), ChannelError>> {
        Box::pin(async { Err(ChannelError::NotSetUp) })
    }
}

/// How many verified DM channel mappings [`HttpSlackDm`] caches in memory.
const CHANNEL_CACHE_MAX: usize = 1024;

/// Slack's Web API over the server's HTTP client.
#[derive(Clone, Debug)]
pub struct HttpSlackDm {
    web: WebClient,
    base: String,
    /// Verified DM channels keyed by `(sha256(bot_token), slack_user_id)`.
    channels: Arc<Mutex<HashMap<(Sha256Digest, String), String>>>,
}

impl HttpSlackDm {
    /// The API at `base` (`https://slack.com/api`), reached with `web`.
    #[must_use]
    pub fn new(web: WebClient, base: &str) -> Self {
        Self {
            web,
            base: base.trim_end_matches('/').to_owned(),
            channels: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn channel_key(token: &str, user: &str) -> (Sha256Digest, String) {
        (Sha256Digest::of(token.as_bytes()), user.to_owned())
    }

    fn cached_channel(&self, token: &str, user: &str) -> Option<String> {
        let key = Self::channel_key(token, user);
        self.channels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
    }

    fn remember_channel(&self, token: &str, user: &str, channel: &str) {
        if !channel.starts_with('D') {
            return;
        }
        let key = Self::channel_key(token, user);
        let mut cache = self.channels.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.len() >= CHANNEL_CACHE_MAX && !cache.contains_key(&key) {
            cache.clear();
        }
        cache.insert(key, channel.to_owned());
    }

    fn forget_channel(&self, token: &str, user: &str) {
        let key = Self::channel_key(token, user);
        self.channels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
    }

    /// Calls `method` with `token` and the form `fields`: its JSON, which said `ok: true`.
    async fn call(
        &self,
        token: &str,
        method: &str,
        fields: &[(&str, &str)],
    ) -> Result<Value, ChannelError> {
        let request = WebRequest::form(format!("{}/{method}", self.base), fields, CALL_WAIT)
            .bearer(token)
            .limit(1 << 20);
        let answer = self
            .web
            .send(request)
            .await
            .map_err(|error| ChannelError::Unreachable(error.to_string()))?;
        let json = answer.json();
        if json["ok"] == Value::Bool(true) {
            Ok(json)
        } else {
            let error = json["error"].as_str().unwrap_or("no answer").to_owned();
            Err(ChannelError::Refused(format!("{method}: {error}")))
        }
    }

    /// Uploads `file` and shares it into `channel`.
    async fn upload(&self, token: &str, channel: &str, file: &DmFile) -> Result<(), ChannelError> {
        let length = file.bytes.len().to_string();
        let slot = self
            .call(
                token,
                "files.getUploadURLExternal",
                &[("filename", &file.name), ("length", &length)],
            )
            .await?;
        let (Some(url), Some(id)) = (slot["upload_url"].as_str(), slot["file_id"].as_str()) else {
            return Err(ChannelError::Refused(
                "files.getUploadURLExternal: no upload address".to_owned(),
            ));
        };
        let sent = self
            .web
            .send(
                WebRequest::post(
                    url,
                    "application/octet-stream",
                    file.bytes.clone(),
                    UPLOAD_WAIT,
                )
                .limit(64 << 10),
            )
            .await
            .map_err(|error| ChannelError::Unreachable(error.to_string()))?;
        if !sent.ok() {
            return Err(ChannelError::Refused(format!(
                "file upload: HTTP {}",
                sent.status
            )));
        }
        let files = json!([{ "id": id, "title": file.name }]).to_string();
        self.call(
            token,
            "files.completeUploadExternal",
            &[("files", &files), ("channel_id", channel)],
        )
        .await
        .map(drop)
    }

    /// Calls `chat.postMessage` targeting `channel` (a `D...` channel or `U...` user ID) and
    /// captures the real `D...` channel and `ts` returned by Slack.
    async fn post_blocks(
        &self,
        token: &str,
        channel: &str,
        message: &DmMessage,
        blocks: &str,
    ) -> Result<SlackPost, ChannelError> {
        let posted = self
            .call(
                token,
                "chat.postMessage",
                &[
                    ("channel", channel),
                    ("text", &message.heading),
                    ("blocks", blocks),
                    ("unfurl_links", "false"),
                ],
            )
            .await?;
        let ts = posted["ts"]
            .as_str()
            .ok_or_else(|| ChannelError::Refused("chat.postMessage: no ts".to_owned()))?
            .to_owned();
        let posted_channel = posted["channel"].as_str().filter(|c| !c.is_empty());
        let resolved_channel = if channel.starts_with('D') {
            posted_channel.unwrap_or(channel).to_owned()
        } else {
            posted_channel
                .filter(|c| c.starts_with('D'))
                .ok_or_else(|| ChannelError::Refused("chat.postMessage: no channel".to_owned()))?
                .to_owned()
        };
        Ok(SlackPost {
            channel: resolved_channel,
            ts,
        })
    }

    /// Uploads files first into `channel`, then posts the approval blocks into `channel`.
    async fn post_to_channel(
        &self,
        token: &str,
        channel: &str,
        message: &DmMessage,
        blocks: &str,
    ) -> Result<SlackPost, ChannelError> {
        for file in &message.files {
            self.upload(token, channel, file).await?;
        }
        self.post_blocks(token, channel, message, blocks).await
    }

    /// Posts directly with `channel = message.user` (requires `chat:write` without `im:write`),
    /// captures the returned `D...` DM channel ID, caches it, and uploads any attached files into
    /// that DM channel.
    async fn post_direct_to_user(
        &self,
        token: &str,
        message: &DmMessage,
        blocks: &str,
    ) -> Result<SlackPost, ChannelError> {
        let post = self
            .post_blocks(token, &message.user, message, blocks)
            .await?;
        self.remember_channel(token, &message.user, &post.channel);
        for file in &message.files {
            if let Err(error) = self.upload(token, &post.channel, file).await {
                tracing::warn!(
                    %error,
                    channel = %post.channel,
                    file = %file.name,
                    "approvals: file upload after DM post failed"
                );
            }
        }
        Ok(post)
    }
}

/// Whether a `conversations.open` error warrants falling back to a cached DM channel or
/// `chat.postMessage(channel = user_id)`.
fn should_fallback(error: &ChannelError) -> bool {
    match error {
        ChannelError::Refused(msg) => {
            !msg.contains("invalid_auth")
                && !msg.contains("token_revoked")
                && !msg.contains("account_inactive")
                && !msg.contains("user_not_found")
        }
        ChannelError::NotSetUp | ChannelError::Unreachable(_) => false,
    }
}

impl SlackDm for HttpSlackDm {
    fn post<'a>(
        &'a self,
        token: &'a str,
        message: &'a DmMessage,
    ) -> BoxFuture<'a, Result<SlackPost, ChannelError>> {
        Box::pin(async move {
            let blocks = request_blocks(message).to_string();
            match self
                .call(token, "conversations.open", &[("users", &message.user)])
                .await
            {
                Ok(opened) => {
                    let channel = opened["channel"]["id"]
                        .as_str()
                        .ok_or_else(|| {
                            ChannelError::Refused("conversations.open: no channel".to_owned())
                        })?
                        .to_owned();
                    self.remember_channel(token, &message.user, &channel);
                    self.post_to_channel(token, &channel, message, &blocks)
                        .await
                }
                Err(error) if !should_fallback(&error) => Err(error),
                Err(error) => {
                    tracing::debug!(
                        %error,
                        "approvals: conversations.open refused, falling back for DM delivery"
                    );
                    let known = self.cached_channel(token, &message.user).or_else(|| {
                        message
                            .channel
                            .as_deref()
                            .filter(|ch| ch.starts_with('D'))
                            .map(str::to_owned)
                    });
                    if let Some(known) = known {
                        if let Some((first, rest)) = message.files.split_first() {
                            match self.upload(token, &known, first).await {
                                Ok(()) => {
                                    for file in rest {
                                        self.upload(token, &known, file).await?;
                                    }
                                    let post =
                                        self.post_blocks(token, &known, message, &blocks).await?;
                                    self.remember_channel(token, &message.user, &post.channel);
                                    return Ok(post);
                                }
                                Err(ChannelError::Refused(_)) => {
                                    self.forget_channel(token, &message.user);
                                }
                                Err(err) => return Err(err),
                            }
                        } else {
                            match self.post_blocks(token, &known, message, &blocks).await {
                                Ok(post) => {
                                    self.remember_channel(token, &message.user, &post.channel);
                                    return Ok(post);
                                }
                                Err(ChannelError::Refused(_)) => {
                                    self.forget_channel(token, &message.user);
                                }
                                Err(err) => return Err(err),
                            }
                        }
                    }
                    self.post_direct_to_user(token, message, &blocks).await
                }
            }
        })
    }

    fn update<'a>(
        &'a self,
        token: &'a str,
        post: &'a SlackPost,
        outcome: &'a str,
    ) -> BoxFuture<'a, Result<(), ChannelError>> {
        Box::pin(async move {
            let blocks = json!([plain_section(outcome)]).to_string();
            self.call(
                token,
                "chat.update",
                &[
                    ("channel", &post.channel),
                    ("ts", &post.ts),
                    ("text", outcome),
                    ("blocks", &blocks),
                ],
            )
            .await
            .map(drop)
        })
    }
}

/// A section of plain text.
fn plain_section(text: &str) -> Value {
    json!({ "type": "section", "text": { "type": "plain_text", "text": text, "emoji": false } })
}

/// The request's message: its heading and summary, the exact words in a preformatted block,
/// its files, and the two buttons carrying the request id and hash (no hash is shown: the
/// approver may be outside the owner's team, so the card names what the step does and no more).
fn request_blocks(message: &DmMessage) -> Value {
    opensecond_core::approvals::slack::request_blocks(
        &opensecond_core::approvals::slack::SlackDmSpec {
            heading: &message.heading,
            summary: &message.summary,
            text: message.text.as_deref(),
            file_lines: &message.file_lines,
            button_value: &message.button_value,
        },
    )
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::body::{Body, to_bytes};
    use axum::extract::State;
    use axum::http::Request;
    use axum::response::{IntoResponse, Json};

    use opensecond_core::approvals::slack::{APPROVE_ACTION, REJECT_ACTION};

    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct RecordedCall {
        path: String,
        fields: Vec<(String, String)>,
        body: Vec<u8>,
    }

    #[derive(Clone)]
    struct MockSlackState {
        calls: Arc<Mutex<Vec<RecordedCall>>>,
        open_error: Arc<Mutex<Option<String>>>,
        reject_channel: Arc<Mutex<Option<(String, String)>>>,
        resolved_channel: Arc<Mutex<String>>,
        base_url: Arc<Mutex<String>>,
    }

    impl MockSlackState {
        fn new(resolved_channel: &str) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                open_error: Arc::new(Mutex::new(Some("missing_scope".to_owned()))),
                reject_channel: Arc::new(Mutex::new(None)),
                resolved_channel: Arc::new(Mutex::new(resolved_channel.to_owned())),
                base_url: Arc::new(Mutex::new(String::new())),
            }
        }

        fn calls(&self) -> Vec<RecordedCall> {
            self.calls.lock().expect("mock slack lock").clone()
        }
    }

    fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
        fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    async fn mock_slack_handler(
        State(state): State<MockSlackState>,
        request: Request<Body>,
    ) -> impl IntoResponse {
        let path = request.uri().path().to_owned();
        let bytes = to_bytes(request.into_body(), 1 << 20)
            .await
            .expect("read body")
            .to_vec();
        let fields: Vec<(String, String)> = if path == "/upload" {
            Vec::new()
        } else {
            form_urlencoded::parse(&bytes).into_owned().collect()
        };
        state
            .calls
            .lock()
            .expect("mock slack lock")
            .push(RecordedCall {
                path: path.clone(),
                fields: fields.clone(),
                body: bytes,
            });
        match path.as_str() {
            "/conversations.open" => {
                if let Some(error) = state.open_error.lock().expect("lock").clone() {
                    return Json(json!({ "ok": false, "error": error }));
                }
                let channel = state.resolved_channel.lock().expect("lock").clone();
                Json(json!({ "ok": true, "channel": { "id": channel } }))
            }
            "/chat.postMessage" => {
                let target = field(&fields, "channel").unwrap_or_default();
                if let Some((bad, err)) = state.reject_channel.lock().expect("lock").clone()
                    && target == bad
                {
                    return Json(json!({ "ok": false, "error": err }));
                }
                let channel = if target.starts_with('D') {
                    target.to_owned()
                } else {
                    state.resolved_channel.lock().expect("lock").clone()
                };
                Json(json!({
                    "ok": true,
                    "channel": channel,
                    "ts": "1800000000.000123",
                }))
            }
            "/files.getUploadURLExternal" => {
                let base = state.base_url.lock().expect("lock").clone();
                Json(json!({
                    "ok": true,
                    "upload_url": format!("{base}/upload"),
                    "file_id": "F0EXAMPLE1",
                }))
            }
            "/upload" => Json(json!({ "ok": true })),
            "/files.completeUploadExternal" => {
                let target = field(&fields, "channel_id").unwrap_or_default();
                if let Some((bad, err)) = state.reject_channel.lock().expect("lock").clone()
                    && target == bad
                {
                    return Json(json!({ "ok": false, "error": err }));
                }
                Json(json!({ "ok": true }))
            }
            _ => Json(json!({ "ok": false, "error": "unknown_method" })),
        }
    }

    async fn spawn_mock_slack(state: MockSlackState) -> (HttpSlackDm, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let base = format!("http://{addr}");
        *state.base_url.lock().expect("lock") = base.clone();
        let router = Router::new().fallback(mock_slack_handler).with_state(state);
        let handle = tokio::spawn(async move {
            axum::serve(listener, router)
                .await
                .expect("serve mock slack");
        });
        let http = crate::http::shared_client().expect("http client");
        (HttpSlackDm::new(WebClient::new(http), &base), handle)
    }

    fn sample_message(channel: Option<&str>, files: Vec<DmFile>) -> DmMessage {
        DmMessage {
            user: "U0APPROVER".to_owned(),
            channel: channel.map(str::to_owned),
            heading: "Example helper asks to post to example blog".to_owned(),
            summary: "The launch post".to_owned(),
            text: Some("We *shipped* <it> & more".to_owned()),
            file_lines: vec!["cover.png, 9 bytes".to_owned()],
            files,
            button_value: format!("7.{}", "ab".repeat(32)),
        }
    }

    #[test]
    fn the_message_carries_the_words_as_they_are_and_the_buttons_the_hash() {
        let message = sample_message(None, Vec::new());
        let blocks = request_blocks(&message);
        assert_eq!(
            blocks[2]["elements"][0]["elements"][0]["text"],
            "We *shipped* <it> & more"
        );
        let buttons = &blocks[4]["elements"];
        assert_eq!(buttons[0]["action_id"], APPROVE_ACTION);
        assert_eq!(buttons[1]["action_id"], REJECT_ACTION);
        assert_eq!(buttons[0]["value"], message.button_value);
        let context = blocks[3]["elements"].to_string();
        assert!(context.contains("cover.png"));
        let shown: String = blocks
            .as_array()
            .expect("blocks")
            .iter()
            .filter(|block| block["type"] != "actions")
            .map(ToString::to_string)
            .collect();
        assert!(
            !shown.contains(&"ab".repeat(32)[..16]),
            "no hash is shown, only carried in the buttons' value"
        );
        assert!(
            !blocks.to_string().contains("/approve/"),
            "the bot's DM never carries a link"
        );
    }

    #[tokio::test]
    async fn missing_scope_falls_back_to_direct_user_post_and_captures_dm_channel() {
        let state = MockSlackState::new("D0FALLBACK");
        let (slack, server) = spawn_mock_slack(state.clone()).await;
        let msg = sample_message(None, Vec::new());
        let post = slack
            .post("xoxb-example", &msg)
            .await
            .expect("fallback post succeeds");
        assert_eq!(
            post,
            SlackPost {
                channel: "D0FALLBACK".to_owned(),
                ts: "1800000000.000123".to_owned(),
            }
        );
        let calls = state.calls();
        assert_eq!(
            calls.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
            ["/conversations.open", "/chat.postMessage"]
        );
        assert_eq!(field(&calls[1].fields, "channel"), Some("U0APPROVER"));
        server.abort();
    }

    #[tokio::test]
    async fn missing_scope_with_files_posts_first_to_discover_dm_channel_then_uploads() {
        let state = MockSlackState::new("D0FALLBACK");
        let (slack, server) = spawn_mock_slack(state.clone()).await;
        let msg = sample_message(
            None,
            vec![DmFile {
                name: "cover.png".to_owned(),
                bytes: b"png bytes".to_vec(),
            }],
        );
        let post = slack
            .post("xoxb-example", &msg)
            .await
            .expect("fallback post with file succeeds");
        assert_eq!(post.channel, "D0FALLBACK");
        let calls = state.calls();
        assert_eq!(
            calls.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
            [
                "/conversations.open",
                "/chat.postMessage",
                "/files.getUploadURLExternal",
                "/upload",
                "/files.completeUploadExternal",
            ]
        );
        assert_eq!(field(&calls[1].fields, "channel"), Some("U0APPROVER"));
        assert_eq!(calls[3].body, b"png bytes");
        assert_eq!(field(&calls[4].fields, "channel_id"), Some("D0FALLBACK"));
        server.abort();
    }

    #[tokio::test]
    async fn cached_or_known_dm_channel_is_reused_for_uploads_and_posts() {
        let state = MockSlackState::new("D0FALLBACK");
        let (slack, server) = spawn_mock_slack(state.clone()).await;
        let first = sample_message(None, Vec::new());
        let post1 = slack
            .post("xoxb-example", &first)
            .await
            .expect("first post");
        assert_eq!(post1.channel, "D0FALLBACK");

        state.calls.lock().expect("lock").clear();
        let second = sample_message(
            None,
            vec![DmFile {
                name: "draft.txt".to_owned(),
                bytes: b"hello".to_vec(),
            }],
        );
        let post2 = slack
            .post("xoxb-example", &second)
            .await
            .expect("cached post");
        assert_eq!(post2.channel, "D0FALLBACK");
        let calls = state.calls();
        assert_eq!(
            calls.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
            [
                "/conversations.open",
                "/files.getUploadURLExternal",
                "/upload",
                "/files.completeUploadExternal",
                "/chat.postMessage",
            ]
        );
        assert_eq!(field(&calls[3].fields, "channel_id"), Some("D0FALLBACK"));
        assert_eq!(field(&calls[4].fields, "channel"), Some("D0FALLBACK"));

        // Explicit `message.channel` is also honored directly on a fresh `HttpSlackDm`.
        let http = crate::http::shared_client().expect("http client");
        let fresh = HttpSlackDm::new(WebClient::new(http), &state.base_url.lock().expect("lock"));
        state.calls.lock().expect("lock").clear();
        let known = sample_message(Some("D0KNOWN"), Vec::new());
        let post3 = fresh
            .post("xoxb-example", &known)
            .await
            .expect("known post");
        assert_eq!(post3.channel, "D0KNOWN");
        let calls3 = state.calls();
        assert_eq!(
            field(&calls3[1].fields, "channel"),
            Some("D0KNOWN"),
            "posts straight to known D... channel"
        );
        server.abort();
    }

    #[tokio::test]
    async fn stale_known_dm_channel_is_evicted_and_falls_back_to_user_id() {
        let state = MockSlackState::new("D0STALE");
        let (slack, server) = spawn_mock_slack(state.clone()).await;
        // First delivery caches D0STALE for (token, U0APPROVER).
        let post1 = slack
            .post("xoxb-example", &sample_message(None, Vec::new()))
            .await
            .expect("seed cache with D0STALE");
        assert_eq!(post1.channel, "D0STALE");

        // Subsequent failure on D0STALE evicts the cached entry and falls back to U0APPROVER.
        *state.resolved_channel.lock().expect("lock") = "D0FRESH".to_owned();
        *state.reject_channel.lock().expect("lock") =
            Some(("D0STALE".to_owned(), "channel_not_found".to_owned()));
        state.calls.lock().expect("lock").clear();

        let post2 = slack
            .post("xoxb-example", &sample_message(None, Vec::new()))
            .await
            .expect("fallback after cached channel eviction");
        assert_eq!(post2.channel, "D0FRESH");
        let calls = state.calls();
        assert_eq!(
            calls.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
            [
                "/conversations.open",
                "/chat.postMessage",
                "/chat.postMessage",
            ]
        );
        assert_eq!(field(&calls[1].fields, "channel"), Some("D0STALE"));
        assert_eq!(field(&calls[2].fields, "channel"), Some("U0APPROVER"));

        // Cached entry is now D0FRESH on the next call.
        state.calls.lock().expect("lock").clear();
        let post3 = slack
            .post("xoxb-example", &sample_message(None, Vec::new()))
            .await
            .expect("uses newly cached D0FRESH");
        assert_eq!(post3.channel, "D0FRESH");
        assert_eq!(field(&state.calls()[1].fields, "channel"), Some("D0FRESH"));
        server.abort();
    }

    #[tokio::test]
    async fn invalid_auth_fails_without_fallback() {
        let state = MockSlackState::new("D0FALLBACK");
        *state.open_error.lock().expect("lock") = Some("invalid_auth".to_owned());
        let (slack, server) = spawn_mock_slack(state.clone()).await;
        let err = slack
            .post("xoxb-example", &sample_message(None, Vec::new()))
            .await
            .expect_err("invalid_auth must not fall back");
        assert!(matches!(err, ChannelError::Refused(msg) if msg.contains("invalid_auth")));
        let calls = state.calls();
        assert_eq!(
            calls.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
            ["/conversations.open"]
        );
        server.abort();
    }
}
