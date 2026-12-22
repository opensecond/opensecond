//! Task, thread, node-card, pin, and dark-mode route and `OpenAPI` integration tests
//! (`server_tasks`), split from `tests/server` and sharing its harness so every integration test
//! binary stays well below the macOS linker's 16 MB `__eh_frame` compact-unwind limit.

#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/common.rs"]
mod common;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_browser.rs"]
mod fake_browser;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_cli.rs"]
mod fake_cli;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_coding_app.rs"]
mod fake_coding_app;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_family.rs"]
mod fake_family;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_mac.rs"]
mod fake_mac;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_model.rs"]
mod fake_model;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_personal.rs"]
mod fake_personal;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_push.rs"]
mod fake_push;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_runner.rs"]
mod fake_runner;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_workers.rs"]
mod fake_workers;
#[path = "../server/openapi_common.rs"]
mod openapi_common;

mod canonical_threads;
mod dark;
mod goals;
mod message_queue;
mod nodes_openapi;
mod openapi;
mod phase4_migration;
mod pins;
mod proposals;
mod room_context;
mod suggested_replies;
mod task_rename;
mod task_states;
mod task_threads_openapi;
mod task_views;
mod tasks;
mod threads;
