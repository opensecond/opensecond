//! Thin kernel bridge connecting Perceive's per-turn lift feed to Focus's semantic extractors.
//! The HTTP structured extractor (`HttpTurnExtractor`) lives inside `opensecond-plugin-focus`.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_api::builtin_ai::BuiltinAiMode;
use opensecond_core::{MessageId, RoomId};
pub use opensecond_plugin_focus::http_extractor::{HttpTurnExtractor, reading_messages};
use opensecond_plugin_focus::semantic::{
    ExtractionError, ExtractionInput, FocusExtraction, FocusReadingMode, LiftVerdict,
    LiftedTurnSignal, PerceiveSignalSource, ReadingState, ReadingSwitch, StructuredTurnExtractor,
    TurnExtraction,
};
use opensecond_plugin_perceive::{PerceiveFocusFeed, PerceiveFocusSignal, PerceiveFocusVerdict};
use serde_json::Value;

use crate::config::{FOCUS_EXTRACTOR_KEY, FocusExtractorConfig};
use crate::services::agent_turns::{FocusSignalFeed, SmartFocusSignal};
use crate::services::builtin_ai::{AiError, BuiltinAi, LocalAiReadiness, SIGN_IN_HINT};

/// Extra wait past Perceive's own inference timeout before Focus gives up on its lift.
const PERCEIVE_GRACE: Duration = Duration::from_millis(500);

/// Maps a [`BuiltinAiMode`] into Focus's [`FocusReadingMode`].
const fn reading_mode(mode: BuiltinAiMode) -> FocusReadingMode {
    match mode {
        BuiltinAiMode::EmberLite => FocusReadingMode::AutoLite,
        BuiltinAiMode::Local => FocusReadingMode::PerceiveLocal,
        BuiltinAiMode::Custom => FocusReadingMode::CustomEndpoint,
        BuiltinAiMode::Off => FocusReadingMode::ManualAndTasksOnly,
    }
}

/// Builds chat-completion messages for testing a built-in AI setting on a sample turn.
pub(crate) fn sample_reading_messages(turn_text: &str) -> Result<Value, String> {
    let input = ExtractionInput {
        turn_text: turn_text.to_owned(),
        ..ExtractionInput::default()
    };
    reading_messages(&input).map_err(|err| err.to_string())
}

/// Strictly validates a raw model answer against `turn_text`.
pub(crate) fn validate_sample_reading(turn_text: &str, raw: &str) -> Result<(), String> {
    let input = ExtractionInput {
        turn_text: turn_text.to_owned(),
        ..ExtractionInput::default()
    };
    TurnExtraction::parse_strict(raw, &input)
        .map(|_| ())
        .map_err(|err| err.to_string())
}

impl ReadingSwitch for BuiltinAi {
    fn load(&self) -> BoxFuture<'_, ()> {
        Box::pin(Self::load(self))
    }

    fn state(&self) -> ReadingState {
        let mode = self.configured_mode();
        let signed_in = self.is_signed_in();
        let (structured_ready, hint) = match mode {
            BuiltinAiMode::EmberLite => (signed_in, (!signed_in).then(|| SIGN_IN_HINT.to_owned())),
            BuiltinAiMode::Custom => {
                let ready = self.has_custom_url();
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
            enabled: self.is_focus_enabled(),
            configured: reading_mode(mode),
            structured_ready,
            hint,
        }
    }

    fn set_enabled(&self, enabled: bool) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(self.set_focus_enabled(enabled))
    }
}

impl StructuredTurnExtractor for BuiltinAi {
    fn extract<'a>(
        &'a self,
        input: &'a ExtractionInput,
    ) -> BoxFuture<'a, Result<String, ExtractionError>> {
        Box::pin(async move {
            self.complete("focus", reading_messages(input)?, 700, true, self.timeout())
                .await
                .map_err(|err| match err {
                    AiError::Malformed(why) => ExtractionError::Malformed(why),
                    other => ExtractionError::Unavailable(other.to_string()),
                })
        })
    }
}

/// The structured endpoint `config` names, if any (tier 2).
#[must_use]
pub fn structured_extractor(
    config: &FocusExtractorConfig,
    secrets_dir: &std::path::Path,
    client: &reqwest::Client,
) -> Option<Arc<dyn StructuredTurnExtractor>> {
    config.focus_extractor_url.as_deref().map(|url| {
        Arc::new(HttpTurnExtractor::new(
            client.clone(),
            url,
            config.focus_extractor_model.clone(),
            Some(secrets_dir.join(FOCUS_EXTRACTOR_KEY)),
            config.focus_extractor_timeout,
        )) as Arc<dyn StructuredTurnExtractor>
    })
}

/// Focus's extractors: Perceive's feed and optional `structured` tier 2 endpoint.
#[must_use]
pub fn focus_extraction(
    feed: PerceiveFocusFeed,
    structured: Option<Arc<dyn StructuredTurnExtractor>>,
) -> FocusExtraction {
    FocusExtraction {
        perceive: Some(Arc::new(PerceiveFocusBridge::new(feed))),
        structured,
        switch: None,
    }
}

/// Focus's extractors under the owner's built-in AI setting.
#[must_use]
pub fn switched_focus_extraction(feed: PerceiveFocusFeed, ai: &BuiltinAi) -> FocusExtraction {
    FocusExtraction {
        perceive: Some(Arc::new(PerceiveFocusBridge::new(feed))),
        structured: Some(Arc::new(ai.clone())),
        switch: Some(Arc::new(ai.clone())),
    }
}

/// Tier 1: Perceive's lift of each turn, as Focus, Built-in AI, and `listen` Agents read it.
#[derive(Clone, Debug)]
pub struct PerceiveFocusBridge {
    feed: PerceiveFocusFeed,
}

impl PerceiveFocusBridge {
    /// Reads `feed`.
    #[must_use]
    pub const fn new(feed: PerceiveFocusFeed) -> Self {
        Self { feed }
    }
}

fn to_smart_signal(signal: PerceiveFocusSignal) -> SmartFocusSignal {
    SmartFocusSignal {
        accepted: signal.verdict == PerceiveFocusVerdict::Accept,
        confidence: signal.calibrated_confidence,
        dialogue_act: signal.dialogue_act,
        topic_cues: signal.topic_cues,
    }
}

impl LocalAiReadiness for PerceiveFocusBridge {
    fn is_ready(&self) -> bool {
        self.feed.is_ready()
    }

    fn signal_feed(&self) -> Option<Arc<dyn FocusSignalFeed>> {
        Some(Arc::new(self.clone()))
    }
}

impl FocusSignalFeed for PerceiveFocusBridge {
    fn peek(&self, message: MessageId) -> Option<SmartFocusSignal> {
        self.feed.peek(message).map(to_smart_signal)
    }

    fn can_observe(&self) -> bool {
        self.feed.can_observe()
    }

    fn observe_and_wait(
        &self,
        room: RoomId,
        message: MessageId,
        created_at: jiff::Timestamp,
        timeout: Duration,
    ) -> BoxFuture<'_, Option<SmartFocusSignal>> {
        Box::pin(async move {
            if let Err(err) = self.feed.observe_message(room, message, created_at).await {
                tracing::debug!(%room, message = %message, %err, "immediate Perceive observation failed");
            }
            self.feed
                .observe(message, timeout)
                .await
                .map(to_smart_signal)
        })
    }
}

impl PerceiveSignalSource for PerceiveFocusBridge {
    fn is_ready(&self) -> bool {
        self.feed.is_ready()
    }

    fn lifted_turn(
        &self,
        _room: RoomId,
        message: MessageId,
    ) -> BoxFuture<'_, Option<LiftedTurnSignal>> {
        Box::pin(async move {
            let wait = self.feed.inference_timeout() + PERCEIVE_GRACE;
            let signal = self.feed.wait_for(message, wait).await?;
            Some(LiftedTurnSignal {
                verdict: match signal.verdict {
                    PerceiveFocusVerdict::Accept => LiftVerdict::Accept,
                    PerceiveFocusVerdict::Abstain => LiftVerdict::Abstain,
                    PerceiveFocusVerdict::Escalate => LiftVerdict::Escalate,
                    PerceiveFocusVerdict::Unavailable => LiftVerdict::Unavailable,
                },
                dialogue_act: signal.dialogue_act,
                topic_cues: signal.topic_cues,
                step_completion_cue: signal.step_completion_cue,
                interruption_cue: signal.interruption_cue,
                confidence: signal.calibrated_confidence,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::ember_lite::EmberLite;

    #[tokio::test]
    async fn reading_switch_tracks_builtin_ai_mode_and_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let ai = BuiltinAi::new(
            &FocusExtractorConfig::default(),
            dir.path(),
            &reqwest::Client::new(),
            EmberLite::default(),
        );
        let state = ai.state();
        assert!(state.enabled);
        assert_eq!(state.configured, FocusReadingMode::AutoLite);
        assert!(!state.structured_ready);
        assert_eq!(state.hint.as_deref(), Some(SIGN_IN_HINT));
        ai.set_enabled(false).await.unwrap();
        assert!(!ai.state().enabled);
    }
}
