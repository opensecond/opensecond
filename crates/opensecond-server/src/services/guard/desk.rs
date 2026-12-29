//! [`GuardHeard`] hands every message of the owner's to [`Guard::answer_heard`].
//!
//! The browser and Mac tools' `TaskDesk` and `StepGate` adapters (`GuardDesk` and `GuardGate`)
//! live in `crate::services::browser` so the guard rails stay decoupled from browser types.

use futures_util::future::BoxFuture;
use opensecond_core::RoomId;

use super::Guard;

/// Hears each of the owner's messages for the guard rails: their clear go answers the Go ahead
/// card it's about ([`Guard::answer_heard`]).
#[derive(Clone, Debug)]
pub struct GuardHeard(pub Guard);

impl crate::services::talk::OwnerHeard for GuardHeard {
    fn heard(&self, room: RoomId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            match self.0.answer_heard(room).await {
                Ok(tasks) if !tasks.is_empty() => {
                    tracing::info!(%room, count = tasks.len(), "the owner's go answered Go ahead cards");
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "the owner's go wasn't heard"),
            }
        })
    }
}
