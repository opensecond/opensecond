//! The stores against a real SQLite database: each test gets a fresh, migrated file.
//!
//! One test binary with a module per store, so the helpers in `common` are shared without
//! being compiled (and warned about) once per file.

mod agents;
mod approvals;
mod builds;
mod calls;
mod common;
mod compute;
mod connections;
mod dark;
mod files;
#[cfg(feature = "legacy-import")]
mod import;
mod lab;
mod live_activities;
mod memory;
mod message_blocks;
mod message_proposals;
mod message_suggested_replies;
mod message_traces;
mod messaging;
mod paired_runners;
mod pairing;
mod phase4_migration;
mod pinned_messages;
mod plugins;
mod pools;
mod prefix_ledger;
mod push;
mod queued_messages;
mod release_builds;
mod room_context;
mod room_links_cards;
mod room_notifications;
mod room_tree;
mod rooms;
mod scopes;
mod secret_links;
mod sessions;
mod settings;
mod spaces;
mod task_plans;
mod task_rounds;
mod task_spaces;
mod task_views;
mod tasks;
mod threads;
mod token_leases;
mod work_items;
mod workers;
