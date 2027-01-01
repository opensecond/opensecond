//! Queued thread turn helpers and stored-to-wire `ChatMessage` mapping for runner threads.

use jiff::Timestamp;
use opensecond_api::chat::{ChatMessage, MessageBlock};
use opensecond_core::RoomId;
use opensecond_core::message::{Author, age_label};
use opensecond_core::{Clock, MessageId};
use opensecond_db::{Database, SettingKey};
use serde::{Deserialize, Serialize};

use crate::convert::{message_to_api, timestamp_to_api};
use crate::services::live::LiveHub;
use crate::services::uploads::chat_file;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueuedThreadTurn {
    #[serde(alias = "message_id")]
    pub message_id: i64,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<opensecond_api::chat::ChatFile>,
    #[serde(default)]
    pub held_after_stop: bool,
}

pub(crate) fn queued_key(room: RoomId) -> SettingKey<Vec<QueuedThreadTurn>> {
    SettingKey::named(format!("threadQueued:{room}"))
}

pub(crate) async fn notify_queued_cleared(
    db: &Database,
    live: &LiveHub,
    sync: Option<&crate::services::sync::SyncService>,
    clock: &dyn Clock,
    room: RoomId,
    cleared_ids: &[MessageId],
) {
    if cleared_ids.is_empty() {
        return;
    }
    let space_id = db.rooms().space_of(room).await.ok().flatten();
    let now = clock.now();
    let mut files_map = db
        .files()
        .of_messages(cleared_ids)
        .await
        .unwrap_or_default();
    let mut blocks_map = db
        .message_blocks()
        .of_messages(cleared_ids)
        .await
        .unwrap_or_default();
    let messages = db.messages();
    let sync_changes = db.sync_changes();
    for &msg_id in cleared_ids {
        let Some(stored) = messages.get(msg_id).await.ok().flatten() else {
            continue;
        };
        let seq = sync_changes
            .record(&opensecond_db::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Message,
                msg_id.get().to_string(),
                Some(room),
                space_id,
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ))
            .await
            .ok();
        let blocks = blocks_map
            .remove(&msg_id)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|item| MessageBlock::from_stored(&item.kind, &item.payload_json).ok())
            .collect();
        let files = files_map
            .remove(&msg_id)
            .unwrap_or_default()
            .iter()
            .map(chat_file)
            .collect();
        let mut chat_msg = chat_message_from_stored(&stored, now, blocks);
        chat_msg.files = files;
        chat_msg.queued = false;
        live.push_message_with_sync(
            room,
            None,
            chat_msg.clone(),
            seq,
            stored.client_id.clone(),
            stored.author_is_guest,
        );
        if let Some(sync_svc) = sync {
            sync_svc
                .publish_message(room, None, &stored, &chat_msg, None, None)
                .await;
        }
    }
    live.notify_room_changed(room);
}

pub(crate) fn chat_message_from_stored(
    msg: &opensecond_core::message::Message,
    now: Timestamp,
    blocks: Vec<MessageBlock>,
) -> ChatMessage {
    ChatMessage {
        id: message_to_api(msg.id),
        mine: msg.author == Author::User,
        event: msg.author == Author::Event,
        text: msg.text.clone(),
        time: age_label(msg.created_at, now),
        at: timestamp_to_api(msg.created_at),
        files: Vec::new(),
        reply: None,
        quotes: Vec::new(),
        refs: Vec::new(),
        trace: None,
        threads: Vec::new(),
        rollup: None,
        pinned: false,
        proposals: Vec::new(),
        author_agent_id: msg
            .author_agent_id
            .as_ref()
            .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str())),
        suggested_replies: Vec::new(),
        blocks,
        recalled_from: Vec::new(),
        queued: false,
    }
}
