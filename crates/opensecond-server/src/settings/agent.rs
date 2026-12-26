//! The assistant's switch and stop buttons: `on` (pause or resume), `interrupt` (stop the
//! answer being written in the body's room), `testLimit` (that room's next answer counts as its
//! account running out), and the app's cancel buttons for a check-in (`cancelCheckin`, its
//! time) and a watch (`stopWatch`, its number).

use serde_json::Value;

use super::{Action, ActionContext, ActionError, Body};
use crate::services::wake::WakeScope;

/// `{ on: bool }`: pause (`false`: every room's turn stops, nothing wakes the assistant) or
/// resume.
#[derive(Clone, Copy, Debug)]
pub(super) struct On;

impl Action for On {
    fn key(&self) -> &'static str {
        "on"
    }

    async fn apply(&self, ctx: &ActionContext, body: &Body) -> Result<(), ActionError> {
        let Some(on) = body.get("on").and_then(Value::as_bool) else {
            return Ok(());
        };
        ctx.app.wake().set_on(on).await.map_err(ActionError::failed)
    }
}

/// `{ interrupt: true, room? }`: the app's stop button.
#[derive(Clone, Copy, Debug)]
pub(super) struct Interrupt;

impl Action for Interrupt {
    fn key(&self) -> &'static str {
        "interrupt"
    }

    async fn apply(&self, ctx: &ActionContext, body: &Body) -> Result<(), ActionError> {
        if body.get("interrupt") != Some(&Value::Bool(true)) {
            return Ok(());
        }
        if ctx
            .app
            .task_threads()
            .interrupt_thread(ctx.room)
            .await
            .map_err(ActionError::failed)?
        {
            return Ok(());
        }
        ctx.app
            .talk()
            .interrupt(ctx.room)
            .await
            .map_err(ActionError::failed)
    }
}

/// `{ testLimit: true, room? }`: the room's next answer is taken as its account running out.
#[derive(Clone, Copy, Debug)]
pub(super) struct TestLimit;

impl Action for TestLimit {
    fn key(&self) -> &'static str {
        "testLimit"
    }

    fn apply(
        &self,
        ctx: &ActionContext,
        body: &Body,
    ) -> impl Future<Output = Result<(), ActionError>> + Send {
        if body.get("testLimit") == Some(&Value::Bool(true)) {
            ctx.app.talk().assistant().test_limit(ctx.room);
        }
        std::future::ready(Ok(()))
    }
}

/// `{ cancelCheckin: "<its time>" }`.
#[derive(Clone, Copy, Debug)]
pub(super) struct CancelCheckin;

impl Action for CancelCheckin {
    fn key(&self) -> &'static str {
        "cancelCheckin"
    }

    async fn apply(&self, ctx: &ActionContext, body: &Body) -> Result<(), ActionError> {
        let Some(at) = body.get("cancelCheckin").and_then(Value::as_str) else {
            return Ok(());
        };
        ctx.app
            .wake()
            .cancel_checkin(at, WakeScope::Every)
            .await
            .map(drop)
            .map_err(ActionError::failed)
    }
}

/// `{ stopWatch: <its number> }`.
#[derive(Clone, Copy, Debug)]
pub(super) struct StopWatch;

impl Action for StopWatch {
    fn key(&self) -> &'static str {
        "stopWatch"
    }

    async fn apply(&self, ctx: &ActionContext, body: &Body) -> Result<(), ActionError> {
        let Some(id) = body.get("stopWatch").and_then(whole_number) else {
            return Ok(());
        };
        ctx.app
            .wake()
            .stop_watch(id, WakeScope::Every)
            .await
            .map(drop)
            .map_err(ActionError::failed)
    }
}

/// A JSON number as a whole number (a fraction is cut).
fn whole_number(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| {
        let number = value.as_f64()?.trunc();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a watch's number; anything out of range matches no watch"
        )]
        let whole = number as i64;
        Some(whole)
    })
}

/// `{ busySendMode: "queue" | "interrupt" }`: configure what sending in a busy room does.
#[derive(Clone, Copy, Debug)]
pub(super) struct BusySendMode;

impl Action for BusySendMode {
    fn key(&self) -> &'static str {
        "busySendMode"
    }

    fn needs_device(&self) -> bool {
        true
    }

    async fn apply(&self, ctx: &ActionContext, body: &Body) -> Result<(), ActionError> {
        let Some(raw) = body.get("busySendMode") else {
            return Ok(());
        };
        let mode: opensecond_api::talk::BusySendMode = serde_json::from_value(raw.clone())
            .map_err(|_| ActionError::Refused("Invalid busy send mode".to_owned()))?;
        ctx.app
            .talk()
            .set_busy_send_mode(mode)
            .await
            .map_err(ActionError::failed)
    }
}

/// `{ showContextIndicator: bool }`: show or hide the optional room context usage indicator.
#[derive(Clone, Copy, Debug)]
pub(super) struct ShowContextIndicator;

impl Action for ShowContextIndicator {
    fn key(&self) -> &'static str {
        "showContextIndicator"
    }

    fn needs_device(&self) -> bool {
        true
    }

    async fn apply(&self, ctx: &ActionContext, body: &Body) -> Result<(), ActionError> {
        let Some(raw) = body.get("showContextIndicator") else {
            return Ok(());
        };
        let show = raw
            .as_bool()
            .ok_or_else(|| ActionError::Refused("Invalid showContextIndicator value".to_owned()))?;
        ctx.app
            .room_context()
            .set_show_indicator(show)
            .await
            .map_err(ActionError::failed)
    }
}

/// `{ queueCancel: { room, message } }`: remove a waiting message from a room's queue.
#[derive(Clone, Copy, Debug)]
pub(super) struct QueueCancel;

impl Action for QueueCancel {
    fn key(&self) -> &'static str {
        "queueCancel"
    }

    fn needs_device(&self) -> bool {
        true
    }

    async fn apply(&self, ctx: &ActionContext, body: &Body) -> Result<(), ActionError> {
        let Some((room, message)) = parse_queue_target(body, "queueCancel")? else {
            return Ok(());
        };
        ctx.app
            .talk()
            .cancel_queued(room, message)
            .await
            .map(drop)
            .map_err(ActionError::failed)
    }
}

/// `{ queueRunNow: { room, message } }`: interrupt the active turn and run a queued message next.
#[derive(Clone, Copy, Debug)]
pub(super) struct QueueRunNow;

impl Action for QueueRunNow {
    fn key(&self) -> &'static str {
        "queueRunNow"
    }

    fn needs_device(&self) -> bool {
        true
    }

    async fn apply(&self, ctx: &ActionContext, body: &Body) -> Result<(), ActionError> {
        let Some((room, message)) = parse_queue_target(body, "queueRunNow")? else {
            return Ok(());
        };
        if matches!(
            ctx.app.task_threads().route_for(room).await,
            Ok(Some(crate::services::task_threads::ThreadRoute::Steer))
        ) {
            ctx.app
                .task_threads()
                .send_now(room, Some(opensecond_core::MessageId::new(message.get())))
                .await
                .map_err(ActionError::failed)?;
            ctx.app.sync().publish_room(room, None, false).await;
            return Ok(());
        }
        if !ctx.app.talk().run_queued_now(room, message) {
            tracing::debug!(
                room = room.get(),
                message = message.get(),
                "queueRunNow target was no longer queued"
            );
        }
        Ok(())
    }
}

/// `{ queueEdit: { room, message, text } }`: change what a waiting message says before its turn
/// starts.
#[derive(Clone, Copy, Debug)]
pub(super) struct QueueEdit;

impl Action for QueueEdit {
    fn key(&self) -> &'static str {
        "queueEdit"
    }

    fn needs_device(&self) -> bool {
        true
    }

    async fn apply(&self, ctx: &ActionContext, body: &Body) -> Result<(), ActionError> {
        let Some(raw) = body.get("queueEdit") else {
            return Ok(());
        };
        let edit: opensecond_api::settings::QueueEdit = serde_json::from_value(raw.clone())
            .map_err(|_| ActionError::Refused("Invalid queue edit".to_owned()))?;
        if edit.room.get() <= 0 || edit.message.get() <= 0 {
            return Err(ActionError::Refused(
                "Queue room and message ids must be positive".to_owned(),
            ));
        }
        if edit.text.encode_utf16().count() > QUEUE_EDIT_MAX {
            return Err(ActionError::Refused("The message is too long".to_owned()));
        }
        let room = crate::convert::room_from_api(edit.room);
        let message = crate::convert::queued_from_api(edit.message);
        match ctx.app.talk().edit_queued(room, message, edit.text).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(ActionError::Refused(
                "That message is no longer queued".to_owned(),
            )),
            Err(crate::services::talk::TalkError::Blank) => Err(ActionError::Refused(
                "A queued message can't be blank".to_owned(),
            )),
            Err(error) => Err(ActionError::failed(error)),
        }
    }
}

/// The most UTF-16 units an edited queued message may have, as `POST /api/talk` takes.
const QUEUE_EDIT_MAX: usize = 100_000;

fn parse_queue_target(
    body: &Body,
    key: &str,
) -> Result<Option<(opensecond_core::RoomId, opensecond_core::QueuedId)>, ActionError> {
    let Some(raw) = body.get(key) else {
        return Ok(None);
    };
    let target: opensecond_api::settings::QueueTarget = serde_json::from_value(raw.clone())
        .map_err(|_| ActionError::Refused("Invalid queue target".to_owned()))?;
    if target.room.get() <= 0 || target.message.get() <= 0 {
        return Err(ActionError::Refused(
            "Queue room and message ids must be positive".to_owned(),
        ));
    }
    Ok(Some((
        crate::convert::room_from_api(target.room),
        crate::convert::queued_from_api(target.message),
    )))
}
