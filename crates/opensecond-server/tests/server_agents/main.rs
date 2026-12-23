//! Agent, approval, provider, browser/Chrome, WhatsApp, Gmail, and ultra-gate route and `OpenAPI`
//! integration tests (`server_agents`), split from `tests/server_routes` and sharing `tests/server`'s
//! harness so every integration test binary stays well below the macOS linker's 16 MB `__eh_frame`
//! compact-unwind limit.

#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/agent_desk.rs"]
mod agent_desk;
#[path = "../server/approvals_common.rs"]
mod approvals_common;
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
#[path = "../server/fake_runner.rs"]
mod fake_runner;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/fake_workers.rs"]
mod fake_workers;
#[expect(
    dead_code,
    reason = "shared harness across server, server_tasks, server_routes, and server_agents"
)]
#[path = "../server/messaging_fakes.rs"]
mod messaging_fakes;
#[path = "../server/openapi_common.rs"]
mod openapi_common;
#[path = "../server/worker_common.rs"]
mod worker_common;

mod acp_engine;
mod agent_inbound;
mod agent_permissions;
mod agent_provider;
mod agents_routes;
mod approvals;
mod browser;
mod chrome;
mod gmail;
mod openai_bridge;
mod openapi;
mod ultra;
mod waitlist;
mod whatsapp;
mod worker_browser_mac;
