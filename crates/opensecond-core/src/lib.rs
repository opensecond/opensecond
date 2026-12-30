//! The OpenSecond server's domain rules, with no I/O: sessions and tokens, pairing codes, rooms and
//! messages, the chat's files, the runtime's lag, response tags, tasks with their projects,
//! areas and plan, and agents with their approvals. Time and randomness come in
//! through [`Clock`] and [`RandomSource`], so every rule can be tested at any instant with any
//! bytes.
//!
//! The database (`opensecond-db`) stores these types and the server (`opensecond-server`) applies these
//! rules to requests.

pub mod account;
pub mod agent_message;
pub mod agents;
pub mod approvals;
pub mod briefs;
pub mod browser;
pub mod builds;
pub mod calendar;
pub mod calls;
pub mod chrome;
pub mod chrome_profiles;
mod clock;
pub mod cloud_vm;
pub mod compute;
pub mod dark;
pub mod delegation;
mod device;
pub mod durable;
mod etag;
pub mod event;
pub mod execution;
pub mod execution_gate;
pub mod failover;
pub mod fleet;
pub mod group_info;
pub mod guard;
pub mod health_data;
pub mod http_encoding;
mod ids;
pub mod issues;
pub mod lag;
pub mod live_activity;
pub mod live_delivery;
pub mod live_screen;
pub mod log;
pub mod machine;
pub mod memory;
pub mod message;
pub mod messaging;
pub mod needs_you;
pub mod ops_report;
pub mod pairing;
pub mod plan;
pub mod private_network;
pub mod providers;
pub mod push;
pub mod quiet;
mod random;
pub mod rebac;
pub mod refs;
pub mod room;
pub mod room_context;
pub mod room_notifications;
pub mod room_post;
pub mod room_target;
pub mod runner;
pub mod schedule;
pub mod scope;
mod secret;
pub mod secret_link;
pub mod session;
pub mod session_lifecycle;
pub mod space;
pub mod supervise;
pub mod sync;
pub mod task;
pub mod theme;
pub mod thread;
pub mod thread_phase;
pub mod thumbhash;
mod token;
pub mod trace;
pub mod transcripts;
pub mod tree;
pub mod ultra;
pub mod upload;
pub mod vault;
pub mod wake;
mod wire;
pub mod work_item;
pub mod workspace_transfer;

pub use clock::{Clock, ManualClock, SystemClock};
pub use device::{DeviceDetails, is_mobile_platform, normalize_platform};
pub use etag::ETag;
pub use ids::{
    ApprovalId, DeviceId, EventId, FileId, LogLineId, MessageId, PairingCodeId, QueuedId, RoomId,
    SecretLinkId, SpaceId,
};
pub use random::{OsRandom, RandomError, RandomSource};
pub use secret::SecretHash;
pub use token::Token;
pub use wire::UnknownWord;
