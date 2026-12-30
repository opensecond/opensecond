//! Layer 2 chat, messaging, scope, node, coding-thread, and agent-wire services for
//! `opensecond-server`.
//!
//! Depends only on [`opensecond_server_foundation`], [`opensecond_server_infra`], and platform
//! crates (`opensecond-api`, `opensecond-core`, `opensecond-db`):
//! - [`agent_scope`]: task ownership resolution and agent filesystem root containment;
//! - [`agent_wire`]: conversions between `opensecond_api::agents` and core agent/approval types;
//! - [`chat`]: room message and pinned-message projections for chat history and live state;
//! - [`message_blocks`]: structured message block persistence and decision-card hydration;
//! - [`nodes`]: node cards, sideways links, permissioned reads, context assembly, and roll-ups;
//! - [`refs`]: answer link chips extraction, storage, and hydration;
//! - [`room_context`]: per-room context window usage tracking and live SSE events;
//! - [`room_notifications`]: per-room notification preference service and live SSE events;
//! - [`scopes`]: scope snapshots, effective rosters, and audience containment;
//! - [`suggested_replies`]: one-tap reply chip persistence and hydration;
//! - [`threads`]: coding-thread registry, follows, polling, and handoff messaging.

pub mod agent_scope;
pub mod agent_wire;
pub mod chat;
pub mod message_blocks;
pub mod nodes;
pub mod refs;
pub mod room_context;
pub mod room_notifications;
pub mod scopes;
pub mod suggested_replies;
pub mod threads;
