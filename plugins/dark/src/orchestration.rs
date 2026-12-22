//! Pure off-the-record Dark Room orchestration, context fitting, local sampling, and wire
//! formatting delegated by `DarkService`.

use jiff::Timestamp;
use opensecond_api::dark::DarkMessage;
use opensecond_core::dark::{self, DarkRole};
use opensecond_plugin_sdk::timestamp_to_api;
use serde_json::{Map, Value, json};

use crate::dto::DarkConfigView;

/// Default local model sampling temperature.
pub const DEFAULT_LOCAL_TEMPERATURE: f64 = 0.1;
/// Default local model top-k value.
pub const DEFAULT_LOCAL_TOP_K: u32 = 50;
/// Default local model repetition penalty.
pub const DEFAULT_LOCAL_REPEAT_PENALTY: f64 = 1.05;
/// Default local model maximum generation tokens.
pub const DEFAULT_LOCAL_MAX_TOKENS: u32 = 8192;
/// Maximum number of characters kept in an error stream event.
pub const ERROR_MAX_CHARS: usize = 300;

/// Returns default [`DarkConfigView`] matching the original server sampling and routing defaults.
#[must_use]
pub fn default_dark_config() -> DarkConfigView {
    DarkConfigView {
        prefer_local: true,
        allow_cloud_fallback: true,
        local_temperature: DEFAULT_LOCAL_TEMPERATURE,
        local_top_k: DEFAULT_LOCAL_TOP_K,
        local_repeat_penalty: DEFAULT_LOCAL_REPEAT_PENALTY,
        local_max_tokens: DEFAULT_LOCAL_MAX_TOKENS,
    }
}

/// Validates and trims user input, returning `None` when blank.
#[must_use]
pub fn validate_user_text(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Computes `(model, place)` display strings for `GET /api/dark`.
#[must_use]
pub fn format_model_and_place(cloud_label: &str, local_label: Option<&str>) -> (String, String) {
    match local_label {
        Some(local) => (
            local.to_owned(),
            format!("{local} on your own machine ({cloud_label} when it's offline)"),
        ),
        None => (cloud_label.to_owned(), cloud_label.to_owned()),
    }
}

/// Builds the local model sampling parameter map from `config`.
#[must_use]
pub fn build_local_sampling(config: &DarkConfigView) -> Map<String, Value> {
    let Value::Object(sampling) = json!({
        "temperature": config.local_temperature,
        "top_k": config.local_top_k,
        "repeat_penalty": config.local_repeat_penalty,
        "max_tokens": config.local_max_tokens,
    }) else {
        return Map::new();
    };
    sampling
}

/// Splits `max_tokens` out of `sampling` for `ChatRequest`.
#[must_use]
pub fn split_max_tokens(mut sampling: Map<String, Value>) -> (Option<u32>, Map<String, Value>) {
    let max_tokens = sampling
        .get("max_tokens")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());
    sampling.remove("max_tokens");
    (max_tokens, sampling)
}

/// Slices `items` to the suffix that fits inside the local model's character budget (`dark::fit`).
#[must_use]
pub fn fit_local_history<T: Clone>(items: &[T], char_len: impl Fn(&T) -> usize) -> Vec<T> {
    let lengths: Vec<usize> = items.iter().map(char_len).collect();
    items[dark::fit(&lengths)..].to_vec()
}

/// Strips fallback markers from prior assistant replies before sending history back to a model.
#[must_use]
pub fn prepare_history_content(role: DarkRole, text: &str) -> String {
    match role {
        DarkRole::User => text.to_owned(),
        DarkRole::Assistant => dark::unmarked(text).to_owned(),
    }
}

/// Selects the fallback header shown when the cloud model answers in place of local.
#[must_use]
pub const fn fallback_mark(local_was_up: bool) -> &'static str {
    if local_was_up {
        dark::FALLBACK_ERROR
    } else {
        dark::FALLBACK
    }
}

/// Prepends `mark` to `reply_text` so fallback provenance persists in stored history.
#[must_use]
pub fn format_fallback_reply(mark: &str, reply_text: &str) -> String {
    format!("{mark}{reply_text}")
}

/// Truncates an error string safely on Unicode scalar boundaries to [`ERROR_MAX_CHARS`].
#[must_use]
pub fn truncate_error(error: &str) -> String {
    error.chars().take(ERROR_MAX_CHARS).collect()
}

/// Formats one stored Dark Room line into its wire [`DarkMessage`].
#[must_use]
pub fn format_dark_message(id: i64, role: DarkRole, text: String, at: Timestamp) -> DarkMessage {
    DarkMessage {
        id: opensecond_api::ids::DarkMessageId::new(id),
        role: role.as_str().into(),
        text,
        at: timestamp_to_api(at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_place_and_fallback_marks_match_contract() {
        assert_eq!(
            format_model_and_place("Cloud", Some("Local")),
            (
                "Local".to_owned(),
                "Local on your own machine (Cloud when it's offline)".to_owned()
            )
        );
        assert_eq!(
            format_model_and_place("Cloud", None),
            ("Cloud".to_owned(), "Cloud".to_owned())
        );
        assert_eq!(fallback_mark(false), dark::FALLBACK);
        assert_eq!(fallback_mark(true), dark::FALLBACK_ERROR);
    }

    #[test]
    fn unmarked_history_sampling_and_truncation_preserve_semantics() {
        let marked = format!("{}Secret answer", dark::FALLBACK);
        assert_eq!(
            prepare_history_content(DarkRole::Assistant, &marked),
            "Secret answer"
        );
        assert_eq!(
            prepare_history_content(DarkRole::User, "  hello  "),
            "  hello  "
        );
        assert_eq!(validate_user_text("   "), None);
        assert_eq!(validate_user_text("  hi  "), Some("hi"));

        let sampling = build_local_sampling(&default_dark_config());
        let (max_tok, rest) = split_max_tokens(sampling);
        assert_eq!(max_tok, Some(8192));
        assert_eq!(rest["temperature"], 0.1);
        assert_eq!(rest["top_k"], 50);

        let long_err = "x".repeat(400);
        assert_eq!(truncate_error(&long_err).chars().count(), ERROR_MAX_CHARS);
    }
}
