//! Speech-to-text and realtime voice provider traits and `OpenAiVoice` implementation.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use futures_util::future::BoxFuture;
use opensecond_api::voice::ASK_TOOL;
use serde_json::{Value, json};

/// The secrets folder's file with the speech provider's API key.
pub const KEY_FILE: &str = "openai-api-key";

/// How long a call to the provider may take (a ten-minute recording takes a while).
const PROVIDER_WAIT: Duration = Duration::from_secs(120);
/// How long a voice call's key works, in seconds.
const KEY_SECONDS: u64 = 600;
/// The longest answer read from the provider (a transcript of a long recording is the largest).
const ANSWER_LIMIT: usize = 4 << 20;
/// The boundary between a multipart form's parts.
const BOUNDARY: &str = "opensecond-form-6f1c0b9a4e";

/// Why the voice provider did not do it.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct VoiceError(pub String);

/// A key for one realtime voice call.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceKey {
    /// The key.
    pub key: String,
    /// When it stops working, in seconds since the epoch.
    pub expires_at: f64,
    /// The model the session runs.
    pub model: String,
}

/// What turns speech into text.
pub trait SpeechToText: fmt::Debug + Send + Sync {
    /// Whether it is set up (dictation shows only then).
    fn ready(&self) -> BoxFuture<'_, bool>;

    /// What `audio` (a file called `name`) says; `prompt` says what to expect (names to spell).
    fn transcribe(
        &self,
        audio: Bytes,
        name: String,
        prompt: String,
    ) -> BoxFuture<'_, Result<String, VoiceError>>;
}

/// What runs realtime voice calls.
pub trait RealtimeVoice: fmt::Debug + Send + Sync {
    /// A key for one call, with the session set up: `instructions`, and the one tool
    /// ([`ASK_TOOL`]).
    fn session(&self, instructions: String) -> BoxFuture<'_, Result<VoiceKey, VoiceError>>;
}

/// No provider set up.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoVoice;

impl SpeechToText for NoVoice {
    fn ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { false })
    }

    fn transcribe(
        &self,
        _audio: Bytes,
        _name: String,
        _prompt: String,
    ) -> BoxFuture<'_, Result<String, VoiceError>> {
        Box::pin(async { Err(not_set_up()) })
    }
}

impl RealtimeVoice for NoVoice {
    fn session(&self, _instructions: String) -> BoxFuture<'_, Result<VoiceKey, VoiceError>> {
        Box::pin(async { Err(not_set_up()) })
    }
}

fn not_set_up() -> VoiceError {
    VoiceError("no speech provider is set up on this server yet".to_owned())
}

/// How the `OpenAI` provider is configured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenAiConfig {
    /// The API's base URL, without a final `/` (`https://api.openai.com/v1`).
    pub url: String,
    /// The file with the API key.
    pub key_file: PathBuf,
    /// The realtime model for calls.
    pub voice_model: String,
    /// The speech-to-text model.
    pub transcribe_model: String,
    /// The realtime voice.
    pub voice: String,
}

/// `OpenAI`'s realtime voice and speech to text.
#[derive(Clone, Debug)]
pub struct OpenAiVoice {
    inner: Arc<OpenAiInner>,
}

struct OpenAiInner {
    config: OpenAiConfig,
    client: reqwest::Client,
}

impl fmt::Debug for OpenAiInner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiInner")
            .field("url", &self.config.url)
            .finish_non_exhaustive()
    }
}

impl OpenAiVoice {
    /// The provider configured with `config`, reached with `client`.
    #[must_use]
    pub fn new(config: OpenAiConfig, client: reqwest::Client) -> Self {
        Self {
            inner: Arc::new(OpenAiInner { config, client }),
        }
    }

    /// Posts `body` (of `content_type`) to the API's `path`: its JSON.
    async fn post(
        &self,
        path: &'static str,
        content_type: String,
        body: Vec<u8>,
    ) -> Result<Value, VoiceError> {
        self.inner.post(path, &content_type, body).await
    }
}

impl OpenAiInner {
    /// The key, read now; empty when there is none.
    async fn key(&self) -> String {
        tokio::fs::read_to_string(&self.config.key_file)
            .await
            .map_or_default(|key| key.trim().to_owned())
    }

    async fn post(
        &self,
        path: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> Result<Value, VoiceError> {
        let key = self.key().await;
        if key.is_empty() {
            return Err(VoiceError("no OpenAI key on the server yet".to_owned()));
        }
        let failed = |error: reqwest::Error| {
            VoiceError(if error.is_timeout() {
                "The operation was aborted due to timeout".to_owned()
            } else {
                "fetch failed".to_owned()
            })
        };
        let response = self
            .client
            .post(format!("{}{path}", self.config.url))
            .bearer_auth(&key)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .timeout(PROVIDER_WAIT)
            .body(body)
            .send()
            .await
            .map_err(failed)?;
        let status = response.status().as_u16();
        let (bytes, cut) = read_body(response, ANSWER_LIMIT).await.map_err(failed)?;
        let parsed: Value = if cut {
            json!({})
        } else {
            serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}))
        };
        if !(200..300).contains(&status) {
            let reason = parsed
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("no reason");
            return Err(VoiceError(format!("OpenAI said {status}: {reason}")));
        }
        Ok(parsed)
    }
}

impl SpeechToText for OpenAiVoice {
    fn ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { !self.inner.key().await.is_empty() })
    }

    fn transcribe(
        &self,
        audio: Bytes,
        name: String,
        prompt: String,
    ) -> BoxFuture<'_, Result<String, VoiceError>> {
        Box::pin(async move {
            let mut fields = vec![("model", self.inner.config.transcribe_model.clone())];
            if !prompt.is_empty() {
                fields.push(("prompt", prompt));
            }
            let (content_type, body) = form(&name, &audio, &fields);
            let answer = self
                .post("/audio/transcriptions", content_type, body)
                .await?;
            Ok(answer.get("text").map_or_default(|text| {
                text.as_str()
                    .map_or_else(|| text.to_string(), str::to_owned)
            }))
        })
    }
}

impl RealtimeVoice for OpenAiVoice {
    fn session(&self, instructions: String) -> BoxFuture<'_, Result<VoiceKey, VoiceError>> {
        Box::pin(async move {
            let config = &self.inner.config;
            let body = json!({
                "expires_after": { "anchor": "created_at", "seconds": KEY_SECONDS },
                "session": {
                    "type": "realtime",
                    "model": config.voice_model,
                    "instructions": instructions,
                    "audio": {
                        "input": {
                            "format": { "type": "audio/pcm", "rate": 24000 },
                            "noise_reduction": { "type": "near_field" },
                            "transcription": { "model": config.transcribe_model },
                            "turn_detection": { "type": "semantic_vad", "eagerness": "medium" },
                        },
                        "output": {
                            "format": { "type": "audio/pcm", "rate": 24000 },
                            "voice": config.voice,
                        },
                    },
                    "tools": [{
                        "type": "function",
                        "name": ASK_TOOL,
                        "description": "Ask the real assistant, who has the user's messages, \
                            calendar, work and memory, and can act. Pass what the user wants, in \
                            their words plus any detail from the call.",
                        "parameters": {
                            "type": "object",
                            "properties": { "request": { "type": "string" } },
                            "required": ["request"],
                        },
                    }],
                    "tool_choice": "auto",
                },
            });
            let answer = self
                .post(
                    "/realtime/client_secrets",
                    "application/json".to_owned(),
                    body.to_string().into_bytes(),
                )
                .await?;
            Ok(VoiceKey {
                key: answer
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                expires_at: answer
                    .get("expires_at")
                    .and_then(Value::as_f64)
                    .unwrap_or(f64::NAN),
                model: config.voice_model.clone(),
            })
        })
    }
}

/// A multipart form: the file `name` with `audio` (no type of its own), then `fields` (line
/// breaks as CRLF); its content type and body.
fn form(name: &str, audio: &[u8], fields: &[(&str, String)]) -> (String, Vec<u8>) {
    let escape = |s: &str| {
        s.replace('\n', "%0A")
            .replace('\r', "%0D")
            .replace('"', "%22")
    };
    let name = if name.is_empty() {
        "dictation.m4a"
    } else {
        name
    };
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n",
            escape(name)
        )
        .as_bytes(),
    );
    body.extend_from_slice(audio);
    body.extend_from_slice(b"\r\n");
    for (field, value) in fields {
        let value = value
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\n', "\r\n");
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{value}\r\n",
                escape(field)
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), body)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_has_the_file_then_its_fields() {
        let (content_type, body) = form(
            "memo \"1\".m4a",
            b"AUDIO",
            &[("model", "m".to_owned()), ("prompt", "a\nb".to_owned())],
        );
        assert_eq!(
            content_type,
            format!("multipart/form-data; boundary={BOUNDARY}")
        );
        let body = String::from_utf8(body).unwrap();
        assert!(body.contains(
            "filename=\"memo %221%22.m4a\"\r\nContent-Type: application/octet-stream\r\n\r\nAUDIO\r\n"
        ));
        assert!(body.contains("name=\"prompt\"\r\n\r\na\r\nb\r\n"));
        assert!(body.ends_with(&format!("--{BOUNDARY}--\r\n")));
        let (_, unnamed) = form("", b"", &[]);
        assert!(
            String::from_utf8(unnamed)
                .unwrap()
                .contains("dictation.m4a")
        );
    }
}
