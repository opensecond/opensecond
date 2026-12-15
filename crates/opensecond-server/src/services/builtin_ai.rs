//! Built-in AI & Privacy: one setting for how the built-in services (Focus, Memory, guided
//! setup) run their model calls, and Focus's own on/off.
//!
//! - **Ember Lite** (the default): the small hosted model reached with the sign-in the apps
//!   forward, held in memory only ([`EmberLite`]).
//! - **Local**: the on-device model Perceive runs; nothing is sent out.
//! - **Custom**: the owner's own chat completions address and model, its key a secret.
//! - **Off**: no background model calls; Focus follows task plans and pins only.
//!
//! A server started with `--focus-extractor-url` starts on that address until the owner picks
//! otherwise. The choice and Focus's on/off are kept in the settings.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use opensecond_api::builtin_ai::{
    BuiltinAiMode, BuiltinAiTestResult, BuiltinAiUpdate, BuiltinAiView,
};
use opensecond_db::{SettingKey, SettingStore};
use opensecond_plugin_focus::semantic::{
    ExtractionError, ExtractionInput, FocusReadingMode, ReadingState, ReadingSwitch,
    StructuredTurnExtractor, TurnExtraction,
};
use opensecond_plugin_perceive::PerceiveFocusFeed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{FOCUS_EXTRACTOR_KEY, FocusExtractorConfig};
use crate::services::ember_lite::{EmberLite, LiteError, content_of};
use crate::services::focus_extraction::reading_messages;
use crate::services::messaging::secrets::Secrets;

/// Where the choice is kept.
const SAVED: SettingKey<SavedAi> = SettingKey::new("builtinAi");
/// Where Focus's on/off is kept.
const FOCUS_ON: SettingKey<bool> = SettingKey::new("focusEnabled");

/// What Focus says while Ember Lite waits for a sign-in.
pub const SIGN_IN_HINT: &str = "Sign in to enable automatic Focus with Ember Lite";

/// A sample message a test reads.
const SAMPLE: &str = "Let's set up nightly backups for the photo library this week";
/// The longest custom address or model id taken.
const FIELD_MAX: usize = 512;
/// The longest key taken.
const KEY_MAX: usize = 4096;
/// Most bytes of a custom model's answer read.
const ANSWER_LIMIT: usize = 64 << 10;

/// Why a built-in model call didn't happen or didn't answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    /// The setting allows no call now (off, local, or Ember Lite without a sign-in).
    #[error("{0}")]
    Off(String),
    /// The model couldn't be reached or answered with an error.
    #[error("{0}")]
    Unavailable(String),
    /// Its answer wasn't a chat completion.
    #[error("{0}")]
    Malformed(String),
}

/// The choice, as kept (the custom key is a secret, not here).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedAi {
    mode: BuiltinAiMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_model: Option<String>,
}

struct Inner {
    lite: EmberLite,
    client: reqwest::Client,
    secrets: Secrets,
    timeout: Duration,
    set_by_server: bool,
    saved: RwLock<SavedAi>,
    focus_on: AtomicBool,
    settings: OnceLock<SettingStore>,
    local: OnceLock<PerceiveFocusFeed>,
}

/// The built-in AI setting, and the model calls it allows. Cheap to clone; clones share it.
#[derive(Clone)]
pub struct BuiltinAi {
    inner: Arc<Inner>,
}

impl fmt::Debug for BuiltinAi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BuiltinAi")
            .field("saved", &self.saved())
            .field("lite", &self.inner.lite)
            .finish_non_exhaustive()
    }
}

/// The plugin's word for `mode`.
const fn reading_mode(mode: BuiltinAiMode) -> FocusReadingMode {
    match mode {
        BuiltinAiMode::EmberLite => FocusReadingMode::AutoLite,
        BuiltinAiMode::Local => FocusReadingMode::PerceiveLocal,
        BuiltinAiMode::Custom => FocusReadingMode::CustomEndpoint,
        BuiltinAiMode::Off => FocusReadingMode::ManualAndTasksOnly,
    }
}

impl BuiltinAi {
    /// The setting `config` starts with, keys in `secrets_dir`, reaching models with `client`
    /// and Ember Lite as `lite`.
    #[must_use]
    pub fn new(
        config: &FocusExtractorConfig,
        secrets_dir: &std::path::Path,
        client: &reqwest::Client,
        lite: EmberLite,
    ) -> Self {
        let from_flags = config
            .focus_extractor_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty());
        let saved = from_flags.map_or_else(SavedAi::default, |url| SavedAi {
            mode: BuiltinAiMode::Custom,
            custom_url: Some(url.to_owned()),
            custom_model: config.focus_extractor_model.clone(),
        });
        Self {
            inner: Arc::new(Inner {
                lite,
                client: client.clone(),
                secrets: Secrets::new(secrets_dir.to_path_buf()),
                timeout: config.focus_extractor_timeout,
                set_by_server: from_flags.is_some(),
                saved: RwLock::new(saved),
                focus_on: AtomicBool::new(true),
                settings: OnceLock::new(),
                local: OnceLock::new(),
            }),
        }
    }

    /// Keeps the choices in `settings` from now on (read back at start).
    pub fn attach(&self, settings: SettingStore) {
        drop(self.inner.settings.set(settings));
    }

    /// Says whether the on-device model is ready by asking `feed`.
    pub fn use_local(&self, feed: PerceiveFocusFeed) {
        drop(self.inner.local.set(feed));
    }

    /// Perceive's feed, when the built-in plugins gave it: the `listen` Agents' relevance gate
    /// reads it too (ADR 0045).
    #[must_use]
    pub fn local_feed(&self) -> Option<PerceiveFocusFeed> {
        self.inner.local.get().cloned()
    }

    /// Ember Lite, as this setting reaches it.
    #[must_use]
    pub fn lite(&self) -> &EmberLite {
        &self.inner.lite
    }

    fn saved(&self) -> SavedAi {
        self.inner
            .saved
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn local_ready(&self) -> bool {
        self.inner
            .local
            .get()
            .is_some_and(PerceiveFocusFeed::is_ready)
    }

    fn key_saved(&self) -> bool {
        self.inner.secrets.dir().join(FOCUS_EXTRACTOR_KEY).is_file()
    }

    /// What runs under `saved` now, and why not the choice when it isn't.
    fn in_effect(&self, saved: &SavedAi) -> (BuiltinAiMode, Option<String>) {
        let fallback = |why: &str| {
            let mode = if self.local_ready() {
                BuiltinAiMode::Local
            } else {
                BuiltinAiMode::Off
            };
            (mode, Some(why.to_owned()))
        };
        match saved.mode {
            BuiltinAiMode::EmberLite if self.inner.lite.signed_in() => {
                (BuiltinAiMode::EmberLite, None)
            }
            BuiltinAiMode::EmberLite => fallback("Sign in to use Ember Lite"),
            BuiltinAiMode::Custom if saved.custom_url.is_some() => (BuiltinAiMode::Custom, None),
            BuiltinAiMode::Custom => fallback("Add your model's address to use it"),
            BuiltinAiMode::Local if self.local_ready() => (BuiltinAiMode::Local, None),
            BuiltinAiMode::Local => (
                BuiltinAiMode::Off,
                Some("The on-device model isn't ready yet".to_owned()),
            ),
            BuiltinAiMode::Off => (BuiltinAiMode::Off, None),
        }
    }

    /// Reads the saved choices.
    pub async fn load(&self) {
        let Some(settings) = self.inner.settings.get() else {
            return;
        };
        match settings.get(&SAVED).await {
            Ok(Some(saved)) => {
                *self
                    .inner
                    .saved
                    .write()
                    .unwrap_or_else(PoisonError::into_inner) = saved;
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "reading the built-in AI setting"),
        }
        match settings.get(&FOCUS_ON).await {
            Ok(Some(on)) => self.inner.focus_on.store(on, Ordering::Relaxed),
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "reading whether Focus is on"),
        }
    }

    /// The setting as `GET /api/settings/builtin-ai` answers it.
    #[must_use]
    pub fn view(&self) -> BuiltinAiView {
        let saved = self.saved();
        let (in_effect, hint) = self.in_effect(&saved);
        BuiltinAiView {
            mode: saved.mode,
            in_effect,
            hint,
            lite_url: self.inner.lite.url().to_owned(),
            signed_in: self.inner.lite.signed_in(),
            local_ready: self.local_ready(),
            custom_url: saved.custom_url,
            custom_model: saved.custom_model,
            custom_key_saved: self.key_saved(),
            set_by_server: self.inner.set_by_server,
        }
    }

    /// `update` checked and tidied into what would be kept.
    fn checked(&self, update: &BuiltinAiUpdate) -> Result<SavedAi, String> {
        let current = self.saved();
        let tidy = |value: &Option<String>, current: Option<String>| match value {
            Some(v) if v.trim().is_empty() => None,
            Some(v) => Some(v.trim().to_owned()),
            None => current,
        };
        let custom_url = tidy(&update.custom_url, current.custom_url);
        let custom_model = tidy(&update.custom_model, current.custom_model);
        if let Some(url) = &custom_url {
            let parsed = reqwest::Url::parse(url)
                .map_err(|_| "The model's address must be a full web address".to_owned())?;
            if !matches!(parsed.scheme(), "http" | "https") || url.len() > FIELD_MAX {
                return Err("The model's address must start with https:// or http://".to_owned());
            }
        }
        if custom_model.as_ref().is_some_and(|m| m.len() > FIELD_MAX) {
            return Err("The model's name is too long".to_owned());
        }
        if update.mode == BuiltinAiMode::Custom && custom_url.is_none() {
            return Err("Add your model's address to use it".to_owned());
        }
        Ok(SavedAi {
            mode: update.mode,
            custom_url,
            custom_model,
        })
    }

    /// Changes the setting (`PUT /api/settings/builtin-ai`).
    ///
    /// # Errors
    ///
    /// A plain sentence when the update can't be used or kept.
    pub async fn set(&self, update: &BuiltinAiUpdate) -> Result<BuiltinAiView, String> {
        let next = self.checked(update)?;
        let secrets = &self.inner.secrets;
        if update.clear_custom_key {
            secrets
                .remove(FOCUS_EXTRACTOR_KEY)
                .await
                .map_err(|_| "The saved key couldn't be removed".to_owned())?;
        }
        if let Some(key) = update
            .custom_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            if key.len() > KEY_MAX {
                return Err("That key is too long".to_owned());
            }
            secrets
                .write(FOCUS_EXTRACTOR_KEY, key)
                .await
                .map_err(|_| "The key couldn't be saved".to_owned())?;
        }
        if let Some(settings) = self.inner.settings.get() {
            settings
                .set(&SAVED, &next)
                .await
                .map_err(|_| "The choice couldn't be saved".to_owned())?;
        }
        *self
            .inner
            .saved
            .write()
            .unwrap_or_else(PoisonError::into_inner) = next;
        Ok(self.view())
    }

    /// Tries `update` (unsaved) or the saved choice on a sample message.
    pub async fn test(&self, update: Option<&BuiltinAiUpdate>) -> BuiltinAiTestResult {
        let saved = match update.map(|u| self.checked(u)) {
            None => self.saved(),
            Some(Ok(saved)) => saved,
            Some(Err(why)) => {
                return BuiltinAiTestResult {
                    ok: false,
                    mode: update.map_or(BuiltinAiMode::default(), |u| u.mode),
                    message: why,
                    latency_ms: None,
                };
            }
        };
        let mode = saved.mode;
        let result = |ok: bool, message: &str| BuiltinAiTestResult {
            ok,
            mode,
            message: message.to_owned(),
            latency_ms: None,
        };
        let who = match mode {
            BuiltinAiMode::Off => {
                return result(true, "Built-in AI is off: no background AI calls are made.");
            }
            BuiltinAiMode::Local if self.local_ready() => {
                return result(
                    true,
                    "The on-device model is ready and reads messages privately.",
                );
            }
            BuiltinAiMode::Local => {
                return result(false, "The on-device model isn't ready yet on this device.");
            }
            BuiltinAiMode::EmberLite if !self.inner.lite.signed_in() => {
                return result(false, "Sign in to use Ember Lite.");
            }
            BuiltinAiMode::EmberLite => "Ember Lite",
            BuiltinAiMode::Custom => "Your model",
        };
        let input = ExtractionInput {
            turn_text: SAMPLE.to_owned(),
            ..ExtractionInput::default()
        };
        let started = Instant::now();
        let reading = match reading_messages(&input) {
            Ok(messages) => self
                .complete_with(&saved, "focus", messages, 700, true, self.inner.timeout)
                .await
                .map_err(|e| e.to_string())
                .and_then(|raw| {
                    TurnExtraction::parse_strict(&raw, &input).map_err(|e| e.to_string())
                }),
            Err(err) => Err(err.to_string()),
        };
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        BuiltinAiTestResult {
            ok: reading.is_ok(),
            mode,
            message: match reading {
                Ok(_) => format!("{who} read a sample message in {latency_ms} ms."),
                Err(err) => format!("{who} couldn't read a sample message: {err}"),
            },
            latency_ms: Some(latency_ms),
        }
    }

    /// One model call for `purpose` under the setting: Ember Lite or the custom model, as
    /// chosen; none while the choice is local or off.
    ///
    /// # Errors
    ///
    /// [`AiError`].
    pub async fn complete(
        &self,
        purpose: &str,
        messages: Value,
        max_tokens: u32,
        json_object: bool,
        timeout: Duration,
    ) -> Result<String, AiError> {
        self.complete_with(
            &self.saved(),
            purpose,
            messages,
            max_tokens,
            json_object,
            timeout,
        )
        .await
    }

    async fn complete_with(
        &self,
        saved: &SavedAi,
        purpose: &str,
        messages: Value,
        max_tokens: u32,
        json_object: bool,
        timeout: Duration,
    ) -> Result<String, AiError> {
        match saved.mode {
            BuiltinAiMode::EmberLite => self
                .inner
                .lite
                .complete(purpose, messages, max_tokens, json_object, timeout)
                .await
                .map_err(|err| match err {
                    LiteError::SignedOut => AiError::Off(err.to_string()),
                    LiteError::Unavailable(_) => AiError::Unavailable(err.to_string()),
                    LiteError::Malformed(why) => AiError::Malformed(why),
                }),
            BuiltinAiMode::Custom => {
                let Some(url) = saved.custom_url.as_deref() else {
                    return Err(AiError::Off("no model address is saved".to_owned()));
                };
                self.custom(
                    url,
                    saved.custom_model.as_deref(),
                    messages,
                    max_tokens,
                    json_object,
                    timeout,
                )
                .await
            }
            BuiltinAiMode::Local | BuiltinAiMode::Off => Err(AiError::Off(
                "background model calls are off in this setting".to_owned(),
            )),
        }
    }

    /// One call to the custom chat completions address `base`.
    async fn custom(
        &self,
        base: &str,
        model: Option<&str>,
        messages: Value,
        max_tokens: u32,
        json_object: bool,
        timeout: Duration,
    ) -> Result<String, AiError> {
        let base = base.trim_end_matches('/');
        let url = if base.ends_with("/chat/completions") {
            base.to_owned()
        } else {
            format!("{base}/chat/completions")
        };
        let mut body = json!({ "temperature": 0, "max_tokens": max_tokens, "messages": messages });
        if json_object {
            body["response_format"] = json!({ "type": "json_object" });
        }
        if let Some(model) = model {
            body["model"] = Value::String(model.to_owned());
        }
        let key = self.inner.secrets.read(FOCUS_EXTRACTOR_KEY).await;
        let call = async {
            let mut request = self.inner.client.post(&url).json(&body);
            if !key.is_empty() {
                request = request.bearer_auth(&key);
            }
            let response = request
                .send()
                .await
                .map_err(|err| AiError::Unavailable(err.without_url().to_string()))?;
            let status = response.status();
            let bytes = response
                .bytes()
                .await
                .map_err(|err| AiError::Unavailable(err.without_url().to_string()))?;
            if !status.is_success() {
                return Err(AiError::Unavailable(format!("the model answered {status}")));
            }
            if bytes.len() > ANSWER_LIMIT {
                return Err(AiError::Malformed("answer too long".to_owned()));
            }
            content_of(&bytes).map_err(|err| AiError::Malformed(err.to_string()))
        };
        tokio::time::timeout(timeout, call)
            .await
            .unwrap_or_else(|_| {
                Err(AiError::Unavailable(format!(
                    "no answer within {} s",
                    timeout.as_secs()
                )))
            })
    }
}

impl ReadingSwitch for BuiltinAi {
    fn load(&self) -> BoxFuture<'_, ()> {
        Box::pin(Self::load(self))
    }

    fn state(&self) -> ReadingState {
        let saved = self.saved();
        let signed_in = self.inner.lite.signed_in();
        let (structured_ready, hint) = match saved.mode {
            BuiltinAiMode::EmberLite => (signed_in, (!signed_in).then(|| SIGN_IN_HINT.to_owned())),
            BuiltinAiMode::Custom => {
                let ready = saved.custom_url.is_some();
                (
                    ready,
                    (!ready)
                        .then(|| "Add your model's address in Built-in AI & Privacy".to_owned()),
                )
            }
            BuiltinAiMode::Local => (
                false,
                Some("The on-device model isn't ready yet".to_owned()),
            ),
            BuiltinAiMode::Off => (false, None),
        };
        ReadingState {
            enabled: self.inner.focus_on.load(Ordering::Relaxed),
            configured: reading_mode(saved.mode),
            structured_ready,
            hint,
        }
    }

    fn set_enabled(&self, enabled: bool) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            if let Some(settings) = self.inner.settings.get() {
                settings
                    .set(&FOCUS_ON, &enabled)
                    .await
                    .map_err(|_| "Focus couldn't be turned on or off".to_owned())?;
            }
            self.inner.focus_on.store(enabled, Ordering::Relaxed);
            Ok(())
        })
    }
}

impl StructuredTurnExtractor for BuiltinAi {
    fn extract<'a>(
        &'a self,
        input: &'a ExtractionInput,
    ) -> BoxFuture<'a, Result<String, ExtractionError>> {
        Box::pin(async move {
            self.complete(
                "focus",
                reading_messages(input)?,
                700,
                true,
                self.inner.timeout,
            )
            .await
            .map_err(|err| match err {
                AiError::Malformed(why) => ExtractionError::Malformed(why),
                other => ExtractionError::Unavailable(other.to_string()),
            })
        })
    }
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
    async fn serve() -> String {
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(body["model"], "small");
                assert_eq!(headers["authorization"], "Bearer sk-test");
                let content = json!({
                    "speech_act": "new_workstream", "confidence": 0.9,
                    "synthesized_title": "Nightly photo backups",
                    "goal_summary": "Back up the photos nightly.", "steps": ["Pick a target"],
                })
                .to_string();
                Json(json!({ "choices": [{ "message": { "content": content } }] }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}/v1")
    }

    fn ai(dir: &std::path::Path, config: &FocusExtractorConfig) -> BuiltinAi {
        BuiltinAi::new(config, dir, &reqwest::Client::new(), EmberLite::default())
    }

    #[tokio::test]
    async fn ember_lite_is_the_default_and_waits_for_a_sign_in() {
        let dir = tempfile::tempdir().unwrap();
        let ai = ai(dir.path(), &FocusExtractorConfig::default());
        let view = ai.view();
        assert_eq!(view.mode, BuiltinAiMode::EmberLite);
        assert_eq!(view.in_effect, BuiltinAiMode::Off);
        assert_eq!(view.hint.as_deref(), Some("Sign in to use Ember Lite"));
        let state = ai.state();
        assert!(state.enabled);
        assert_eq!(state.configured, FocusReadingMode::AutoLite);
        assert!(!state.structured_ready);
        assert_eq!(state.hint.as_deref(), Some(SIGN_IN_HINT));
        assert!(!ai.test(None).await.ok);
        assert!(matches!(
            ai.complete("setup", json!([]), 10, true, Duration::from_secs(1))
                .await,
            Err(AiError::Off(_))
        ));
    }

    #[tokio::test]
    async fn the_server_flags_start_on_a_custom_model_that_reads_and_tests() {
        let dir = tempfile::tempdir().unwrap();
        let config = FocusExtractorConfig {
            focus_extractor_url: Some(serve().await),
            focus_extractor_model: Some("small".to_owned()),
            ..FocusExtractorConfig::default()
        };
        let ai = ai(dir.path(), &config);
        let view = ai
            .set(&BuiltinAiUpdate {
                mode: BuiltinAiMode::Custom,
                custom_key: Some("sk-test".to_owned()),
                ..BuiltinAiUpdate::default()
            })
            .await
            .unwrap();
        assert!(view.set_by_server);
        assert!(view.custom_key_saved);
        assert_eq!(view.in_effect, BuiltinAiMode::Custom);
        let tested = ai.test(None).await;
        assert!(tested.ok, "{tested:?}");
        assert!(
            tested
                .message
                .starts_with("Your model read a sample message")
        );
    }

    #[tokio::test]
    async fn off_and_local_make_no_calls_and_bad_addresses_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let ai = ai(dir.path(), &FocusExtractorConfig::default());
        let refused = ai
            .set(&BuiltinAiUpdate {
                mode: BuiltinAiMode::Custom,
                custom_url: Some("ftp://nope".to_owned()),
                ..BuiltinAiUpdate::default()
            })
            .await
            .unwrap_err();
        assert!(refused.contains("https://"));
        for mode in [BuiltinAiMode::Off, BuiltinAiMode::Local] {
            ai.set(&BuiltinAiUpdate {
                mode,
                ..BuiltinAiUpdate::default()
            })
            .await
            .unwrap();
            assert!(matches!(
                ai.complete("setup", json!([]), 10, true, Duration::from_secs(1))
                    .await,
                Err(AiError::Off(_))
            ));
        }
        assert!(!ai.test(None).await.ok, "local isn't ready here");
        ai.set_enabled(false).await.unwrap();
        assert!(!ai.state().enabled);
    }
}
