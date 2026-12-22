//! Domain-neutral storage, settings, signal dispatcher, connection host, and telemetry traits
//! for the Messaging plugin.

use std::collections::BTreeSet;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use axum::response::Response;
use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::connections::OAuthCallbackQuery;
use opensecond_core::event::NewEvent;
use opensecond_core::memory::facts::Fact;
use opensecond_core::message::NewMessage;
use opensecond_core::messaging::mail::{MailConversation, MailMessage};
use opensecond_core::messaging::slack::{SlackConversation, SlackMessage};
use opensecond_core::messaging::voice::{SeenNote, VoiceNote};
use opensecond_core::messaging::whatsapp::{ChatStatus, WaChat, WaMessage, WaSent};
use opensecond_core::push::Alert;
use opensecond_core::room::Room;
use opensecond_core::scope::ScopeMeta;
use opensecond_core::space::Space;
use opensecond_core::task::board::Project;
use opensecond_core::{RoomId, SpaceId};
use opensecond_plugin_sdk::{
    PluginError, PluginStoreHandle, PluginToolContext, SignalEvent, SqlParam,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// Maximum telemetry rows retained in `plugin_messaging_events`.
const MAX_TELEMETRY_ROWS: usize = 200;

/// Error returned by messaging persistence ports.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct MessagingStorageError(pub String);

/// Typed key addressing a JSON setting entry in [`MessagingSettings`].
#[derive(Debug)]
pub struct SettingKey<T> {
    name: &'static str,
    marker: PhantomData<fn() -> T>,
}

impl<T> Clone for SettingKey<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for SettingKey<T> {}

impl<T> SettingKey<T> {
    /// Declares a typed setting key stored under `name`.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            marker: PhantomData,
        }
    }

    /// Underlying JSON setting key name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        self.name
    }
}

/// Narrow sink for dispatching ingested signal events into the kernel hook bus.
pub trait SignalDispatcher: fmt::Debug + Send + Sync {
    /// Dispatches `event` to registered `on_signal_event` hooks.
    fn on_signal_event(&self, event: SignalEvent);
}

/// No-op [`SignalDispatcher`] used before hooks are bound or in unit tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoSignalDispatcher;

impl SignalDispatcher for NoSignalDispatcher {
    fn on_signal_event(&self, _event: SignalEvent) {}
}

/// Core persistence and notification port shared across messaging services.
pub trait MessagingCoreStorage: fmt::Debug + Send + Sync {
    /// Reads a JSON setting value for `key`.
    fn get_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>, MessagingStorageError>>;

    /// Stores a JSON setting value for `key`.
    fn set_json<'a>(
        &'a self,
        key: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>>;

    /// Removes `key`, returning whether it existed.
    fn remove_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>>;

    /// Atomically reads, transforms, and writes the JSON setting value for `key`.
    fn update_json<'a>(
        &'a self,
        key: &'a str,
        change: Box<dyn FnOnce(Option<Value>) -> Result<Value, MessagingStorageError> + Send + 'a>,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>>;

    /// Appends an entry to the activity log.
    fn add_log(
        &self,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), MessagingStorageError>>;

    /// Returns whether `room` belongs to a configured non-main agent.
    fn is_agents_room(&self, room: RoomId) -> BoxFuture<'_, Result<bool, MessagingStorageError>>;

    /// Appends an event at `at`; returns whether a new row was inserted.
    fn add_event(
        &self,
        new: NewEvent,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, MessagingStorageError>>;

    /// Marks every waiting event of `kind` as handled.
    fn handle_kind<'a>(&'a self, kind: &'a str)
    -> BoxFuture<'a, Result<(), MessagingStorageError>>;

    /// Appends a message line to a room chat.
    fn append_message(
        &self,
        new: NewMessage,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), MessagingStorageError>>;

    /// Pushes an alert to registered owner devices.
    fn push_alert(&self, alert: Alert) -> BoxFuture<'_, ()>;

    /// Looks up the person card fact matching `chat_id`.
    fn person_for<'a>(
        &'a self,
        chat_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Fact>, MessagingStorageError>>;
}

/// Typed wrapper around [`MessagingCoreStorage`]'s JSON settings methods.
#[derive(Clone, Debug)]
pub struct MessagingSettings {
    core: Arc<dyn MessagingCoreStorage>,
}

impl MessagingSettings {
    /// Wraps `core`.
    #[must_use]
    pub fn new(core: Arc<dyn MessagingCoreStorage>) -> Self {
        Self { core }
    }

    /// Reads and deserializes `key`.
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`] on storage or JSON decoding failure.
    pub async fn get<T: DeserializeOwned>(
        &self,
        key: &SettingKey<T>,
    ) -> Result<Option<T>, MessagingStorageError> {
        let Some(value) = self.core.get_json(key.name()).await? else {
            return Ok(None);
        };
        serde_json::from_value(value)
            .map(Some)
            .map_err(|err| MessagingStorageError(format!("decode setting {}: {err}", key.name())))
    }

    /// Reads `key` or returns `default` when missing.
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`] on storage or JSON decoding failure.
    pub async fn get_or<T: DeserializeOwned>(
        &self,
        key: &SettingKey<T>,
        default: T,
    ) -> Result<T, MessagingStorageError> {
        Ok(self.get(key).await?.unwrap_or(default))
    }

    /// Serializes and stores `value` under `key`.
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`] on JSON encoding or storage failure.
    pub async fn set<T: Serialize>(
        &self,
        key: &SettingKey<T>,
        value: &T,
    ) -> Result<(), MessagingStorageError> {
        let encoded = serde_json::to_value(value).map_err(|err| {
            MessagingStorageError(format!("encode setting {}: {err}", key.name()))
        })?;
        self.core.set_json(key.name(), encoded).await
    }

    /// Removes `key`, returning whether it existed.
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`] on storage failure.
    pub async fn remove<T>(&self, key: &SettingKey<T>) -> Result<bool, MessagingStorageError> {
        self.core.remove_json(key.name()).await
    }

    /// Reads `key` (or `default`), mutates it via `change`, and persists it back atomically.
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`] on storage or serde failure.
    pub async fn update<T, R>(
        &self,
        key: &SettingKey<T>,
        default: T,
        change: impl FnOnce(&mut T) -> R + Send,
    ) -> Result<R, MessagingStorageError>
    where
        T: Serialize + DeserializeOwned + Send,
        R: Send,
    {
        let key_name = key.name();
        let mut output: Option<R> = None;
        let out_slot = &mut output;
        self.core
            .update_json(
                key_name,
                Box::new(move |current| {
                    let mut val = match current {
                        Some(v) if !v.is_null() => serde_json::from_value(v).map_err(|err| {
                            MessagingStorageError(format!("decode setting {key_name}: {err}"))
                        })?,
                        _ => default,
                    };
                    *out_slot = Some(change(&mut val));
                    serde_json::to_value(val).map_err(|err| {
                        MessagingStorageError(format!("encode setting {key_name}: {err}"))
                    })
                }),
            )
            .await?;
        output.ok_or_else(|| {
            MessagingStorageError(format!("update_json did not invoke closure for {key_name}"))
        })
    }
}

/// Persistence port for stored Slack messages.
pub trait SlackStorage: fmt::Debug + Send + Sync {
    /// Inserts or updates `message`'s body.
    fn keep<'a>(
        &'a self,
        message: &'a SlackMessage,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>>;

    /// Inserts `message` if not already present; returns whether inserted.
    fn add<'a>(
        &'a self,
        message: &'a SlackMessage,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>>;

    /// Looks up message `id`.
    fn get<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<SlackMessage>, MessagingStorageError>>;

    /// Timestamp of the newest owner message stored in `workspace`.
    fn last_mine<'a>(
        &'a self,
        workspace: &'a str,
    ) -> BoxFuture<'a, Result<Option<Timestamp>, MessagingStorageError>>;

    /// Timestamp of the newest stored Slack notification.
    fn last_notification(&self) -> BoxFuture<'_, Result<Option<Timestamp>, MessagingStorageError>>;

    /// Channel ids observed for `who` in `workspace`.
    fn channels<'a>(
        &'a self,
        workspace: &'a str,
        who: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>, MessagingStorageError>>;

    /// Conversations updated after `since`.
    fn conversations(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<SlackConversation>, MessagingStorageError>>;

    /// Up to `limit` messages for `(workspace, who)`.
    fn messages<'a>(
        &'a self,
        workspace: &'a str,
        who: &'a str,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<SlackMessage>, MessagingStorageError>>;

    /// Searches stored Slack messages matching `words` after `since`.
    fn search<'a>(
        &'a self,
        words: &'a str,
        since: Timestamp,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<SlackMessage>, MessagingStorageError>>;

    /// Replaces `old` with `new` inside message `id`'s body.
    fn replace_in_body<'a>(
        &'a self,
        id: &'a str,
        old: &'a str,
        new: &'a str,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>>;
}

/// Persistence port for stored mail messages.
pub trait MailStorage: fmt::Debug + Send + Sync {
    /// Inserts `message` if missing; returns whether inserted.
    fn add<'a>(
        &'a self,
        message: &'a MailMessage,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>>;

    /// Returns whether mail `id` is already stored.
    fn has<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<bool, MessagingStorageError>>;

    /// Counts stored messages for `account`.
    fn count<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Result<u64, MessagingStorageError>>;

    /// Conversations active since `since`.
    fn conversations(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<MailConversation>, MessagingStorageError>>;

    /// Conversations with messages arriving after `since`.
    fn changes(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<MailConversation>, MessagingStorageError>>;

    /// Up to `limit` messages in `chat`.
    fn messages<'a>(
        &'a self,
        chat: &'a str,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<MailMessage>, MessagingStorageError>>;

    /// Up to `limit` messages in `chat` received after `since`.
    fn new_since<'a>(
        &'a self,
        chat: &'a str,
        since: Timestamp,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<MailMessage>, MessagingStorageError>>;

    /// Searches messages in `account` matching `words` since `since`.
    fn search<'a>(
        &'a self,
        account: &'a str,
        words: &'a str,
        since: Timestamp,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<MailMessage>, MessagingStorageError>>;
}

/// How a voice note transcription attempt finished.
#[derive(Clone, Debug, PartialEq)]
pub enum VoiceNoteOutcome {
    /// Transcribed text and optional audio length in seconds.
    Done {
        /// Transcribed words.
        text: String,
        /// Optional audio duration in seconds.
        seconds: Option<f64>,
    },
    /// Audio exceeded the maximum length limit.
    Long {
        /// Optional audio duration in seconds.
        seconds: Option<f64>,
    },
    /// Failed again; `next_at` is `None` when permanently abandoned.
    Failed {
        /// Failure reason.
        error: String,
        /// Failed attempt count so far.
        tries: u32,
        /// Next retry time, if any.
        next_at: Option<Timestamp>,
    },
}

/// Persistence port for voice notes.
pub trait VoiceNoteStorage: fmt::Debug + Send + Sync {
    /// Records a voice note sighting at `now`.
    fn seen<'a>(
        &'a self,
        seen: &'a SeenNote,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<VoiceNote, MessagingStorageError>>;

    /// Looks up voice note `id`.
    fn get<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<VoiceNote>, MessagingStorageError>>;

    /// Records `outcome` for note `id` at `now`.
    fn finish<'a>(
        &'a self,
        id: &'a str,
        outcome: &'a VoiceNoteOutcome,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>>;

    /// Stores the message text that displays note `id`.
    fn set_shown<'a>(
        &'a self,
        id: &'a str,
        shown: &'a str,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>>;

    /// Returns note ids due for transcription or stale recovery.
    fn due(
        &self,
        now: Timestamp,
        stale: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<String>, MessagingStorageError>>;

    /// Searches voice notes matching `words` since `since`.
    fn search<'a>(
        &'a self,
        words: &'a str,
        since: Timestamp,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<VoiceNote>, MessagingStorageError>>;

    /// Returns completed voice notes after `after`.
    fn done_after(
        &self,
        after: Option<Timestamp>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<VoiceNote>, MessagingStorageError>>;

    /// Resets failed Slack voice notes so they are retried at `now`.
    fn retry_slack(&self, now: Timestamp) -> BoxFuture<'_, Result<u64, MessagingStorageError>>;
}

/// Partial update applied to a WhatsApp chat record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WaChatChange {
    /// Display name.
    pub name: Option<String>,
    /// Allow-list status.
    pub status: Option<ChatStatus>,
    /// Alternate sender identifier.
    pub via: Option<String>,
    /// Linking/approval task id.
    pub task: Option<i64>,
    /// Bound destination room (`Some(None)` clears it).
    pub room: Option<Option<RoomId>>,
    /// Permitted topics (`Some(None)` clears them).
    pub topics: Option<Option<String>>,
}

/// Outbound assistant WhatsApp message log record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWaSentRecord {
    /// Chat JID.
    pub chat: String,
    /// Display name at send time.
    pub name: Option<String>,
    /// Send timestamp.
    pub at: Timestamp,
    /// Sent message body.
    pub text: String,
    /// Provider message id.
    pub msg: Option<String>,
    /// Message id being replied to.
    pub reply_to: Option<String>,
    /// Room where the message originated.
    pub room: Option<RoomId>,
}

/// Persistence port for the assistant's own WhatsApp number.
pub trait WhatsAppStorage: fmt::Debug + Send + Sync {
    /// Looks up a chat by JID.
    fn chat<'a>(
        &'a self,
        jid: &'a str,
    ) -> BoxFuture<'a, Result<Option<WaChat>, MessagingStorageError>>;

    /// Looks up a chat by alternate identifier `via`.
    fn chat_via<'a>(
        &'a self,
        via: &'a str,
    ) -> BoxFuture<'a, Result<Option<WaChat>, MessagingStorageError>>;

    /// Finds chats matching `name` case-insensitively.
    fn chats_named<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WaChat>, MessagingStorageError>>;

    /// Finds the pending chat linked to `task`.
    fn pending_on(&self, task: i64)
    -> BoxFuture<'_, Result<Option<WaChat>, MessagingStorageError>>;

    /// Lists all tracked WhatsApp chats.
    fn chats(&self) -> BoxFuture<'_, Result<Vec<WaChat>, MessagingStorageError>>;

    /// Inserts `chat` if not present; returns whether inserted.
    fn add_chat<'a>(
        &'a self,
        chat: &'a WaChat,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>>;

    /// Updates `jid` with `change` at `now`.
    fn change<'a>(
        &'a self,
        jid: &'a str,
        change: WaChatChange,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>>;

    /// Stores `message`, pruning history beyond `keep`.
    fn keep<'a>(
        &'a self,
        message: &'a WaMessage,
        keep: u64,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>>;

    /// Counts incoming asks since `since`.
    fn asks_since(&self, since: Timestamp) -> BoxFuture<'_, Result<u64, MessagingStorageError>>;

    /// Returns up to `limit` messages in `chat`.
    fn messages<'a>(
        &'a self,
        chat: &'a str,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<WaMessage>, MessagingStorageError>>;

    /// Returns unanswered asks in `chat` since `since`.
    fn open_asks<'a>(
        &'a self,
        chat: &'a str,
        since: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<WaMessage>, MessagingStorageError>>;

    /// Returns whether ask `id` in `chat` was already answered.
    fn is_answered<'a>(
        &'a self,
        chat: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>>;

    /// Marks ask `id` in `chat` answered or unanswered.
    fn set_answered<'a>(
        &'a self,
        chat: &'a str,
        id: &'a str,
        answered: bool,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>>;

    /// Logs a sent outbound message.
    fn log_sent<'a>(
        &'a self,
        sent: &'a NewWaSentRecord,
    ) -> BoxFuture<'a, Result<WaSent, MessagingStorageError>>;

    /// Total outbound messages sent.
    fn sent_count(&self) -> BoxFuture<'_, Result<u64, MessagingStorageError>>;

    /// Outbound messages sent since `since`.
    fn sent_since(&self, since: Timestamp) -> BoxFuture<'_, Result<u64, MessagingStorageError>>;

    /// Timestamp of the last outbound message sent in `chat`.
    fn last_sent_in<'a>(
        &'a self,
        chat: &'a str,
    ) -> BoxFuture<'a, Result<Option<Timestamp>, MessagingStorageError>>;

    /// Most recent `limit` outbound messages.
    fn recent_sent(&self, limit: u64) -> BoxFuture<'_, Result<Vec<WaSent>, MessagingStorageError>>;
}

/// Room lookup and creation port used by WhatsApp service.
pub trait MessagingRoomStore: fmt::Debug + Send + Sync {
    /// Lists all rooms.
    fn list_rooms(&self) -> BoxFuture<'_, Result<Vec<Room>, MessagingStorageError>>;

    /// Looks up room `id`.
    fn get_room(&self, id: RoomId) -> BoxFuture<'_, Result<Option<Room>, MessagingStorageError>>;

    /// Creates a room named `name` at `now`.
    fn create_room<'a>(
        &'a self,
        name: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Room, MessagingStorageError>>;
}

/// One connector's persisted multi-account routing rules (domain-neutral mirror of
/// `StoredConnectorRouting`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorRoutingRule {
    /// Connector slug (`gmail`, `outlook`, `slack`, ...).
    pub connector: String,
    /// Ordered connection IDs (index 0 is default).
    pub priority_order: Vec<String>,
    /// Reply from the account that received the message.
    pub reply_uses_original: bool,
    /// Project/channel/space key -> connection ID.
    pub project_defaults: std::collections::BTreeMap<String, String>,
    /// Fallback when unsure: `ask` or `default`.
    pub when_unsure: String,
    /// When it last changed.
    pub updated_at: Option<Timestamp>,
}

impl Default for ConnectorRoutingRule {
    fn default() -> Self {
        Self {
            connector: String::new(),
            priority_order: Vec::new(),
            reply_uses_original: true,
            project_defaults: std::collections::BTreeMap::new(),
            when_unsure: "ask".to_owned(),
            updated_at: None,
        }
    }
}

/// Snapshot returned by [`IntakeRoutingStorage::load_snapshot`].
#[derive(Clone, Debug, Default)]
pub struct IntakeSnapshotData {
    /// Raw JSON value of the `intakePrivacy` setting, if saved.
    pub privacy_json: Option<Value>,
    /// Owner rooms.
    pub rooms: Vec<Room>,
    /// Scope metadata for rooms.
    pub scopes: Vec<ScopeMeta>,
    /// Spaces.
    pub spaces: Vec<Space>,
    /// Projects.
    pub projects: Vec<Project>,
    /// Connection-to-Space bindings.
    pub space_bindings: Vec<(String, SpaceId)>,
    /// Multi-account connector routing rules.
    pub connector_routing: Vec<ConnectorRoutingRule>,
    /// Linked WhatsApp chats.
    pub wa_chats: Vec<WaChat>,
    /// Rooms belonging to non-main agents.
    pub agent_rooms: BTreeSet<RoomId>,
    /// Extra cues keyed by non-personal Space id.
    pub space_cues: std::collections::BTreeMap<SpaceId, Vec<String>>,
}

/// Persistence port feeding `IntakeRouter`.
pub trait IntakeRoutingStorage: fmt::Debug + Send + Sync {
    /// Loads a fresh routing snapshot from the backing store.
    fn load_snapshot(&self) -> BoxFuture<'_, Result<IntakeSnapshotData, MessagingStorageError>>;
}

/// Host bridge for `gmail_connect`, `GET /gmail/callback`, and the 5 `imap_*` MCP tools.
pub trait MessagingConnectionHost: fmt::Debug + Send + Sync {
    /// Starts a Gmail OAuth flow for `account` with optional `email` label.
    fn start_gmail_oauth<'a>(
        &'a self,
        account: &'a str,
        email: Option<&'a str>,
    ) -> BoxFuture<'a, Result<String, String>>;

    /// Renders the HTML response for `GET /gmail/callback`.
    fn oauth_callback_page<'a>(&'a self, query: &'a OAuthCallbackQuery) -> BoxFuture<'a, Response>;

    /// Resolves the IMAP connection id for `ctx` and optional explicit connection selector.
    fn resolve_imap<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        explicit: Option<&'a str>,
    ) -> BoxFuture<'a, Option<String>>;

    /// Lists folders on IMAP connection `id`.
    fn imap_list_folders<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<String, String>>;

    /// Reads messages from IMAP connection `id`.
    fn imap_read<'a>(
        &'a self,
        id: &'a str,
        folder: Option<&'a str>,
        limit: Option<u32>,
    ) -> BoxFuture<'a, Result<String, String>>;

    /// Searches messages on IMAP connection `id`.
    fn imap_search<'a>(
        &'a self,
        id: &'a str,
        payload: Value,
    ) -> BoxFuture<'a, Result<String, String>>;

    /// Saves a draft on IMAP connection `id`.
    fn imap_draft<'a>(
        &'a self,
        id: &'a str,
        payload: Value,
    ) -> BoxFuture<'a, Result<String, String>>;

    /// Sends an email via SMTP on IMAP connection `id`.
    fn imap_send<'a>(
        &'a self,
        id: &'a str,
        payload: Value,
    ) -> BoxFuture<'a, Result<String, String>>;
}

/// Default no-op [`MessagingConnectionHost`] for standalone tests or unbound plugin instances.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoMessagingConnectionHost;

impl MessagingConnectionHost for NoMessagingConnectionHost {
    fn start_gmail_oauth<'a>(
        &'a self,
        _account: &'a str,
        _email: Option<&'a str>,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Err("connections service is not bound".to_owned()) })
    }

    fn oauth_callback_page<'a>(
        &'a self,
        _query: &'a OAuthCallbackQuery,
    ) -> BoxFuture<'a, Response> {
        Box::pin(async {
            axum::response::IntoResponse::into_response((
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "Connections service unavailable",
            ))
        })
    }

    fn resolve_imap<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        _explicit: Option<&'a str>,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }

    fn imap_list_folders<'a>(&'a self, _id: &'a str) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Err("connections service is not bound".to_owned()) })
    }

    fn imap_read<'a>(
        &'a self,
        _id: &'a str,
        _folder: Option<&'a str>,
        _limit: Option<u32>,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Err("connections service is not bound".to_owned()) })
    }

    fn imap_search<'a>(
        &'a self,
        _id: &'a str,
        _payload: Value,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Err("connections service is not bound".to_owned()) })
    }

    fn imap_draft<'a>(
        &'a self,
        _id: &'a str,
        _payload: Value,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Err("connections service is not bound".to_owned()) })
    }

    fn imap_send<'a>(
        &'a self,
        _id: &'a str,
        _payload: Value,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Err("connections service is not bound".to_owned()) })
    }
}

/// Helper converting an optional JSON map to `serde_json::Value`.
#[must_use]
pub fn object_value(map: Map<String, Value>) -> Value {
    Value::Object(map)
}

/// Bounded telemetry store backed by `plugin_messaging_events`.
#[derive(Clone, Debug)]
pub struct MessagingTelemetryStore {
    store: PluginStoreHandle,
}

impl MessagingTelemetryStore {
    /// Wraps the plugin-scoped SQLite handle.
    #[must_use]
    pub fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    /// Inserts a messaging event row and prunes rows beyond `MAX_TELEMETRY_ROWS`.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when the underlying plugin store query fails.
    pub async fn record(
        &self,
        id: String,
        channel: &str,
        kind: &str,
        detail: Option<&str>,
        recorded_at: Timestamp,
    ) -> Result<(), PluginError> {
        self.store
            .execute(
                "INSERT INTO plugin_messaging_events (id, channel, kind, detail, recorded_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                vec![
                    SqlParam::Text(id),
                    SqlParam::Text(channel.to_owned()),
                    SqlParam::Text(kind.to_owned()),
                    detail.map_or(SqlParam::Null, |v| SqlParam::Text(v.to_owned())),
                    SqlParam::Text(recorded_at.to_string()),
                ],
            )
            .await?;
        self.store
            .execute(
                "DELETE FROM plugin_messaging_events WHERE id NOT IN (\
                 SELECT id FROM plugin_messaging_events ORDER BY recorded_at DESC LIMIT ?1)",
                vec![SqlParam::Integer(
                    i64::try_from(MAX_TELEMETRY_ROWS).unwrap_or(200),
                )],
            )
            .await?;
        Ok(())
    }

    /// Counts retained telemetry rows.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when the underlying plugin store query fails.
    pub async fn count(&self) -> Result<i64, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT COUNT(*) AS cnt FROM plugin_messaging_events",
                vec![],
            )
            .await?;
        Ok(rows
            .first()
            .and_then(|row| row.get("cnt"))
            .and_then(Value::as_i64)
            .unwrap_or(0))
    }
}
