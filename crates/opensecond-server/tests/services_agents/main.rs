//! Agent, approval, guard, worker, and coding-app service integration tests: split into their
//! own binary (`services_agents`) from `tests/services` while sharing the test harness so every
//! integration test binary stays comfortably below the macOS linker's `__eh_frame` limit.

#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/agent_desk.rs"]
mod agent_desk;
mod agent_guard;
mod agent_session;
mod agent_tools;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/approvals_common.rs"]
mod approvals_common;
mod chat_ok;
mod coding_app;
#[expect(
    dead_code,
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/common.rs"]
mod common;
mod compute_cutover;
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
mod guard_common;
mod runner_tools;
mod unified_dispatch_and_posting;
