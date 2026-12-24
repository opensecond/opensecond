//! Messaging, push, memory, voice-note, Slack, and wake-tool service integration tests: split
//! into their own binary (`services_channels`) from `tests/services` while sharing the test
//! harness so every integration test binary stays comfortably below the macOS linker's `__eh_frame`
//! limit.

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
#[path = "../server/fake_push.rs"]
mod fake_push;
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
    reason = "shared harness across server and services test binaries"
)]
#[path = "../server/messaging_fakes.rs"]
mod messaging_fakes;

mod awareness;
mod channel_lead_event_wake;
mod findings;
mod imported_rows;
mod intake_routing;
mod link_command;
mod memory_runtime;
mod memory_settings;
mod messaging_guard;
mod morning_brief;
mod news_wakes;
mod push_fcm;
mod push_looking;
mod slack;
mod slack_live;
mod voice_notes;
mod wake_tools;
