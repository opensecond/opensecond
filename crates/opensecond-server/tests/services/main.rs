//! Core runtime, session, pairing, transfer, and turn-lifecycle service integration tests:
//! split from `tests/server` (alongside `tests/services_agents`, `tests/services_channels`, and
//! `tests/services_tasks`) while sharing the test harness so every test binary stays comfortably
//! below the macOS linker's `__eh_frame` limit.

#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/common.rs"]
mod common;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/fake_browser.rs"]
mod fake_browser;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/fake_cli.rs"]
mod fake_cli;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/fake_coding_app.rs"]
mod fake_coding_app;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/fake_family.rs"]
mod fake_family;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/fake_mac.rs"]
mod fake_mac;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/fake_model.rs"]
mod fake_model;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/fake_personal.rs"]
mod fake_personal;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/fake_runner.rs"]
mod fake_runner;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/fake_workers.rs"]
mod fake_workers;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/worker_common.rs"]
mod worker_common;

mod claude_session;
mod contract;
mod failover;
mod hands;
mod http;
mod pairing;
mod refs;
mod restart_turns;
mod same_task;
mod serve;
mod sessions;
mod stale_runs;
mod static_prefix;
mod transfer;
mod waits_to_think;
mod wire_paths;
