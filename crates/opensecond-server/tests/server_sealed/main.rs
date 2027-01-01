//! Sealed-session route and `OpenAPI` integration tests (third shard): split into their own
//! binary (`server_sealed`) sharing `tests/server`'s harness so `tests/server` stays decoupled from
//! `opensecond_sealed`/`tokio_tungstenite` unwind tables under the macOS linker's 16 MB `__eh_frame`
//! limit.

#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and server_sealed test binaries"
)]
#[path = "../server/common.rs"]
mod common;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and server_sealed test binaries"
)]
#[path = "../server/fake_browser.rs"]
mod fake_browser;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and server_sealed test binaries"
)]
#[path = "../server/fake_coding_app.rs"]
mod fake_coding_app;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and server_sealed test binaries"
)]
#[path = "../server/fake_family.rs"]
mod fake_family;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and server_sealed test binaries"
)]
#[path = "../server/fake_mac.rs"]
mod fake_mac;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and server_sealed test binaries"
)]
#[path = "../server/fake_model.rs"]
mod fake_model;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and server_sealed test binaries"
)]
#[path = "../server/fake_personal.rs"]
mod fake_personal;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and server_sealed test binaries"
)]
#[path = "../server/fake_runner.rs"]
mod fake_runner;
#[path = "../server/openapi_common.rs"]
mod openapi_common;

mod join;
mod openapi;
mod sealed;
