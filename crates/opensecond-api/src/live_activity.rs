//! `POST` and `DELETE /api/push/live-activity`: the tokens an iPhone gives the server to show
//! live activities with.
//!
//! An iPhone has one token that starts activities on it, and one more for each activity it
//! shows. It registers the first without an `activityKey`, and each of the others with the key
//! of the activity it updates: `task-<id>` for a task's work, `room-<id>` for a turn in a room.
//! From then on the server starts, updates and ends the activity by push, as the work moves
//! along. The answer is `{ "ok": true }` ([`OkReply`](crate::error::OkReply)), or 400 with an
//! [`ErrorBody`](crate::error::ErrorBody).
//!
//! What the pushes carry is what the app's own `ActivityAttributes` type decodes: the
//! attributes `roomId`, `threadId`, `taskId`, `channelTitle`, `agentName` and `deepLinkUrl`, and
//! the content state `title`, `stepTitle`, `status` (`working`, `waiting`, `done` or
//! `blocked`), `stepsDone`, `stepsTotal` and `updatedAtEpochSeconds`.
//!
//! A server that does this lists
//! [`FEATURE_LIVE_ACTIVITIES`](crate::compat::FEATURE_LIVE_ACTIVITIES) in the state's
//! `features`.

use serde::{Deserialize, Serialize};

/// `POST /api/push/live-activity`: one of an iPhone's live activity tokens.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct LiveActivityRegistration {
    /// The token, in hex digits. Left out, it is no token, and refused as one.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub token: String,
    /// The activity the token updates (`task-12`, `room-3`); left out for the token that starts
    /// activities on this iPhone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub activity_key: Option<String>,
    /// The push service it is for: `"production"` for a release build; anything else, or
    /// nothing, is the sandbox (a development build).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub env: Option<String>,
}

/// `DELETE /api/push/live-activity`'s query: which token to forget.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
pub struct LiveActivityQuery {
    /// The activity that is gone from the phone; left out: every token of this iPhone, so the
    /// server shows it no more activities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_key: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registration_reads_with_and_without_its_activity() {
        let start: LiveActivityRegistration = serde_json::from_str(r#"{"token":"ab"}"#).unwrap();
        assert_eq!((start.activity_key, start.env), (None, None));
        let one: LiveActivityRegistration =
            serde_json::from_str(r#"{"token":"ab","activityKey":"task-12","env":"production"}"#)
                .unwrap();
        assert_eq!(one.activity_key.as_deref(), Some("task-12"));
        assert_eq!(one.env.as_deref(), Some("production"));
    }
}
