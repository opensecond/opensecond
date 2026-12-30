//! Between the domain's types (`opensecond-core`) and the contract's (`opensecond-api`).
//!
//! Both crates have their own id newtypes, and neither depends on the other, so the orphan
//! rule leaves no `From` between them: the conversions go through `i64` here. Instants become
//! the contract's text, JavaScript's `toISOString()`: UTC with milliseconds.

use jiff::Timestamp;
use opensecond_api as api;

/// The contract's room id for a domain one.
#[must_use]
pub fn room_to_api(room: opensecond_core::RoomId) -> api::ids::RoomId {
    api::ids::RoomId::from(i64::from(room))
}

/// The domain's room id for a contract one.
#[must_use]
pub fn room_from_api(room: api::ids::RoomId) -> opensecond_core::RoomId {
    opensecond_core::RoomId::from(i64::from(room))
}

/// The contract's message id for a domain one.
#[must_use]
pub fn message_to_api(message: opensecond_core::MessageId) -> api::ids::MessageId {
    api::ids::MessageId::from(i64::from(message))
}

/// The domain's message id for a contract one.
#[must_use]
pub fn message_from_api(message: api::ids::MessageId) -> opensecond_core::MessageId {
    opensecond_core::MessageId::from(i64::from(message))
}

/// The contract's queued message id for a domain one.
#[must_use]
pub fn queued_to_api(queued: opensecond_core::QueuedId) -> api::ids::QueuedId {
    api::ids::QueuedId::from(i64::from(queued))
}

/// The domain's queued message id for a contract one.
#[must_use]
pub fn queued_from_api(queued: api::ids::QueuedId) -> opensecond_core::QueuedId {
    opensecond_core::QueuedId::from(i64::from(queued))
}

/// The contract's device id for a domain one.
#[must_use]
pub fn device_to_api(device: opensecond_core::DeviceId) -> api::ids::DeviceId {
    api::ids::DeviceId::from(i64::from(device))
}

/// The contract's task id for a domain one.
#[must_use]
pub fn task_to_api(task: opensecond_core::task::TaskId) -> api::ids::TaskId {
    api::ids::TaskId::new(task.get())
}

/// The contract's project id for a domain one.
#[must_use]
pub fn project_to_api(project: opensecond_core::task::ProjectId) -> api::ids::ProjectId {
    api::ids::ProjectId::new(project.get())
}

/// The domain's task id for a contract one.
#[must_use]
pub fn task_from_api(task: api::ids::TaskId) -> opensecond_core::task::TaskId {
    opensecond_core::task::TaskId::new(task.get())
}

/// An instant as the contract writes it: `2026-11-24T21:57:53.410Z`.
#[must_use]
pub fn timestamp_to_api(instant: Timestamp) -> api::time::Timestamp {
    api::time::Timestamp::new(instant.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;

    use super::*;

    #[test]
    fn instants_are_written_like_to_iso_string() {
        let instant =
            Timestamp::from_second(1_795_643_873).unwrap() + SignedDuration::from_millis(41);
        assert_eq!(
            timestamp_to_api(instant).as_str(),
            "2026-11-25T21:57:53.041Z"
        );
        let whole = Timestamp::from_second(1_795_643_873).unwrap();
        assert_eq!(timestamp_to_api(whole).as_str(), "2026-11-25T21:57:53.000Z");
    }

    #[test]
    fn ids_keep_their_number() {
        let room = opensecond_core::RoomId::new(4);
        assert_eq!(room_from_api(room_to_api(room)), room);
        let message = opensecond_core::MessageId::new(9);
        assert_eq!(message_from_api(message_to_api(message)), message);
        assert_eq!(device_to_api(opensecond_core::DeviceId::new(3)).get(), 3);
    }
}
