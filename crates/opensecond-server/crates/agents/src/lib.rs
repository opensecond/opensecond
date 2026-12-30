//! Layer 2 agent turn routing, runner transport, runner pairing, and Ember Lite client services
//! for `opensecond-server`.
//!
//! Depends only on [`opensecond_server_foundation`], [`opensecond_server_security`],
//! [`opensecond_server_chat`], and platform/runtime crates (`opensecond-agent-turn`,
//! `opensecond-api`, `opensecond-core`, `opensecond-db`, `opensecond-identity`) with zero plugin
//! or `opensecond-server-tasks` dependencies:
//! - [`agent_turns`]: multi-agent turn router and lane/slice prompt helpers;
//! - [`ember_lite`]: client for Ember Lite (OpenSecond's built-in hosted model);
//! - [`paired_runners`]: in-memory cache and store wrapper for runtime-paired runners;
//! - [`runner_api`]: HTTP and linked-runner transport traits, implementations, and error types;
//! - [`runner_install`]: server address selection and runner install/pair command builders;
//! - [`runner_links`]: outbound WebSocket connections held by dialing runners;
//! - [`runner_pairing`]: one-time runner pairing codes, redemption, listing, and revocation;
//! - [`runner_registry`]: composite [`runner_api::RunnerApi`] routing configured and paired
//!   runners.

pub mod agent_turns;
pub mod ember_lite;
pub mod paired_runners;
pub mod runner_api;
pub mod runner_install;
pub mod runner_links;
pub mod runner_pairing;
pub mod runner_registry;
