//! `POST /api/talk`: say something in a room. The server answers at once; the reply shows up in
//! the chat (and on the live stream while it is written).

use serde::{Deserialize, Serialize};

use crate::chat::ChatFile;
use crate::ids::{MessageId, QueuedId, RoomId};
use crate::time::Timestamp;

/// What sending a message does while a room is already busy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum BusySendMode {
    /// Wait in FIFO order behind the running turn (default).
    #[default]
    Queue,
    /// Cleanly interrupt the running turn and start the new message immediately.
    Interrupt,
}

/// A user message queued behind a room's active turn. It is not in the chat yet: it joins it,
/// as a message of its own, when its turn starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct QueuedMessage {
    /// The queued message's own id (`queueCancel`, `queueRunNow`, `queueEdit` name it).
    pub id: QueuedId,
    /// Short preview snippet shown in the queued messages tray.
    pub text: String,
    /// The message's whole text, for editing it while it waits (blank when it is only files or
    /// quote comments; left out by older servers).
    #[serde(default)]
    pub full_text: String,
    /// When the message was queued.
    pub at: Timestamp,
}

/// Maximum character length of a quoted reply excerpt.
pub const REPLY_QUOTE_MAX: usize = 1_000;

/// Maximum character length of the comment attached to one quote.
pub const QUOTE_COMMENT_MAX: usize = 4_000;

/// Maximum number of quoted messages or excerpts attached to a single reply.
pub const MAX_REPLY_QUOTES: usize = 8;

/// A single message or excerpt quoted by a reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct QuoteInput {
    /// The quoted message's id.
    #[cfg_attr(feature = "validate", garde(dive))]
    pub message_id: MessageId,
    /// Optional exact excerpt selected from the quoted message (trimmed; at most 1 000 characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = REPLY_QUOTE_MAX)))]
    pub excerpt: Option<String>,
    /// Optional comment on this quote in particular (trimmed; at most 4 000 characters). Left
    /// out for a bare quote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = QUOTE_COMMENT_MAX)))]
    pub comment: Option<String>,
}

impl QuoteInput {
    /// Quotes a whole message by id.
    #[must_use]
    pub const fn message(message_id: MessageId) -> Self {
        Self {
            message_id,
            excerpt: None,
            comment: None,
        }
    }

    /// Quotes an exact excerpt from `message_id` (trims whitespace; blank excerpts become `None`).
    #[must_use]
    pub fn excerpt(message_id: MessageId, excerpt: impl Into<String>) -> Self {
        let trimmed = excerpt.into().trim().to_owned();
        Self {
            message_id,
            excerpt: (!trimmed.is_empty()).then_some(trimmed),
            comment: None,
        }
    }

    /// The same quote with a comment on it (trims whitespace; a blank comment leaves it bare).
    #[must_use]
    pub fn with_comment(mut self, comment: impl Into<String>) -> Self {
        let trimmed = comment.into().trim().to_owned();
        self.comment = (!trimmed.is_empty()).then_some(trimmed);
        self
    }
}

/// What the person says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct TalkRequest {
    /// The text. Not blank unless files come with it or a quote carries a comment; at most
    /// 100 000 UTF-16 units.
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::text_files_or_comments(&self.files, &self.quotes)), length(utf16, max = 100_000)))]
    pub text: String,
    /// Files stored with `POST /api/uploads`, sent back whole. The server drops any whose path
    /// isn't in its uploads folder.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub files: Vec<ChatFile>,
    /// The message this one replies to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub reply_to: Option<MessageId>,
    /// Exact excerpt quoted from the replied-to message (trimmed; at most 1 000 characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = REPLY_QUOTE_MAX)))]
    pub reply_quote: Option<String>,
    /// Quoted messages and excerpts attached to this reply (at most 8, in order).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "validate", garde(length(max = MAX_REPLY_QUOTES), dive))]
    pub quotes: Vec<QuoteInput>,
    /// The room; Main when left out.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub room: RoomId,
    /// Optional per-message override for how sending in a busy room behaves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub mode: Option<BusySendMode>,
    /// Optional client-supplied idempotency key (`clientId` / `client_id`) for optimistic outbox
    /// reconciliation and retry deduplication.
    #[serde(default, alias = "client_id", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 128)))]
    pub client_id: Option<String>,
}

impl TalkRequest {
    /// Plain text in a room, with no files and not a reply.
    #[must_use]
    pub fn text(room: RoomId, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            files: Vec::new(),
            reply_to: None,
            reply_quote: None,
            quotes: Vec::new(),
            room,
            mode: None,
            client_id: None,
        }
    }

    /// Sets the client-supplied idempotency key echoed on reply and SSE/sync events.
    #[must_use]
    pub fn with_client_id(mut self, client_id: impl Into<String>) -> Self {
        let trimmed = client_id.into().trim().to_owned();
        self.client_id = (!trimmed.is_empty()).then_some(trimmed);
        self
    }

    /// Override the configured busy send mode for this message.
    #[must_use]
    pub const fn with_mode(mut self, mode: BusySendMode) -> Self {
        self.mode = Some(mode);
        self
    }

    /// The same message with these files (stored with `POST /api/uploads`) attached.
    #[must_use]
    pub fn with_files(mut self, files: Vec<ChatFile>) -> Self {
        self.files = files;
        self
    }

    /// The same message as a reply to `message`.
    #[must_use]
    pub fn with_reply_to(mut self, message: MessageId) -> Self {
        self.reply_to = Some(message);
        self
    }

    /// The same message quoting a specific excerpt from the replied-to message.
    #[must_use]
    pub fn with_reply_quote(mut self, quote: impl Into<String>) -> Self {
        let trimmed = quote.into().trim().to_owned();
        self.reply_quote = (!trimmed.is_empty()).then_some(trimmed);
        self
    }

    /// The same message with an ordered list of quoted messages/excerpts attached.
    #[must_use]
    pub fn with_quotes(mut self, quotes: Vec<QuoteInput>) -> Self {
        self.quotes = quotes;
        self
    }
}

/// `POST /api/talk`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TalkReply {
    /// Always `true`: a failure is an `ErrorBody` with status 500.
    pub ok: bool,
    /// A turn started (or was queued behind the one running): the reply comes with the next
    /// polls.
    #[serde(default)]
    pub started: bool,
    /// The committed message's id, when stored directly (or returned from a `clientId` retry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<MessageId>,
    /// Echoed client-supplied idempotency key when provided on the request.
    #[serde(default, alias = "client_id", skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Set when the message waits in the room's queue behind the running turn: its queued id.
    /// It is not in the chat until its turn starts (`state.queued` has it meanwhile).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<QueuedId>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_send_mode_and_request_wire() {
        let req = TalkRequest::text(RoomId::new(2), "hi").with_mode(BusySendMode::Interrupt);
        let wire = serde_json::to_value(&req).unwrap();
        assert_eq!(wire["mode"], "interrupt");
        assert_eq!(serde_json::from_value::<TalkRequest>(wire).unwrap(), req);

        let plain = TalkRequest::text(RoomId::new(2), "hi");
        assert!(serde_json::to_value(&plain).unwrap().get("mode").is_none());
        assert_eq!(BusySendMode::default(), BusySendMode::Queue);
    }

    #[test]
    fn quote_input_comment_is_optional_and_trimmed() {
        let bare = QuoteInput::excerpt(MessageId::new(7), " the line ");
        let wire = serde_json::to_value(&bare).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({ "messageId": 7, "excerpt": "the line" })
        );
        assert_eq!(serde_json::from_value::<QuoteInput>(wire).unwrap(), bare);

        let commented = bare.clone().with_comment("  say more here \n");
        assert_eq!(commented.comment.as_deref(), Some("say more here"));
        let wire = serde_json::to_value(&commented).unwrap();
        assert_eq!(wire["comment"], "say more here");
        assert_eq!(
            serde_json::from_value::<QuoteInput>(wire).unwrap(),
            commented
        );

        assert_eq!(bare.clone().with_comment("   ").comment, None);

        let req = TalkRequest::text(RoomId::new(1), "both").with_quotes(vec![
            QuoteInput::excerpt(MessageId::new(1), "a").with_comment("first"),
            QuoteInput::message(MessageId::new(2)),
        ]);
        let wire = serde_json::to_value(&req).unwrap();
        assert_eq!(wire["quotes"][0]["comment"], "first");
        assert!(wire["quotes"][1].get("comment").is_none());
        assert_eq!(serde_json::from_value::<TalkRequest>(wire).unwrap(), req);
    }
}
