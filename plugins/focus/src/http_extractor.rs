//! Tier-2 HTTP chat completions structured turn extractor owned by `opensecond-plugin-focus`.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::semantic::{ExtractionError, ExtractionInput, StructuredTurnExtractor};

/// Most bytes of an extractor answer read.
const ANSWER_LIMIT: usize = 64 << 10;

/// What the structured endpoint is told to answer.
const SYSTEM_PROMPT: &str = r#"You read one message from the owner of a chat workspace and say what it does to their line of work. Answer with exactly one JSON object and nothing else.

Fields:
- "speech_act": one of
  "chitchat_ack" (acknowledgement, thanks, approval, opinion or small talk: "yes please", "okay I like the third but"),
  "meta_question" (a question about the conversation or the assistant's own work: "is it finished?"),
  "continue_active" (more work on the active frame),
  "resume_frame" (back to a suspended frame; set target_frame_id),
  "new_workstream" (a genuinely new goal with concrete work to do),
  "complete_active" (the active frame's goal is reached),
  "step_update" (progress on steps of the active frame; list them in completed_step_ids).
- "confidence": number from 0 to 1.
- "target_frame_id": id of the frame the message is about, or null. Only ids given in the input.
- "frame_scores": object mapping frame ids given in the input to how strongly the message belongs to each (0 to 1).
- "synthesized_title": for new_workstream only, a clean 3 to 7 word title in your own words. Never copy the message, its typos or its filler.
- "goal_summary": for new_workstream, one sentence stating the goal.
- "steps": for new_workstream (or a frame without steps), 1 to 8 concrete ordered steps, short imperative lines.
- "completed_step_ids": ids of active-frame steps the message reports done. Only ids given in the input.

When unsure, prefer chitchat_ack or meta_question with a low confidence: an unchanged focus is better than a wrong one."#;

/// Tier 2: a chat completions endpoint answering strict JSON readings, not streamed.
#[derive(Clone)]
pub struct HttpTurnExtractor {
    client: reqwest::Client,
    url: String,
    model: Option<String>,
    key_file: Option<PathBuf>,
    timeout: Duration,
}

impl fmt::Debug for HttpTurnExtractor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpTurnExtractor")
            .field("url", &self.url)
            .field("model", &self.model)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl HttpTurnExtractor {
    /// The endpoint at `base` (`/chat/completions` is added), reached with `client`, asking
    /// for `model` and sending the key in `key_file` (read at every call) when it is there.
    #[must_use]
    pub fn new(
        client: reqwest::Client,
        base: &str,
        model: Option<String>,
        key_file: Option<PathBuf>,
        timeout: Duration,
    ) -> Self {
        let base = base.trim_end_matches('/');
        let url = if base.ends_with("/chat/completions") {
            base.to_owned()
        } else {
            format!("{base}/chat/completions")
        };
        Self {
            client,
            url,
            model,
            key_file,
            timeout,
        }
    }

    async fn key(&self) -> Result<Option<String>, ExtractionError> {
        let Some(file) = &self.key_file else {
            return Ok(None);
        };
        match tokio::fs::read_to_string(file).await {
            Ok(key) => Ok(Some(key.trim().to_owned()).filter(|key| !key.is_empty())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(ExtractionError::Unavailable(format!(
                "reading the extractor key: {error}"
            ))),
        }
    }

    fn body(&self, input: &ExtractionInput) -> Result<Value, ExtractionError> {
        let mut body = json!({
            "temperature": 0,
            "max_tokens": 700,
            "response_format": { "type": "json_object" },
            "messages": reading_messages(input)?,
        });
        if let (Some(model), Some(obj)) = (&self.model, body.as_object_mut()) {
            obj.insert("model".to_owned(), Value::String(model.clone()));
        }
        Ok(body)
    }

    async fn call(&self, input: &ExtractionInput) -> Result<String, ExtractionError> {
        let mut request = self.client.post(&self.url).json(&self.body(input)?);
        if let Some(key) = self.key().await? {
            request = request.bearer_auth(key);
        }
        let response = request
            .send()
            .await
            .map_err(|err| ExtractionError::Unavailable(err.without_url().to_string()))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|err| ExtractionError::Unavailable(err.without_url().to_string()))?;
        if !status.is_success() {
            return Err(ExtractionError::Unavailable(format!(
                "the extractor answered {status}"
            )));
        }
        if bytes.len() > ANSWER_LIMIT {
            return Err(ExtractionError::Malformed("answer too long".to_owned()));
        }
        answer_content(&bytes)
    }
}

/// The system prompt and `input`, as a chat's messages.
///
/// # Errors
///
/// [`ExtractionError::Unavailable`] when `input` cannot be serialized.
pub fn reading_messages(input: &ExtractionInput) -> Result<Value, ExtractionError> {
    let user = serde_json::to_string(input)
        .map_err(|err| ExtractionError::Unavailable(err.to_string()))?;
    Ok(json!([
        { "role": "system", "content": SYSTEM_PROMPT },
        { "role": "user", "content": user },
    ]))
}

fn answer_content(bytes: &[u8]) -> Result<String, ExtractionError> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|err| ExtractionError::Malformed(err.to_string()))?;
    value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| ExtractionError::Malformed("no message content in the answer".to_owned()))
}

impl StructuredTurnExtractor for HttpTurnExtractor {
    fn extract<'a>(
        &'a self,
        input: &'a ExtractionInput,
    ) -> BoxFuture<'a, Result<String, ExtractionError>> {
        Box::pin(async move {
            tokio::time::timeout(self.timeout, self.call(input))
                .await
                .unwrap_or_else(|_| {
                    Err(ExtractionError::Unavailable(format!(
                        "no answer within {} s",
                        self.timeout.as_secs()
                    )))
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use axum::Json;
    use axum::routing::post;

    use super::*;
    use crate::semantic::{SpeechAct, TurnExtraction};

    #[expect(
        clippy::disallowed_methods,
        reason = "a stand-in model endpoint for the test, not an API route"
    )]
    async fn serve(answer: Value) -> String {
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            post(move |Json(body): Json<Value>| {
                let answer = answer.clone();
                async move {
                    assert_eq!(body["response_format"]["type"], "json_object");
                    assert_eq!(body["model"], "tiny");
                    Json(answer)
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}/v1")
    }

    fn test_client() -> reqwest::Client {
        #[expect(
            deprecated,
            reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
        )]
        let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth();
        reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .no_proxy()
            .build()
            .unwrap()
    }

    #[tokio::test]
    async fn reads_the_first_choice_and_focus_validates_it() {
        let content = r#"{"speech_act":"new_workstream","confidence":0.9,
            "synthesized_title":"Staging deploy pipeline",
            "goal_summary":"Set up staging deploys.","steps":["Write config"]}"#;
        let base = serve(json!({ "choices": [{ "message": { "content": content } }] })).await;
        let extractor = HttpTurnExtractor::new(
            test_client(),
            &base,
            Some("tiny".to_owned()),
            None,
            Duration::from_secs(5),
        );
        let input = ExtractionInput {
            turn_text: "set up staging deploys please".to_owned(),
            ..ExtractionInput::default()
        };
        let raw = extractor.extract(&input).await.unwrap();
        let parsed = TurnExtraction::parse_strict(&raw, &input).unwrap();
        assert_eq!(parsed.speech_act, SpeechAct::NewWorkstream);
        assert_eq!(parsed.synthesized_title, "Staging deploy pipeline");
    }

    #[tokio::test]
    async fn an_answer_without_content_is_malformed() {
        let base = serve(json!({ "choices": [] })).await;
        let extractor = HttpTurnExtractor::new(
            test_client(),
            &base,
            Some("tiny".to_owned()),
            None,
            Duration::from_secs(5),
        );
        let err = extractor
            .extract(&ExtractionInput::default())
            .await
            .unwrap_err();
        assert!(matches!(err, ExtractionError::Malformed(_)));
    }

    #[tokio::test]
    async fn an_unreachable_endpoint_is_unavailable() {
        let extractor = HttpTurnExtractor::new(
            test_client(),
            "http://127.0.0.1:9/v1",
            None,
            None,
            Duration::from_secs(2),
        );
        let err = extractor
            .extract(&ExtractionInput::default())
            .await
            .unwrap_err();
        assert!(matches!(err, ExtractionError::Unavailable(_)));
    }
}
