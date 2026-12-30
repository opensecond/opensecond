//! Kernel adapter bridging `opensecond-plugin-messaging` to `opensecond-db`, `PushService`,
//! `FactService`, `TaskService`, `BrowserService`, `ConnectionService`, and `HookBus`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use axum::response::Response;
use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::connections::{ConnectionStart, OAuthCallbackQuery};
use opensecond_core::event::NewEvent;
use opensecond_core::memory::facts::Fact;
use opensecond_core::message::NewMessage;
use opensecond_core::messaging::mail::{MailConversation, MailMessage};
use opensecond_core::messaging::slack::{SlackConversation, SlackMessage};
use opensecond_core::messaging::voice::{SeenNote, VoiceNote};
use opensecond_core::messaging::whatsapp::{WaChat, WaMessage, WaSent};
use opensecond_core::push::Alert;
use opensecond_core::room::Room;
use opensecond_core::task::TaskId;
use opensecond_core::{Clock, RandomSource, RoomId, SpaceId};
use opensecond_db::messaging::{ChatChange, NewWaSent, Outcome};
use opensecond_db::{
    AgentStore, Database, EventStore, LogStore, MailStore, MessageStore, RoomStore, SettingKey,
    SettingStore, SlackStore, VoiceNoteStore, WhatsAppStore,
};
pub use opensecond_plugin_messaging::{
    ConnectorRoutingRule, IntakeRoutingStorage, IntakeSnapshotData, MailStorage, Messaging,
    MessagingConnectionHost, MessagingCoreStorage, MessagingDeps, MessagingParts,
    MessagingRoomStore, MessagingStorageError, MessagingTelemetryStore, NewWaSentRecord,
    SignalDispatcher, SlackStorage, VoiceNoteOutcome, VoiceNoteStorage, WaChatChange,
    WhatsAppStorage, context, gmail, guard, mac, messages, news, secrets, slack, voice_notes, web,
    whatsapp,
};
use opensecond_plugin_sdk::{PluginToolContext, SignalEvent};
use serde_json::Value;

use crate::plugins::HookBus;
use crate::services::connections::ConnectionService;
use crate::services::facts::FactService;
use crate::services::push::PushService;

/// Kernel adapter exposing `SettingStore`, `LogStore`, `EventStore`, `MessageStore`,
/// `AgentStore`, `PushService`, and optional `FactService` to `opensecond-plugin-messaging`.
#[derive(Clone, Debug)]
struct KernelMessagingCoreStorage {
    settings: SettingStore,
    log: LogStore,
    events: EventStore,
    chat: MessageStore,
    agents: AgentStore,
    push: PushService,
    facts: Option<FactService>,
}

impl MessagingCoreStorage for KernelMessagingCoreStorage {
    fn get_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>, MessagingStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .get(&key)
                .await
                .map(|opt| opt.filter(|v| !v.is_null()))
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn set_json<'a>(
        &'a self,
        key: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .set(&key, &value)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn remove_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .remove(&key)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn update_json<'a>(
        &'a self,
        key: &'a str,
        change: Box<dyn FnOnce(Option<Value>) -> Result<Value, MessagingStorageError> + Send + 'a>,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>> {
        let key: SettingKey<Option<Value>> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .update(&key, None, |slot| {
                    let current = slot.take();
                    match change(current.clone()) {
                        Ok(next) => {
                            *slot = Some(next);
                            Ok(())
                        }
                        Err(err) => {
                            *slot = current;
                            Err(err)
                        }
                    }
                })
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))?
        })
    }

    fn add_log(
        &self,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), MessagingStorageError>> {
        Box::pin(async move {
            self.log
                .add(text, at)
                .await
                .map(|_| ())
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn is_agents_room(&self, room: RoomId) -> BoxFuture<'_, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            let agent = self
                .agents
                .by_dm_room(room)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))?;
            Ok(agent.is_some_and(|a| !a.id.is_main()))
        })
    }

    fn add_event(
        &self,
        new: NewEvent,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            self.events
                .add(new, at)
                .await
                .map(|inserted| inserted.is_some())
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn handle_kind<'a>(
        &'a self,
        kind: &'a str,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>> {
        Box::pin(async move {
            self.events
                .handle_kind(kind)
                .await
                .map(|_| ())
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn append_message(
        &self,
        new: NewMessage,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), MessagingStorageError>> {
        Box::pin(async move {
            self.chat
                .append(new, at)
                .await
                .map(|_| ())
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn push_alert(&self, alert: Alert) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.push.push(&alert).await;
        })
    }

    fn person_for<'a>(
        &'a self,
        chat_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Fact>, MessagingStorageError>> {
        Box::pin(async move {
            let Some(facts) = &self.facts else {
                return Ok(None);
            };
            facts
                .person_for(chat_id)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelSlackStorage(SlackStore);

impl SlackStorage for KernelSlackStorage {
    fn keep<'a>(
        &'a self,
        message: &'a SlackMessage,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .keep(message)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn add<'a>(
        &'a self,
        message: &'a SlackMessage,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .add(message)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn get<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<SlackMessage>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .get(id)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn last_mine<'a>(
        &'a self,
        workspace: &'a str,
    ) -> BoxFuture<'a, Result<Option<Timestamp>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .last_mine(workspace)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn last_notification(&self) -> BoxFuture<'_, Result<Option<Timestamp>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .last_notification()
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn channels<'a>(
        &'a self,
        workspace: &'a str,
        who: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .channels(workspace, who)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn conversations(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<SlackConversation>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .conversations(since)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn messages<'a>(
        &'a self,
        workspace: &'a str,
        who: &'a str,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<SlackMessage>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .messages(workspace, who, limit)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn search<'a>(
        &'a self,
        words: &'a str,
        since: Timestamp,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<SlackMessage>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .search(words, since, limit)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn replace_in_body<'a>(
        &'a self,
        id: &'a str,
        old: &'a str,
        new: &'a str,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .replace_in_body(id, old, new)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelMailStorage(MailStore);

impl MailStorage for KernelMailStorage {
    fn add<'a>(
        &'a self,
        message: &'a MailMessage,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .add(message)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn has<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .has(id)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn count<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Result<u64, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .count(account)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn conversations(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<MailConversation>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .conversations(since)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn changes(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<MailConversation>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .changes(since)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn messages<'a>(
        &'a self,
        chat: &'a str,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<MailMessage>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .messages(chat, limit)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn new_since<'a>(
        &'a self,
        chat: &'a str,
        since: Timestamp,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<MailMessage>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .new_since(chat, since, limit)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn search<'a>(
        &'a self,
        account: &'a str,
        words: &'a str,
        since: Timestamp,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<MailMessage>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .search(account, words, since, limit)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelVoiceNoteStorage(VoiceNoteStore);

impl VoiceNoteStorage for KernelVoiceNoteStorage {
    fn seen<'a>(
        &'a self,
        seen: &'a SeenNote,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<VoiceNote, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .seen(seen, now)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn get<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<VoiceNote>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .get(id)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn finish<'a>(
        &'a self,
        id: &'a str,
        outcome: &'a VoiceNoteOutcome,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>> {
        let mapped = match outcome {
            VoiceNoteOutcome::Done { text, seconds } => Outcome::Done {
                text: text.clone(),
                seconds: *seconds,
            },
            VoiceNoteOutcome::Long { seconds } => Outcome::Long { seconds: *seconds },
            VoiceNoteOutcome::Failed {
                error,
                tries,
                next_at,
            } => Outcome::Failed {
                error: error.clone(),
                tries: *tries,
                next_at: *next_at,
            },
        };
        Box::pin(async move {
            self.0
                .finish(id, &mapped, now)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn set_shown<'a>(
        &'a self,
        id: &'a str,
        shown: &'a str,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .set_shown(id, shown)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn due(
        &self,
        now: Timestamp,
        stale: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<String>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .due(now, stale)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn search<'a>(
        &'a self,
        words: &'a str,
        since: Timestamp,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<VoiceNote>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .search(words, since, limit)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn done_after(
        &self,
        after: Option<Timestamp>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<VoiceNote>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .done_after(after, limit)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn retry_slack(&self, now: Timestamp) -> BoxFuture<'_, Result<u64, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .retry_slack(now)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelWhatsAppStorage(WhatsAppStore);

impl WhatsAppStorage for KernelWhatsAppStorage {
    fn chat<'a>(
        &'a self,
        jid: &'a str,
    ) -> BoxFuture<'a, Result<Option<WaChat>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .chat(jid)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn chat_via<'a>(
        &'a self,
        via: &'a str,
    ) -> BoxFuture<'a, Result<Option<WaChat>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .chat_via(via)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn chats_named<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WaChat>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .chats_named(name)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn pending_on(
        &self,
        task: i64,
    ) -> BoxFuture<'_, Result<Option<WaChat>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .pending_on(task)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn chats(&self) -> BoxFuture<'_, Result<Vec<WaChat>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .chats()
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn add_chat<'a>(
        &'a self,
        chat: &'a WaChat,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .add_chat(chat)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn change<'a>(
        &'a self,
        jid: &'a str,
        change: WaChatChange,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), MessagingStorageError>> {
        let mapped = ChatChange {
            name: change.name,
            status: change.status,
            via: change.via,
            task: change.task,
            room: change.room,
            topics: change.topics,
        };
        Box::pin(async move {
            self.0
                .change(jid, mapped, now)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn keep<'a>(
        &'a self,
        message: &'a WaMessage,
        keep: u64,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .keep(message, keep)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn asks_since(&self, since: Timestamp) -> BoxFuture<'_, Result<u64, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .asks_since(since)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn messages<'a>(
        &'a self,
        chat: &'a str,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<WaMessage>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .messages(chat, limit)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn open_asks<'a>(
        &'a self,
        chat: &'a str,
        since: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<WaMessage>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .open_asks(chat, since)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn is_answered<'a>(
        &'a self,
        chat: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .is_answered(chat, id)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn set_answered<'a>(
        &'a self,
        chat: &'a str,
        id: &'a str,
        answered: bool,
    ) -> BoxFuture<'a, Result<bool, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .set_answered(chat, id, answered)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn log_sent<'a>(
        &'a self,
        sent: &'a NewWaSentRecord,
    ) -> BoxFuture<'a, Result<WaSent, MessagingStorageError>> {
        let mapped = NewWaSent {
            chat: sent.chat.clone(),
            name: sent.name.clone(),
            at: sent.at,
            text: sent.text.clone(),
            msg: sent.msg.clone(),
            reply_to: sent.reply_to.clone(),
            room: sent.room,
        };
        Box::pin(async move {
            self.0
                .log_sent(&mapped)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn sent_count(&self) -> BoxFuture<'_, Result<u64, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .sent_count()
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn sent_since(&self, since: Timestamp) -> BoxFuture<'_, Result<u64, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .sent_since(since)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn last_sent_in<'a>(
        &'a self,
        chat: &'a str,
    ) -> BoxFuture<'a, Result<Option<Timestamp>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .last_sent_in(chat)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn recent_sent(&self, limit: u64) -> BoxFuture<'_, Result<Vec<WaSent>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .recent_sent(limit)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelMessagingRoomStore(RoomStore);

impl MessagingRoomStore for KernelMessagingRoomStore {
    fn list_rooms(&self) -> BoxFuture<'_, Result<Vec<Room>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .list()
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn get_room(&self, id: RoomId) -> BoxFuture<'_, Result<Option<Room>, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .get(id)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }

    fn create_room<'a>(
        &'a self,
        name: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Room, MessagingStorageError>> {
        Box::pin(async move {
            self.0
                .create(name, now)
                .await
                .map_err(|err| MessagingStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelIntakeRoutingStorage(Database);

impl IntakeRoutingStorage for KernelIntakeRoutingStorage {
    fn load_snapshot(&self) -> BoxFuture<'_, Result<IntakeSnapshotData, MessagingStorageError>> {
        let privacy_key: SettingKey<Value> =
            SettingKey::new(opensecond_plugin_sdk::intake_privacy::INTAKE_PRIVACY_SETTING_KEY);
        Box::pin(async move {
            let err_map = |err: opensecond_db::DbError| MessagingStorageError(err.to_string());
            let privacy_json = self
                .0
                .settings()
                .get(&privacy_key)
                .await
                .map_err(err_map)?
                .filter(|v| !v.is_null());
            let rooms = self.0.rooms().owners().await.map_err(err_map)?;
            let scopes = self.0.scopes().all_meta().await.map_err(err_map)?;
            let spaces = self.0.spaces().list().await.map_err(err_map)?;
            let projects = self.0.projects().list().await.map_err(err_map)?;
            let space_bindings = self.0.connections().bindings().await.map_err(err_map)?;
            let connector_routing = self
                .0
                .connections()
                .list_connector_routing()
                .await
                .map_err(err_map)?
                .into_iter()
                .map(|r| ConnectorRoutingRule {
                    connector: r.connector,
                    priority_order: r.priority_order,
                    reply_uses_original: r.reply_uses_original,
                    project_defaults: r.project_defaults,
                    when_unsure: r.when_unsure,
                    updated_at: r.updated_at,
                })
                .collect();
            let wa_chats = self.0.whatsapp().chats().await.map_err(err_map)?;
            let agents = self.0.agents().list().await.map_err(err_map)?;
            let mut agent_rooms = BTreeSet::new();
            let mut space_cues: BTreeMap<SpaceId, Vec<String>> = BTreeMap::new();
            for agent in agents.into_iter().filter(|agent| !agent.id.is_main()) {
                if let Some(dm) = agent.dm_room_id {
                    agent_rooms.insert(dm);
                }
                if agent.enabled && agent.home_space != SpaceId::PERSONAL {
                    space_cues
                        .entry(agent.home_space)
                        .or_default()
                        .push(agent.name);
                }
            }

            Ok(IntakeSnapshotData {
                privacy_json,
                rooms,
                scopes,
                spaces,
                projects,
                space_bindings,
                connector_routing,
                wa_chats,
                agent_rooms,
                space_cues,
            })
        })
    }
}

#[derive(Clone, Debug)]
struct KernelSignalDispatcher(HookBus);

impl SignalDispatcher for KernelSignalDispatcher {
    fn on_signal_event(&self, event: SignalEvent) {
        self.0.on_signal_event(event);
    }
}

/// Host bridge connecting `gmail_connect`, `GET /gmail/callback`, and the 5 `imap_*` MCP tools
/// to `ConnectionService` and the kernel OAuth callback page renderer.
#[derive(Clone, Debug)]
pub struct KernelMessagingConnectionHost {
    connections: ConnectionService,
}

impl KernelMessagingConnectionHost {
    /// Wraps `connections`.
    #[must_use]
    pub fn new(connections: ConnectionService) -> Self {
        Self { connections }
    }

    async fn caller_space(&self, room: RoomId, worker: Option<TaskId>) -> SpaceId {
        if let Some(task) = worker
            && let Ok(all) = self.connections.scopes_all_meta().await
            && let Some(meta) = all.into_iter().find(|m| m.task == Some(task))
        {
            return meta.space;
        }
        match self.connections.scope_meta(room).await {
            Ok(Some(meta)) => meta.space,
            _ => SpaceId::PERSONAL,
        }
    }
}

impl MessagingConnectionHost for KernelMessagingConnectionHost {
    fn start_gmail_oauth<'a>(
        &'a self,
        account: &'a str,
        email: Option<&'a str>,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let start = ConnectionStart {
                connector: "gmail".to_owned(),
                name: Some(account.to_owned()),
                label: email.filter(|e| !e.trim().is_empty()).map(str::to_owned),
                ..ConnectionStart::default()
            };
            self.connections
                .start_app(&start)
                .await
                .map(|flow| flow.authorize_url)
                .map_err(|err| err.to_string())
        })
    }

    fn oauth_callback_page<'a>(&'a self, query: &'a OAuthCallbackQuery) -> BoxFuture<'a, Response> {
        Box::pin(async move {
            crate::routes::connections::callback_page(&self.connections, query).await
        })
    }

    fn resolve_imap<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        explicit: Option<&'a str>,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move {
            let space = self.caller_space(ctx.room, ctx.worker).await;
            self.connections
                .external_connectors()?
                .resolve_imap(explicit, space)
                .await
        })
    }

    fn imap_list_folders<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let Some(external) = self.connections.external_connectors() else {
                return Err("The connections plugin is disabled.".to_owned());
            };
            external.imap_list_folders(id).await
        })
    }

    fn imap_read<'a>(
        &'a self,
        id: &'a str,
        folder: Option<&'a str>,
        limit: Option<u32>,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let Some(external) = self.connections.external_connectors() else {
                return Err("The connections plugin is disabled.".to_owned());
            };
            external.imap_read(id, folder, limit).await
        })
    }

    fn imap_search<'a>(
        &'a self,
        id: &'a str,
        payload: Value,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let Some(external) = self.connections.external_connectors() else {
                return Err("The connections plugin is disabled.".to_owned());
            };
            external.imap_search(id, payload).await
        })
    }

    fn imap_draft<'a>(
        &'a self,
        id: &'a str,
        payload: Value,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let Some(external) = self.connections.external_connectors() else {
                return Err("The connections plugin is disabled.".to_owned());
            };
            external.imap_draft(id, payload).await
        })
    }

    fn imap_send<'a>(
        &'a self,
        id: &'a str,
        payload: Value,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let Some(external) = self.connections.external_connectors() else {
                return Err("The connections plugin is disabled.".to_owned());
            };
            external.imap_send(id, payload).await
        })
    }
}

/// Parameters for constructing a kernel-backed [`Messaging`] service.
#[derive(Clone, Debug)]
pub struct KernelMessagingParams {
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// Where one-time links get their randomness.
    pub random: Arc<dyn RandomSource>,
    /// Push notification service.
    pub push: PushService,
    /// Secrets directory.
    pub secrets_dir: PathBuf,
    /// Public base URL of this server.
    pub public_url: String,
    /// Server task bridge, used unless `deps.tasks` overrides it.
    pub tasks: Arc<dyn hooks::Tasks>,
    /// Restrict approvals to cards and standing OKs (report mode).
    pub card_oks_only: bool,
    /// Optional fact service for person cards on inbound messages.
    pub facts: Option<FactService>,
    /// Gmail account/token/cursor provider.
    pub mail_auth: Arc<dyn gmail::MailAuth>,
    /// Slack outbound poster.
    pub slack_poster: Arc<dyn slack::SlackPoster>,
}

/// Builds a kernel-backed [`Messaging`] service wired over `db`.
#[must_use]
pub fn build_messaging(
    db: &Database,
    deps: MessagingDeps,
    params: KernelMessagingParams,
) -> Messaging {
    let files_dir = crate::services::uploads::UploadService::folder_beside(db.path())
        .with_file_name("files")
        .join("slack");
    let core = Arc::new(KernelMessagingCoreStorage {
        settings: db.settings(),
        log: db.log(),
        events: db.events(),
        chat: db.messages(),
        agents: db.agents(),
        push: params.push,
        facts: params.facts,
    });
    Messaging::new(
        deps,
        MessagingParts {
            clock: params.clock,
            random: params.random,
            core,
            slack_store: Arc::new(KernelSlackStorage(db.slack())),
            mail_store: Arc::new(KernelMailStorage(db.mail())),
            voice_store: Arc::new(KernelVoiceNoteStorage(db.voice_notes())),
            whatsapp_store: Arc::new(KernelWhatsAppStorage(db.whatsapp())),
            rooms: Arc::new(KernelMessagingRoomStore(db.rooms())),
            routing: Arc::new(KernelIntakeRoutingStorage(db.clone())),
            files_dir,
            secrets_dir: params.secrets_dir,
            public_url: params.public_url,
            tasks: params.tasks,
            card_oks_only: params.card_oks_only,
            mail_auth: params.mail_auth,
            slack_poster: params.slack_poster,
        },
    )
}

/// Attaches the kernel [`HookBus`] so ingested signals dispatch `on_signal_event`.
pub fn attach_hooks(messaging: &Messaging, hooks: HookBus) {
    messaging.use_hooks(Arc::new(KernelSignalDispatcher(hooks)));
}

/// Kernel messaging task and WhatsApp answer adapters.
pub mod hooks {
    use std::fmt;

    use futures_util::future::BoxFuture;
    use opensecond_core::RoomId;
    pub use opensecond_plugin_messaging::hooks::*;

    /// The server's tasks, as messaging uses them: a project's room is the room named after it
    /// (made, with its standing instructions as its first event, when messaging needs it), an
    /// owner's answer is a `Chose: <answer>` line of the owner's in the task's history that names
    /// the ask it answered (the task's latest ask when it was given), and an ask is also pushed to
    /// the phones.
    #[derive(Clone, Debug)]
    pub struct ServerTasks {
        tasks: crate::services::tasks::TaskService,
        rooms: opensecond_db::RoomStore,
        events: opensecond_db::EventStore,
        push: crate::services::push::PushService,
        clock: std::sync::Arc<dyn opensecond_core::Clock>,
    }

    impl ServerTasks {
        /// The tasks of `tasks`, the rooms of `rooms` (a project's room's instructions go to
        /// `events`), asks pushed through `push`.
        #[must_use]
        pub fn new(
            tasks: crate::services::tasks::TaskService,
            rooms: opensecond_db::RoomStore,
            events: opensecond_db::EventStore,
            push: crate::services::push::PushService,
            clock: std::sync::Arc<dyn opensecond_core::Clock>,
        ) -> Self {
            Self {
                tasks,
                rooms,
                events,
                push,
                clock,
            }
        }

        /// The room named `name` exactly (in any case).
        async fn room_named(&self, name: &str) -> Result<Option<RoomId>, HookError> {
            let key = name.trim().to_lowercase();
            Ok(self
                .rooms
                .list()
                .await
                .map_err(failed)?
                .into_iter()
                .find(|room| room.name.to_lowercase() == key)
                .map(|room| room.id))
        }
    }

    /// A failure of another area, in its words.
    fn failed(error: impl fmt::Display) -> HookError {
        HookError::Failed(error.to_string())
    }

    /// The id of task `task`.
    fn task_id(task: TaskId) -> opensecond_core::task::TaskId {
        opensecond_core::task::TaskId::new(task)
    }

    /// The answer in a history line of the owner's, `Chose: <answer>`.
    fn chose(text: &str) -> Option<&str> {
        text.strip_prefix("Chose: ").map(str::trim)
    }

    impl Tasks for ServerTasks {
        fn create<'a>(
            &'a self,
            title: &'a str,
            room: RoomId,
        ) -> BoxFuture<'a, Result<TaskId, HookError>> {
            Box::pin(async move {
                let project = if room == RoomId::MAIN {
                    None
                } else {
                    self.rooms
                        .get(room)
                        .await
                        .map_err(failed)?
                        .map(|room| room.name)
                };
                let new = opensecond_db::NewTask {
                    title: title.to_owned(),
                    project,
                    ..opensecond_db::NewTask::default()
                };
                let made = self
                    .tasks
                    .create(new, opensecond_core::task::Who::Assistant)
                    .await
                    .map_err(failed)?;
                Ok(made.id.get())
            })
        }

        fn is_open(&self, task: TaskId) -> BoxFuture<'_, Result<Option<bool>, HookError>> {
            Box::pin(async move {
                let status = self.tasks.status_of(task_id(task)).await.map_err(failed)?;
                Ok(status.map(opensecond_core::task::Status::is_open))
            })
        }

        fn ask(&self, task: TaskId, ask: Ask) -> BoxFuture<'_, Result<AskId, HookError>> {
            Box::pin(async move {
                let Ask {
                    question,
                    options,
                    title,
                    brief,
                    approve,
                } = ask;
                let input = crate::services::tasks::AskInput {
                    question: question.clone(),
                    options: options
                        .into_iter()
                        .map(opensecond_core::task::ask::OptionIn::Plain)
                        .collect(),
                    action: Some(title.clone()).filter(|t| !t.trim().is_empty()),
                    kind: approve.then(|| "approve".to_owned()),
                    brief: Some(brief).filter(|b| !b.is_empty()),
                    ..crate::services::tasks::AskInput::default()
                };
                let (_, id) = self
                    .tasks
                    .ask_with_id(task_id(task), input, opensecond_core::task::Who::Assistant)
                    .await
                    .map_err(failed)?;
                let head = if title.trim().is_empty() {
                    "Needs you".to_owned()
                } else {
                    title
                };
                let alert = opensecond_core::push::Alert::new(head, &question, None);
                self.push.push(&alert).await;
                Ok(id)
            })
        }

        fn note(&self, task: TaskId, text: String) -> BoxFuture<'_, Result<(), HookError>> {
            Box::pin(async move {
                self.tasks
                    .note(
                        task_id(task),
                        opensecond_core::task::Who::Assistant,
                        &text,
                        false,
                    )
                    .await
                    .map_err(failed)
            })
        }

        fn answers(&self, task: TaskId, ask: AskId) -> BoxFuture<'_, Result<Answers, HookError>> {
            Box::pin(async move {
                let id = task_id(task);
                let chosen = self
                    .tasks
                    .answers_to(id, ask)
                    .await
                    .map_err(failed)?
                    .into_iter()
                    .filter(|line| line.who == opensecond_core::task::Who::Person)
                    .filter_map(|line| {
                        chose(&line.text).map(|choice| Chosen {
                            at: line.at,
                            choice: choice.to_owned(),
                        })
                    })
                    .collect();
                let latest = self.tasks.last_ask(id).await.map_err(failed)?;
                Ok(Answers { chosen, latest })
            })
        }

        fn done(&self, task: TaskId) -> BoxFuture<'_, Result<(), HookError>> {
            Box::pin(async move {
                let tid = task_id(task);
                let room_id = self.tasks.scope_of(tid).await.map_err(failed)?;
                let wi = self.tasks.work_items();
                let item = wi.get(room_id).await.map_err(failed)?;
                if !matches!(
                    item.as_ref().map(|i| i.work_kind),
                    Some(
                        opensecond_core::work_item::WorkKind::PersonalTodo
                            | opensecond_core::work_item::WorkKind::SessionTask
                    )
                ) {
                    return Err(failed(
                        "messaging hook may only auto-close personal_todo or session_task work items",
                    ));
                }
                let now = self.clock.now();
                let _ = wi
                    .record_evidence(
                        opensecond_db::RecordEvidenceInput {
                            thread_id: room_id,
                            kind: opensecond_core::work_item::EvidenceKind::Artifact,
                            external_uri: format!("opensecond://messaging/hook/{}", tid.get()),
                            external_id: Some(format!("messaging_hook:{}", tid.get())),
                            commit_sha: None,
                            state: opensecond_core::work_item::EvidenceState::Passed,
                            trust_level:
                                opensecond_core::work_item::EvidenceTrustLevel::KernelObserved,
                            source_plugin: "messaging".to_owned(),
                            payload_json: serde_json::json!({ "resolved": true }),
                            observed_at: now,
                            idempotency_key: Some(format!("messaging_hook:done:{}", tid.get())),
                            auto_advance: true,
                        },
                        now,
                    )
                    .await
                    .map_err(failed)?;
                let _ = wi
                    .transition_stage(
                        opensecond_db::TransitionStageInput {
                            thread_id: room_id,
                            to: opensecond_core::work_item::WorkStatus::Done,
                            actor: opensecond_core::work_item::WorkActor::human_owner("kernel"),
                            reason: Some("Completed by messaging hook".to_owned()),
                            manual_close: true,
                            idempotency_key: None,
                        },
                        now,
                    )
                    .await
                    .map_err(failed)?;
                self.tasks
                    .update(
                        tid,
                        opensecond_core::task::TaskChange::status(
                            opensecond_core::task::Status::Done,
                        ),
                        opensecond_core::task::Who::Person,
                        None,
                    )
                    .await
                    .map(|_| ())
                    .map_err(failed)
            })
        }

        fn project_room<'a>(
            &'a self,
            name: &'a str,
            instructions: &'a str,
            make: bool,
        ) -> BoxFuture<'a, Result<Option<RoomId>, HookError>> {
            Box::pin(async move {
                if let Some(room) = self.room_named(name).await? {
                    return Ok(Some(room));
                }
                if !make || name.trim().is_empty() {
                    return Ok(None);
                }
                let now = self.clock.now();
                let room = self.rooms.create(name.trim(), now).await.map_err(failed)?;
                if !instructions.trim().is_empty() {
                    let event = opensecond_core::event::NewEvent::new(
                        room.id,
                        "instructions",
                        instructions.trim().to_owned(),
                    );
                    self.events.add(event, now).await.map_err(failed)?;
                }
                Ok(Some(room.id))
            })
        }
    }

    /// The assistant's own WhatsApp number takes the person's answers on its linking task first
    /// (`Link`, `New code`, `Linked it`, a phone number written on the task).
    #[derive(Clone, Debug)]
    pub struct WhatsAppAnswers(pub super::whatsapp::WhatsAppService);

    impl crate::services::tasks::AnswerTaker for WhatsAppAnswers {
        fn decide<'a>(
            &'a self,
            task: opensecond_core::task::TaskId,
            choice: &'a str,
        ) -> BoxFuture<'a, bool> {
            Box::pin(async move {
                match self.0.decide(task.get(), choice).await {
                    Ok(taken) => taken,
                    Err(error) => {
                        tracing::warn!(%error, %task, "the WhatsApp number couldn't read its task");
                        false
                    }
                }
            })
        }

        fn message<'a>(
            &'a self,
            task: opensecond_core::task::TaskId,
            text: &'a str,
        ) -> BoxFuture<'a, bool> {
            Box::pin(async move { self.0.task_message(task.get(), text).await })
        }
    }
}

/// Kernel WhatsApp Web bridge over `BrowserService`.
pub mod whatsapp_web {
    use futures_util::future::BoxFuture;
    pub use opensecond_plugin_messaging::whatsapp_web::*;

    /// WhatsApp Web in the server's own browser (`BrowserService::whatsapp_draft` and
    /// `whatsapp_send`): what production sends through whenever a browser is set up.
    #[derive(Clone, Debug)]
    pub struct BrowserWhatsAppWeb {
        browser: crate::services::browser::BrowserService,
    }

    impl BrowserWhatsAppWeb {
        /// Over the server's browser.
        #[must_use]
        pub const fn new(browser: crate::services::browser::BrowserService) -> Self {
            Self { browser }
        }
    }

    fn from_browser(error: crate::services::browser::whatsapp::WaError) -> WebSendError {
        use crate::services::browser::whatsapp::WaError;
        match error {
            WaError::NotAvailable => WebSendError::NotAvailable,
            WaError::NotLinked(words) => WebSendError::NotLinked(words),
            WaError::NotLoaded => WebSendError::NotLoaded,
            WaError::NotOne(words) => WebSendError::NotOne(words),
            WaError::NotOpened(words) => WebSendError::NotOpened(words),
            WaError::Changed => WebSendError::Changed,
            WaError::Failed(words) => WebSendError::Failed(words),
            other => WebSendError::Failed(other.to_string()),
        }
    }

    impl WhatsAppWeb for BrowserWhatsAppWeb {
        fn type_draft<'a>(
            &'a self,
            contact: &'a Contact,
            text: &'a str,
        ) -> BoxFuture<'a, Result<String, WebSendError>> {
            Box::pin(async move {
                let chat = crate::services::browser::whatsapp::WaChat {
                    name: contact.name.clone(),
                    phone: contact.phone.clone(),
                    me: contact.me,
                };
                self.browser
                    .whatsapp_draft(&chat, text, None)
                    .await
                    .map_err(from_browser)
            })
        }

        fn send<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Tick, WebSendError>> {
            Box::pin(async move {
                use crate::services::browser::whatsapp::WaTick;
                self.browser
                    .whatsapp_send(text)
                    .await
                    .map(|tick| match tick {
                        WaTick::Delivered => Tick::Delivered,
                        WaTick::Sent => Tick::Sent,
                        WaTick::Unconfirmed => Tick::Unconfirmed,
                    })
                    .map_err(from_browser)
            })
        }

        fn available(&self) -> bool {
            self.browser.configured()
        }
    }
}

/// Kernel intake routing adapter exposing `INTAKE_PRIVACY` as an `opensecond_db::SettingKey`
/// and `IntakeRouter::new(&Database)`.
pub mod router {
    use std::sync::Arc;

    use opensecond_db::{Database, SettingKey};
    pub use opensecond_plugin_messaging::router::{
        IntakeAction, IntakeEvent, IntakePrivacyConfig, IntakeRouteEngine, IntakeRoutingSnapshot,
        RoomProfileScorer, is_local_only, resolved_action, trust_label_for,
    };

    use super::{KernelIntakeRoutingStorage, MessagingStorageError};

    /// Setting key storing per-chat/per-source privacy classifications and explicit room overrides.
    pub const INTAKE_PRIVACY: SettingKey<IntakePrivacyConfig> =
        SettingKey::new(opensecond_plugin_sdk::intake_privacy::INTAKE_PRIVACY_SETTING_KEY);

    /// Loads [`IntakeRoutingSnapshot`] from the server database and builds [`IntakeRouteEngine`]s.
    #[derive(Clone, Debug)]
    pub struct IntakeRouter(opensecond_plugin_messaging::router::IntakeRouter);

    impl IntakeRouter {
        /// Constructs a router backed by `db`.
        #[must_use]
        pub fn new(db: &Database) -> Self {
            Self(opensecond_plugin_messaging::router::IntakeRouter::new(
                Arc::new(KernelIntakeRoutingStorage(db.clone())),
            ))
        }

        /// Reads the current privacy policy and routing state.
        ///
        /// # Errors
        ///
        /// [`MessagingStorageError`] if any backing store query or privacy decode fails.
        pub async fn load_snapshot(&self) -> Result<IntakeRoutingSnapshot, MessagingStorageError> {
            self.0.load_snapshot().await
        }

        /// Loads a fresh snapshot and compiles an [`IntakeRouteEngine`].
        ///
        /// # Errors
        ///
        /// [`MessagingStorageError`] if reading routing policy or database metadata fails.
        pub async fn load_engine(&self) -> Result<IntakeRouteEngine, MessagingStorageError> {
            self.0.load_engine().await
        }
    }
}
