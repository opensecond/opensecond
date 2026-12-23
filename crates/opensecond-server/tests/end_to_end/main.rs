//! End-to-end `opensecond-client` integration tests against a real loopback server socket: split
//! into their own binary (`end_to_end`) so `tests/services` avoids linking the full client HTTP,
//! TLS, and relay stack under the macOS linker's `__eh_frame` limit.

#[expect(
    dead_code,
    reason = "shared harness across server, services, and end_to_end test binaries"
)]
#[path = "../server/common.rs"]
mod common;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and end_to_end test binaries"
)]
#[path = "../server/fake_browser.rs"]
mod fake_browser;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and end_to_end test binaries"
)]
#[path = "../server/fake_coding_app.rs"]
mod fake_coding_app;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and end_to_end test binaries"
)]
#[path = "../server/fake_family.rs"]
mod fake_family;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and end_to_end test binaries"
)]
#[path = "../server/fake_mac.rs"]
mod fake_mac;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and end_to_end test binaries"
)]
#[path = "../server/fake_model.rs"]
mod fake_model;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and end_to_end test binaries"
)]
#[path = "../server/fake_personal.rs"]
mod fake_personal;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and end_to_end test binaries"
)]
#[path = "../server/fake_runner.rs"]
mod fake_runner;
#[expect(
    dead_code,
    reason = "shared harness across server, services, and end_to_end test binaries"
)]
#[path = "../server/fake_workers.rs"]
mod fake_workers;

mod client_e2e;
