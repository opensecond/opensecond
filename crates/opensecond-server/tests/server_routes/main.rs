//! The server's route and `OpenAPI` integration tests (routes shard): calls/voice,
//! calendar/health/Mac, runners/workers/jobs, room routes, and memory routes, sharing
//! `tests/server`'s harness so every integration test binary stays well below the macOS linker's
//! 16 MB `__eh_frame` compact-unwind limit.

#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
#[path = "../server/common.rs"]
mod common;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
#[path = "../server/fake_browser.rs"]
mod fake_browser;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
#[path = "../server/fake_cli.rs"]
mod fake_cli;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
#[path = "../server/fake_coding_app.rs"]
mod fake_coding_app;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
#[path = "../server/fake_family.rs"]
mod fake_family;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
#[path = "../server/fake_mac.rs"]
mod fake_mac;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
#[path = "../server/fake_model.rs"]
mod fake_model;
#[path = "../server/fake_personal.rs"]
mod fake_personal;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
#[path = "../server/fake_push.rs"]
mod fake_push;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
#[path = "../server/fake_runner.rs"]
mod fake_runner;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
#[path = "../server/fake_workers.rs"]
mod fake_workers;
#[path = "../server/openapi_common.rs"]
mod openapi_common;
#[path = "../server/worker_common.rs"]
mod worker_common;

mod calendar_routes;
mod calls_routes;
mod compute;
mod follow_wakes;
mod health_data_routes;
mod jobs;
mod mac_routes;
mod memory;
mod memory_trust;
mod openapi;
mod pools;
mod providers;
mod room_notifications;
mod room_target_and_trace;
mod runner_links;
mod runner_pairing;
mod runner_plans;
mod runners;
mod scopes;
mod session_tasks;
mod voice_routes;
mod worker_sessions;
mod workers;
