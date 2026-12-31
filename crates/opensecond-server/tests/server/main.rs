//! The server's route and `OpenAPI` integration tests (first shard): the app built in-process
//! over a real SQLite database, driven through its router or a real socket on `127.0.0.1:0`.
//! Every answer a route test gets is checked against the `OpenAPI` document (its status listed,
//! its body the listed schema).
//!
//! Additional route and `OpenAPI` integration tests live in `tests/server_tasks`,
//! `tests/server_routes`, `tests/server_agents`, and `tests/server_sealed`, and non-route service,
//! plugin, worker, session, guard, and tool integration tests live in `tests/services`,
//! `tests/services_agents`, `tests/services_channels`, `tests/services_tasks`, `tests/serve_cli`,
//! `tests/plugins`, `tests/plugin_focus`, `tests/plugin_briefings`, `tests/plugin_memory`,
//! `tests/plugin_verticals`, `tests/plugin_perceive`, `tests/node_graph`,
//! `tests/agent_approvals_ext`, `tests/end_to_end`, and `tests/task_threads` (sharing this
//! harness) so no test binary exceeds the macOS linker's 16 MB `__eh_frame` compact-unwind table
//! limit.

mod auth_routes;
mod backup_route;
mod builtin_ai_route;
mod chrome_discovered;
mod cloud_vm;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod common;
mod connections;
mod connections_apps;
mod connections_dependencies;
mod connections_ecosystem;
mod connections_gdrive;
mod connections_imap;
mod connections_mcp;
mod connections_routing;
mod ember_name_route;
mod engine_setup_route;
mod events_route;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod fake_browser;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod fake_cli;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod fake_coding_app;
mod fake_family;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod fake_mac;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod fake_model;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod fake_personal;
mod fake_push;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod fake_runner;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod fake_workers;
mod family;
mod health_routes;
mod history_route;
mod intake_privacy_route;
mod issues_route;
mod lab_route;
mod live_activity;
mod live_route;
mod live_screen;
mod machine_link;
mod mcp;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod messaging_fakes;
mod needs_you_digest;
mod openapi;
mod openapi_common;
mod ops_report;
mod phase3a_routes;
mod phase5a_routes;
mod plugins;
mod probe;
mod provisioning;
mod push_apns;
mod secret_links;
mod settings;
mod settings_build;
mod settings_pages;
mod setup_route;
mod state_etag_versioner;
mod state_route;
mod sync;
mod talk_routes;
mod theme_route;
mod turns;
mod upload_routes;
#[expect(
    dead_code,
    reason = "shared harness across server, server_routes, and services test binaries"
)]
mod workspace_transfer;
