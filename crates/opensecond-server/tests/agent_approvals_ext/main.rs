//! Extended server integration tests for multi-approver policies, multi-target approval
//! delivery/decision synchronization, and server-verified per-agent trusted requesters.
//!
//! Split into its own binary so neither `tests/server` nor this binary exceeds macOS's
//! `__eh_frame` compact-unwind limit.

#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/agent_desk.rs"]
mod agent_desk;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/approvals_common.rs"]
mod approvals_common;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/common.rs"]
mod common;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/fake_browser.rs"]
mod fake_browser;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/fake_cli.rs"]
mod fake_cli;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/fake_coding_app.rs"]
mod fake_coding_app;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/fake_family.rs"]
mod fake_family;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/fake_mac.rs"]
mod fake_mac;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/fake_model.rs"]
mod fake_model;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/fake_personal.rs"]
mod fake_personal;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/fake_runner.rs"]
mod fake_runner;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/fake_workers.rs"]
mod fake_workers;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and ext test binaries"
)]
#[path = "../server/worker_common.rs"]
mod worker_common;

mod multi_approver;
mod verified_requesters;
