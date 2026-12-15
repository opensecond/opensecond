//! Server integration tests for ADR 0038 Phase 3 (node cards, sideways links, permissioned
//! cross-node reads, budgeted context assembly, and thread roll-ups / link wakes).
//!
//! Split into its own binary so neither `tests/server` nor this binary exceeds macOS's
//! `__eh_frame` compact-unwind limit.
#![expect(
    clippy::unwrap_used,
    reason = "integration tests unwrap setup and assertions explicitly"
)]

#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/common.rs"]
mod common;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/fake_browser.rs"]
mod fake_browser;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/fake_cli.rs"]
mod fake_cli;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/fake_coding_app.rs"]
mod fake_coding_app;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/fake_family.rs"]
mod fake_family;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/fake_mac.rs"]
mod fake_mac;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/fake_model.rs"]
mod fake_model;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/fake_personal.rs"]
mod fake_personal;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/fake_push.rs"]
mod fake_push;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/fake_runner.rs"]
mod fake_runner;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/fake_workers.rs"]
mod fake_workers;
#[expect(
    dead_code,
    reason = "shared harness across server, services, task_threads, and node_graph binaries"
)]
#[path = "../server/worker_common.rs"]
mod worker_common;

mod cards_and_links;
mod containment;
mod context_budget;
mod mcp_tools;
mod rollups;
mod support;
