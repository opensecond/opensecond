//! Thin kernel bridge connecting Perceive's per-turn lift feed to Focus's semantic extractors.
//! The HTTP structured extractor (`HttpTurnExtractor`) lives inside `opensecond-plugin-focus`.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_core::{MessageId, RoomId};
pub use opensecond_plugin_focus::http_extractor::{HttpTurnExtractor, reading_messages};
use opensecond_plugin_focus::semantic::{
    FocusExtraction, LiftVerdict, LiftedTurnSignal, PerceiveSignalSource, StructuredTurnExtractor,
};
use opensecond_plugin_perceive::{PerceiveFocusFeed, PerceiveFocusVerdict};

use crate::config::{FOCUS_EXTRACTOR_KEY, FocusExtractorConfig};
use crate::services::builtin_ai::BuiltinAi;

/// Extra wait past Perceive's own inference timeout before Focus gives up on its lift.
const PERCEIVE_GRACE: Duration = Duration::from_millis(500);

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

/// Tier 1: Perceive's lift of each turn, as Focus reads it.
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
