//! `POST /api/messages/{id}/actions/{action_id}`: resolves an inline
//! [`opensecond_api::chat::ActionPromptBlock`] attached to a chat message.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::chat::{
    ActionPromptBlock, MessageBlock, ResolveActionPromptRequest, ResolveActionPromptResponse,
};
use opensecond_api::error::ErrorBody;
use opensecond_core::MessageId;
use opensecond_db::{NewMessageBlock, StoredMessageBlock};

use crate::app::AppState;
use crate::convert::message_to_api;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};

enum Resolution {
    Updated {
        blocks: Vec<NewMessageBlock>,
        resolved: ActionPromptBlock,
    },
    AlreadySame(ActionPromptBlock),
    Conflict,
    NotFound,
}

fn find_and_resolve(
    stored: &[StoredMessageBlock],
    action_id: &str,
    label_override: Option<&str>,
) -> Resolution {
    let mut target_idx = None;
    let mut target_block = None;
    let mut target_label = None;

    for (idx, item) in stored.iter().enumerate() {
        if item.kind != "action_prompt" {
            continue;
        }
        let Ok(MessageBlock::ActionPrompt(block)) =
            MessageBlock::from_stored(&item.kind, &item.payload_json)
        else {
            continue;
        };
        if let Some(button) = block.actions.iter().find(|btn| btn.id == action_id) {
            target_idx = Some(idx);
            target_label = Some(button.label.clone());
            target_block = Some(*block);
            break;
        }
    }

    let (Some(idx), Some(mut block), Some(default_label)) =
        (target_idx, target_block, target_label)
    else {
        return Resolution::NotFound;
    };

    if let Some(existing) = block.resolved_action_id.as_deref() {
        return if existing == action_id {
            Resolution::AlreadySame(block)
        } else {
            Resolution::Conflict
        };
    }

    let label = label_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or(default_label, str::to_owned);
    block.resolved_action_id = Some(action_id.to_owned());
    block.resolved_label = Some(label);

    let Ok(updated_payload) = serde_json::to_string(&block) else {
        return Resolution::NotFound;
    };
    let blocks = stored
        .iter()
        .enumerate()
        .map(|(i, item)| NewMessageBlock {
            kind: item.kind.clone(),
            payload_json: if i == idx {
                updated_payload.clone()
            } else {
                item.payload_json.clone()
            },
        })
        .collect();

    Resolution::Updated {
        blocks,
        resolved: block,
    }
}

async fn persist_and_publish_resolution(
    app: &AppState,
    room: opensecond_core::RoomId,
    message_id: MessageId,
    blocks: &[NewMessageBlock],
) -> Result<(), Box<Response>> {
    if let Err(error) = app
        .talk()
        .blocks()
        .set(message_id, blocks, app.clock().now())
        .await
    {
        tracing::error!(%error, message_id = message_id.get(), "failed updating action prompt block");
        return Err(Box::new(ApiError::Internal.into_response()));
    }
    if let Err(error) = app.talk().publish_message_update(room, message_id).await {
        tracing::warn!(%error, %room, message_id = message_id.get(), "failed publishing action prompt update");
    }
    app.sync().publish_room(room, None, false).await;
    Ok(())
}

/// Resolves an inline `action_prompt` block button on a chat message.
#[utoipa::path(
    post,
    path = "/api/messages/{id}/actions/{action_id}",
    tag = "state",
    security(("bearer" = [])),
    params(
        ("id" = i64, Path, description = "The message id holding the action prompt block"),
        ("action_id" = String, Path, description = "The chosen action button identifier")
    ),
    request_body = ResolveActionPromptRequest,
    responses(
        (status = 200, description = "The resolved action prompt block", body = ResolveActionPromptResponse),
        (status = 400, description = "Invalid message id, action id, or request body", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such message, action prompt block, or action id", body = ErrorBody),
        (status = 409, description = "Action prompt was already resolved to a different action", body = ErrorBody),
    )
)]
pub(super) async fn resolve_action_prompt(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path((raw_id, action_id)): Path<(i64, String)>,
    body: Result<Valid<ResolveActionPromptRequest>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    if raw_id <= 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("Message id must be a positive number")),
        )
            .into_response();
    }
    if action_id.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new("Action id must not be blank")),
        )
            .into_response();
    }
    let Valid(req) = match body {
        Ok(valid) => valid,
        Err(invalid) => return ApiError::Invalid(invalid).into_response(),
    };

    let message_id = MessageId::new(raw_id);
    let message = match app.messages().get(message_id).await {
        Ok(Some(msg)) => msg,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(ErrorBody::new(format!("No message {raw_id}"))),
            )
                .into_response();
        }
        Err(error) => {
            tracing::error!(%error, message_id = raw_id, "failed loading message for action prompt");
            return ApiError::Internal.into_response();
        }
    };

    let block_store = app.talk().blocks();
    let stored = match block_store.of_messages(&[message_id]).await {
        Ok(mut map) => map.remove(&message_id).unwrap_or_default(),
        Err(error) => {
            tracing::error!(%error, message_id = raw_id, "failed loading message blocks");
            return ApiError::Internal.into_response();
        }
    };

    let block = match find_and_resolve(&stored, &action_id, req.label.as_deref()) {
        Resolution::NotFound => {
            return (
                StatusCode::NOT_FOUND,
                Json(ErrorBody::new(format!(
                    "No action prompt with action {action_id:?} on message {raw_id}"
                ))),
            )
                .into_response();
        }
        Resolution::Conflict => {
            return (
                StatusCode::CONFLICT,
                Json(ErrorBody::with_code(
                    "Action prompt was already resolved to a different action.",
                    "action_already_resolved",
                )),
            )
                .into_response();
        }
        Resolution::AlreadySame(existing) => existing,
        Resolution::Updated { blocks, resolved } => {
            if let Err(response) =
                persist_and_publish_resolution(&app, message.room, message_id, &blocks).await
            {
                return *response;
            }
            resolved
        }
    };

    (
        StatusCode::OK,
        Json(ResolveActionPromptResponse {
            message_id: message_to_api(message_id),
            action_id,
            block,
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use opensecond_api::chat::ActionPromptButton;

    use super::*;

    fn stored_prompt(
        id: i64,
        resolved_action_id: Option<&str>,
        resolved_label: Option<&str>,
    ) -> StoredMessageBlock {
        let block = ActionPromptBlock {
            prompt: "Deploy now?".to_owned(),
            actions: vec![
                ActionPromptButton {
                    id: "yes".to_owned(),
                    label: "Deploy".to_owned(),
                    style: Some("primary".to_owned()),
                    reply_text: None,
                },
                ActionPromptButton {
                    id: "no".to_owned(),
                    label: "Skip".to_owned(),
                    style: Some("secondary".to_owned()),
                    reply_text: None,
                },
            ],
            resolved_action_id: resolved_action_id.map(str::to_owned),
            resolved_label: resolved_label.map(str::to_owned),
        };
        StoredMessageBlock {
            id,
            message_id: MessageId::new(10),
            position: 0,
            kind: "action_prompt".to_owned(),
            payload_json: serde_json::to_string(&block).unwrap(),
            created_at: Timestamp::UNIX_EPOCH,
        }
    }

    #[test]
    fn resolves_action_prompt_idempotently_and_rejects_conflicts() {
        let stored = [stored_prompt(1, None, None)];
        match find_and_resolve(&stored, "yes", None) {
            Resolution::Updated { blocks, resolved } => {
                assert_eq!(blocks.len(), 1);
                assert_eq!(resolved.resolved_action_id.as_deref(), Some("yes"));
                assert_eq!(resolved.resolved_label.as_deref(), Some("Deploy"));
            }
            _ => panic!("expected Updated"),
        }

        match find_and_resolve(&stored, "no", Some("  Later  ")) {
            Resolution::Updated { resolved, .. } => {
                assert_eq!(resolved.resolved_action_id.as_deref(), Some("no"));
                assert_eq!(resolved.resolved_label.as_deref(), Some("Later"));
            }
            _ => panic!("expected Updated with custom label"),
        }

        let already = [stored_prompt(1, Some("yes"), Some("Deploy"))];
        assert!(matches!(
            find_and_resolve(&already, "yes", None),
            Resolution::AlreadySame(_)
        ));
        assert!(matches!(
            find_and_resolve(&already, "no", None),
            Resolution::Conflict
        ));
        assert!(matches!(
            find_and_resolve(&stored, "unknown", None),
            Resolution::NotFound
        ));
    }
}
