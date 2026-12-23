//! Task, settings, kickoff, live SSE, plan, and room-tool integration tests: split into their
//! own binary (`services_tasks`) from `tests/services` and `tests/server` while sharing the test
//! harness so every integration test binary stays comfortably below the macOS linker's
//! `__eh_frame` limit.

#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/common.rs"]
mod common;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/fake_browser.rs"]
mod fake_browser;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/fake_cli.rs"]
mod fake_cli;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/fake_coding_app.rs"]
mod fake_coding_app;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/fake_family.rs"]
mod fake_family;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/fake_mac.rs"]
mod fake_mac;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/fake_model.rs"]
mod fake_model;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/fake_personal.rs"]
mod fake_personal;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/fake_push.rs"]
mod fake_push;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/fake_runner.rs"]
mod fake_runner;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and services_tasks test binaries"
)]
#[path = "../server/fake_workers.rs"]
mod fake_workers;

mod room_tools;
mod settings_agent;
mod settings_stop_task;
mod settings_tasks;
mod settings_workers;
mod task_kickoff;
mod task_live_sse;
mod task_plans;
mod task_tools;
