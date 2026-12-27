//! Unified session lifecycle and keepalive policy across server and runner engines.
//!
//! Pure, zero-I/O rules modeling a working-set LRU with a pinned primary lane:
//! - [`SERVER_IDLE_TIMEOUT`] and [`RUNNER_IDLE_TIMEOUT`] keep active sessions warm for 30 minutes
//!   without cold starts.
//! - [`is_pinned_lane`] pins the owner's Main direct DM lane (`RoomId::MAIN` + `AgentId::MAIN`)
//!   warm across every engine (Claude CLI and ACP), preventing both idle eviction and LRU
//!   capacity eviction.
//! - [`should_evict_idle`] decides whether an idle lane should be closed given its elapsed idle
//!   duration and configured timeout.

use std::time::Duration;

use jiff::SignedDuration;

use crate::execution::ExecutionLaneKey;
use crate::ids::RoomId;

/// Default idle timeout before server-hosted sessions (Claude CLI, ACP) are closed.
pub const SERVER_IDLE_TIMEOUT: Duration = Duration::from_mins(30);

/// Default idle timeout before runner-hosted sessions are closed when no explicit per-instance
/// override is configured.
pub const RUNNER_IDLE_TIMEOUT: Duration = Duration::from_mins(30);

/// Whether `lane` is pinned warm and exempt from both idle eviction and capacity LRU eviction.
///
/// Main's direct DM lane (`RoomId::MAIN` with [`AgentId::MAIN`](crate::agents::AgentId::MAIN))
/// stays pinned warm across all engines so the owner's primary conversation avoids cold starts.
#[must_use]
pub fn is_pinned_lane(lane: &ExecutionLaneKey) -> bool {
    matches!(
        lane,
        ExecutionLaneKey::DirectDm { room_id, agent_id }
            if *room_id == RoomId::MAIN && agent_id.is_main()
    )
}

/// Whether `lane`, sitting idle for `idle_for`, should be evicted under `timeout`.
///
/// Pinned lanes (see [`is_pinned_lane`]) are never evicted. Non-pinned lanes are evicted once
/// `idle_for >= timeout`.
#[must_use]
pub fn should_evict_idle(
    lane: &ExecutionLaneKey,
    idle_for: SignedDuration,
    timeout: Duration,
) -> bool {
    if is_pinned_lane(lane) {
        return false;
    }
    SignedDuration::try_from(timeout).is_ok_and(|limit| idle_for >= limit)
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;
    use crate::agents::AgentId;
    use crate::ids::SpaceId;

    fn main_dm_lane() -> ExecutionLaneKey {
        ExecutionLaneKey::DirectDm {
            room_id: RoomId::MAIN,
            agent_id: AgentId::MAIN,
        }
    }

    #[test]
    fn server_and_runner_idle_timeouts_are_unified_at_30_minutes() {
        assert_eq!(SERVER_IDLE_TIMEOUT, Duration::from_mins(30));
        assert_eq!(RUNNER_IDLE_TIMEOUT, Duration::from_mins(30));
    }

    #[test]
    fn pinned_main_direct_dm_lane_is_never_evicted() {
        let main = main_dm_lane();
        assert!(is_pinned_lane(&main));
        assert!(!should_evict_idle(
            &main,
            SignedDuration::from_hours(24),
            SERVER_IDLE_TIMEOUT
        ));
        assert!(!should_evict_idle(
            &main,
            SignedDuration::ZERO,
            Duration::ZERO
        ));
    }

    #[test]
    fn non_main_direct_channel_shared_and_thread_lanes_are_not_pinned() {
        let helper = AgentId::parse("helper").expect("valid agent id");
        let lanes = [
            ExecutionLaneKey::DirectDm {
                room_id: RoomId::new(2),
                agent_id: AgentId::MAIN,
            },
            ExecutionLaneKey::DirectDm {
                room_id: RoomId::MAIN,
                agent_id: helper.clone(),
            },
            ExecutionLaneKey::BackgroundEvents {
                room_id: RoomId::MAIN,
                agent_id: AgentId::MAIN,
            },
            ExecutionLaneKey::BackgroundEvents {
                room_id: RoomId::new(2),
                agent_id: helper.clone(),
            },
            ExecutionLaneKey::Channel {
                scope_id: RoomId::MAIN,
                agent_id: AgentId::MAIN,
            },
            ExecutionLaneKey::Channel {
                scope_id: RoomId::new(4),
                agent_id: helper.clone(),
            },
            ExecutionLaneKey::SharedSpaceAgent {
                space_id: SpaceId::PERSONAL,
                agent_id: AgentId::MAIN,
            },
            ExecutionLaneKey::ThreadWork {
                thread_id: RoomId::MAIN,
                agent_id: AgentId::MAIN,
            },
            ExecutionLaneKey::ThreadWork {
                thread_id: RoomId::new(9),
                agent_id: helper,
            },
        ];

        for lane in &lanes {
            assert!(!is_pinned_lane(lane), "lane {lane} should not be pinned");
            assert!(
                should_evict_idle(lane, SignedDuration::from_mins(30), SERVER_IDLE_TIMEOUT),
                "lane {lane} should evict at timeout"
            );
        }
    }

    #[test]
    fn idle_eviction_respects_boundary_timestamps() {
        let lane = ExecutionLaneKey::DirectDm {
            room_id: RoomId::new(7),
            agent_id: AgentId::MAIN,
        };
        let used_at = Timestamp::from_second(1_800_000_000).expect("valid timestamp");

        // Clock skew backward (negative idle duration).
        let earlier = used_at - SignedDuration::from_secs(5);
        assert!(!should_evict_idle(
            &lane,
            earlier.duration_since(used_at),
            SERVER_IDLE_TIMEOUT
        ));

        // 1 nanosecond before timeout: keep.
        let just_before = used_at + SignedDuration::from_mins(30) - SignedDuration::from_nanos(1);
        assert!(!should_evict_idle(
            &lane,
            just_before.duration_since(used_at),
            SERVER_IDLE_TIMEOUT
        ));

        // Exactly at timeout: evict.
        let at_limit = used_at + SignedDuration::from_mins(30);
        assert!(should_evict_idle(
            &lane,
            at_limit.duration_since(used_at),
            SERVER_IDLE_TIMEOUT
        ));

        // Past timeout: evict.
        let past_limit = used_at + SignedDuration::from_mins(31);
        assert!(should_evict_idle(
            &lane,
            past_limit.duration_since(used_at),
            SERVER_IDLE_TIMEOUT
        ));

        // Overflowing Duration::MAX cannot convert to SignedDuration and never evicts.
        assert!(!should_evict_idle(
            &lane,
            SignedDuration::from_hours(1000),
            Duration::MAX
        ));
    }
}
