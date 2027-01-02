//! Structured interactive cards ([`MessageBlock`]) attached to assistant chat messages.
//!
//! Persisted in `message_blocks`, hydrated in `GET /api/state`, `GET /api/history`, and `LiveHub`
//! `chat_message` frames. Unknown stored `kind` values degrade gracefully to
//! [`MessageBlock::Unknown`].

use opensecond_api as api;
use opensecond_api::chat::{ChatMessage, DecisionCardBlock, DecisionCardState, MessageBlock};
use opensecond_core::guard::key_mask::mask as mask_secrets;
use opensecond_core::task::{AskId, TaskId};
use opensecond_core::{MessageId, RoomId};
use opensecond_db::{DbError, MessageBlockStore, NewMessageBlock};

use opensecond_server_foundation::convert::{
    message_from_api, message_to_api, room_to_api, task_to_api,
};

/// Masks user-visible text inside a structured [`api::choices::Choice`] card.
#[must_use]
pub fn mask_choice(choice: &api::choices::Choice) -> api::choices::Choice {
    api::choices::Choice {
        label: mask_secrets(&choice.label, &[], None),
        title: choice.title.as_deref().map(|s| mask_secrets(s, &[], None)),
        summary: choice
            .summary
            .as_deref()
            .map(|s| mask_secrets(s, &[], None)),
        badge: choice.badge.as_deref().map(|s| mask_secrets(s, &[], None)),
        then: choice.then.as_deref().map(|s| mask_secrets(s, &[], None)),
        more: choice.more.as_deref().map(|s| mask_secrets(s, &[], None)),
        fields: choice.fields.as_ref().map(|fields| {
            fields
                .iter()
                .map(|field| api::choices::ChoiceField {
                    key: mask_secrets(&field.key, &[], None),
                    value: mask_secrets(&field.value, &[], None),
                })
                .collect()
        }),
        why: choice.why.as_deref().map(|s| mask_secrets(s, &[], None)),
        media: choice.media.clone(),
    }
}

/// Builds a masked, ask-linked [`DecisionCardBlock`] directly from the authoritative ask record.
#[must_use]
pub fn decision_block_from_ask(
    task_id: TaskId,
    room_id: RoomId,
    ask_id: AskId,
    action: &str,
    decision: &api::tasks::Decision,
) -> DecisionCardBlock {
    DecisionCardBlock {
        ask_id: Some(message_to_api(MessageId::new(ask_id.get()))),
        task_id: Some(task_to_api(task_id)),
        thread_id: Some(room_to_api(room_id)),
        session_id: None,
        action: Some(mask_secrets(action, &[], None)),
        question: mask_secrets(&decision.question, &[], None),
        options: decision
            .options
            .iter()
            .map(|o| mask_secrets(o, &[], None))
            .collect(),
        choices: decision
            .choices
            .as_ref()
            .map(|items| items.iter().map(mask_choice).collect()),
        notes: decision
            .notes
            .as_ref()
            .map(|items| items.iter().map(|n| mask_secrets(n, &[], None)).collect()),
        context: decision
            .context
            .as_deref()
            .map(|c| mask_secrets(c, &[], None)),
        brief: decision.brief.as_ref().map(|items| {
            items
                .iter()
                .map(|item| mask_secrets(item, &[], None))
                .collect()
        }),
        recommend: decision.recommend,
        draft: decision
            .draft
            .as_deref()
            .map(|d| mask_secrets(d, &[], None)),
        chat: decision.chat.clone(),
        kind: decision.kind.clone(),
        multi_select: false,
        urgency: decision.urgency.clone(),
        asked: decision.asked.clone(),
        checked: decision.checked.clone(),
        state: Some(DecisionCardState::Open),
        answered_choice: None,
        answered_at: None,
    }
}

/// Persists `blocks` for `message` in display order. Does nothing when `blocks` is empty.
///
/// # Errors
///
/// [`DbError`] when persisting blocks fails.
pub async fn keep(
    store: &MessageBlockStore,
    message: MessageId,
    blocks: &[MessageBlock],
    now: jiff::Timestamp,
) -> Result<(), DbError> {
    if blocks.is_empty() {
        return Ok(());
    }
    let mut entries = Vec::with_capacity(blocks.len());
    for block in blocks {
        let Ok(payload_json) = block.payload_json() else {
            tracing::warn!(
                kind = block.kind(),
                "message block payload could not be serialized"
            );
            continue;
        };
        entries.push(NewMessageBlock {
            kind: block.kind().to_owned(),
            payload_json,
        });
    }
    if entries.is_empty() {
        return Ok(());
    }
    store.set(message, &entries, now).await
}

/// Hydrates each chat line's [`ChatMessage::blocks`] from `store`.
///
/// # Errors
///
/// [`DbError`] when reading blocks fails.
pub async fn fill(store: &MessageBlockStore, lines: &mut [ChatMessage]) -> Result<(), DbError> {
    let ids: Vec<MessageId> = lines.iter().map(|line| message_from_api(line.id)).collect();
    let kept = store.of_messages(&ids).await?;
    apply(kept, lines);
    Ok(())
}

/// Applies pre-fetched message blocks onto `lines`.
pub fn apply(
    mut kept: std::collections::BTreeMap<MessageId, Vec<opensecond_db::StoredMessageBlock>>,
    lines: &mut [ChatMessage],
) {
    if kept.is_empty() {
        return;
    }
    for line in lines {
        if let Some(stored_blocks) = kept.remove(&message_from_api(line.id)) {
            let mut decoded = Vec::with_capacity(stored_blocks.len());
            for stored in stored_blocks {
                match MessageBlock::from_stored(&stored.kind, &stored.payload_json) {
                    Ok(block) => decoded.push(block),
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            id = %line.id,
                            kind = %stored.kind,
                            "a message block's JSON could not be parsed"
                        );
                    }
                }
            }
            line.blocks = decoded;
        }
    }
}
