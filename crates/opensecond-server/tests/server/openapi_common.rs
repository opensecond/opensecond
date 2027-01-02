//! Shared `OpenAPI` status-coverage harness for the `server` and `server_routes` integration test
//! binaries.
#![expect(
    clippy::unwrap_used,
    reason = "test helper for OpenAPI status coverage"
)]

use std::collections::BTreeSet;

use opensecond_api::paths;

use crate::common::{document, statuses_got};

/// One documented response and the test that gets it.
pub(crate) struct Covered {
    pub(crate) method: &'static str,
    pub(crate) path: &'static str,
    pub(crate) status: u16,
    pub(crate) name: &'static str,
    pub(crate) test: fn(),
}

/// Every `(METHOD, path, status)` tuple listed by the generated `OpenAPI` document.
pub(crate) fn documented_statuses() -> BTreeSet<(String, String, u16)> {
    let document = document();
    let mut listed = BTreeSet::new();
    for (path, item) in document["paths"].as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            for status in operation["responses"].as_object().unwrap().keys() {
                listed.insert((
                    method.to_uppercase(),
                    path.clone(),
                    status.parse::<u16>().unwrap(),
                ));
            }
        }
    }
    listed
}

/// Paths assigned to the `server_tasks` `OpenAPI` integration test shard (Core bounded threads,
/// delegation, build provenance, scheduled items, node cards/links, pins, and dark mode).
const TASKS_SHARD_PATHS: &[&str] = &[
    "/api/dark",
    "/api/messages/{id}/pin",
    "/api/rooms/{id}/card",
    "/api/rooms/{id}/links",
    "/api/rooms/{id}/links/{link_id}",
    "/api/runner/sessions/r-{id}/track",
    opensecond_api::threads::ACTIVITY,
    paths::MESSAGE_BRANCH,
    paths::SCHEDULED,
    paths::THREADS,
    paths::THREAD,
    paths::THREAD_MESSAGES,
    paths::THREAD_SEND_NOW,
    paths::THREAD_REPLY,
    paths::BUILDS_PROVENANCE,
    "/api/threads/{id}/assign",
    "/api/threads/{id}/delegate",
    "/api/threads/{id}/delegations",
    "/api/threads/{id}/delegation/cancel",
];

/// Domain paths served by `opensecond-plugin-tasks` (tested inside the tasks plugin crate).
const PLUGIN_TASKS_PATHS: &[&str] = &[
    paths::ARTIFACT,
    paths::ARTIFACT_THUMB,
    paths::GOALS_COMPASS,
    paths::GOAL,
    paths::GOAL_LINKS,
    paths::GOAL_NUDGE_SNOOZE,
    paths::ROOM_PROPOSAL_DISMISS,
    paths::ROOM_PROPOSAL_START,
    paths::ROOM_STEER,
    paths::THREAD_WORK,
    paths::ISSUES_BOARD,
    paths::THREAD_WORK_STAGE,
    paths::THREAD_WORK_ACCEPT,
    paths::THREAD_WORK_CHECKS,
    paths::THREAD_WORK_CHECK,
    paths::THREAD_WORK_ASSIGNMENTS,
    paths::THREAD_WORK_ASSIGNMENT,
    paths::THREAD_WORK_RELATIONS,
    paths::THREAD_WORK_RELATION,
    paths::THREAD_WORK_REVERT_BEFORE_SHIP,
    paths::THREAD_WORK_LINK_PR,
    paths::TASK,
    paths::TASKS,
    paths::TASKS_PARSE,
    paths::TASKS_QUERY,
    paths::TASK_MESSAGE,
    paths::TASK_VIEW,
    paths::TASK_VIEWS,
];

/// Paths assigned to the `server_agents` `OpenAPI` integration test shard (agents, approvals,
/// providers, browser/Chrome, WhatsApp, Gmail, and ultra gate).
const AGENTS_SHARD_PATHS: &[&str] = &[
    paths::WAITLISTS,
    paths::WAITLIST,
    paths::AGENT_INBOUND,
    paths::AGENT_NOTES,
    paths::AGENT_SLACK_ACTIONS,
    paths::AGENT_PERMISSIONS,
    paths::AGENT_PROVIDER,
    paths::AGENT_PROVIDER_TEST,
    paths::AGENT_PROVIDER_CLAUDE,
    "/api/agents",
    "/api/agents/{id}",
    "/api/agents/{id}/dm",
    "/api/agents/{id}/channels",
    "/api/agents/{id}/tools",
    "/api/agents/{id}/accounts",
    "/api/agents/{id}/policies",
    "/api/agents/{id}/exemptions",
    paths::AGENT_INFO,
    paths::AGENT_GROUPS,
    paths::AGENT_SUPERVISION,
    paths::AGENT_SUPERVISION_ACTION,
    "/api/approvers",
    "/api/approvers/{id}",
    "/api/trusted-requesters",
    "/api/approvals",
    "/api/approvals/{id}",
    "/api/approvals/{id}/decision",
    "/api/approvals/{id}/withdraw",
    "/api/approvals/{id}/use",
    "/api/approvals/slack",
    "/api/approvals/{id}/webhook",
    "/approve/{token}",
    paths::BROWSER_SESSION,
    paths::BROWSER_FRAME,
    paths::BROWSER_INPUT,
    paths::BROWSER_UPLOAD,
    paths::CHROME,
    paths::CHROME_WS,
    paths::CHROME_PAIR,
    paths::CHROME_PAIR_STATUS,
    paths::CHROME_EXTENSION_ZIP,
    paths::CHROME_EXTENSION_ZIPS[1],
    "/api/whatsapp",
    "/api/whatsapp/in",
    "/wa/{token}",
    "/gmail/callback",
];

/// Paths assigned to the `server_routes` `OpenAPI` integration test shard.
const ROUTES_SHARD_PATHS: &[&str] = &[
    paths::CHANNELS,
    paths::ROOM,
    paths::ROOM_SCOPE,
    paths::ROOM_INFO,
    paths::ROOM_MEMBERS,
    paths::ROOM_MEMBER,
    paths::ROOM_MENTION_CANDIDATES,
    paths::ROOM_AGENTS,
    paths::ROOM_ROSTER,
    paths::ROOM_GUESTS,
    paths::ROOM_STAR,
    paths::ROOM_EXTERNAL,
    paths::EXTERNAL_CONNECTION,
    paths::CALLS_RECORD,
    paths::CALLS_IN,
    paths::CALLS_LIVE,
    paths::CALLS,
    paths::CALL_TRANSCRIPT,
    paths::CALL_LIVE,
    paths::VOICE_SESSION,
    paths::VOICE_ASK,
    paths::VOICE_DONE,
    paths::TRANSCRIBE,
    paths::CALENDAR,
    paths::HEALTH_DAYS,
    paths::SCREENTIME,
    paths::MAC,
    paths::MAC_LOCK,
    paths::RUNNER_CONNECT,
    paths::RUNNER_CODES,
    paths::RUNNER_PAIR,
    paths::RUNNERS,
    "/api/runners/{name}",
    paths::PROVIDERS,
    paths::PROVIDER,
    paths::PROVIDER_PREFERENCES,
    paths::POOLS,
    paths::POOL,
    paths::POOL_FAILOVER_HISTORY,
    paths::ACP_REGISTRY,
    paths::PROVIDER_REGISTRY_INSTALL,
    paths::PROVIDER_REGISTRY_UPDATE,
    paths::MCP_RUNNER,
    "/api/runner/events",
    "/api/runner/machine",
    "/api/runner/mcp",
    "/api/machines",
    "/api/runner/sessions",
    "/api/runner/folders",
    "/api/runner/branches",
    "/api/runner/sessions/r-{id}/transcript",
    "/api/runner/sessions/r-{id}/live",
    "/api/runner/sessions/r-{id}/send",
    "/api/runner/sessions/r-{id}/stop",
    "/api/runner/sessions/r-{id}/interrupt",
    "/api/runner/sessions/r-{id}/settings",
    "/api/runner/sessions/r-{id}/task",
    "/api/usage/check",
    "/api/runner/sessions/w-{id}/transcript",
    "/api/runner/sessions/w-{id}/live",
    "/api/runner/sessions/w-{id}/send",
    "/api/runner/sessions/w-{id}/stop",
    "/api/runner/sessions/w-{id}/interrupt",
    "/api/jobs",
    "/api/jobs/stop",
    paths::FACTS,
    paths::NOTES,
    paths::FACT_FORGET,
    paths::MEMORY_EXPORT,
    paths::ROOM_TARGET,
    paths::MESSAGE_TRACE,
    paths::MCP_HUT,
    paths::ROOM_NOTIFICATIONS,
    paths::ROOM_PICKER,
    paths::ROOM_SESSION_RESET,
    paths::COMPUTE_POLICIES,
    paths::COMPUTE_POLICY,
    paths::SPACE_COMPUTE,
    paths::AGENT_BRAIN,
    paths::COMPUTE_PREVIEW,
];

/// Which `OpenAPI` integration test binary owns a given route path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenApiShard {
    Server,
    Tasks,
    Routes,
    Agents,
    Sealed,
    PluginBriefings,
    PluginFocus,
    PluginMemory,
    PluginHealth,
    PluginDark,
    PluginPerceive,
    PluginJisr,
    PluginBeliefs,
    PluginWake,
    PluginCompact,
    PluginTasks,
    PluginAgents,
    PluginOnboarding,
    PluginExternal,
    PluginRuntime,
}

/// Maps a documented `OpenAPI` path to the test binary that covers its statuses.
pub(crate) fn shard_for_path(path: &str) -> OpenApiShard {
    if matches!(
        path,
        opensecond_api::sealed::PAIR_START
            | opensecond_api::sealed::PAIR_FINISH
            | opensecond_api::sealed::PAIR_ACCOUNT
    ) {
        OpenApiShard::Sealed
    } else if path.starts_with("/api/plugins/briefings/") {
        OpenApiShard::PluginBriefings
    } else if path.starts_with("/api/plugins/focus/") {
        OpenApiShard::PluginFocus
    } else if path.starts_with("/api/plugins/memory/") {
        OpenApiShard::PluginMemory
    } else if path.starts_with("/api/plugins/health/") {
        OpenApiShard::PluginHealth
    } else if path.starts_with("/api/plugins/dark/") {
        OpenApiShard::PluginDark
    } else if path.starts_with("/api/plugins/perceive/") {
        OpenApiShard::PluginPerceive
    } else if path.starts_with("/api/plugins/jisr/") {
        OpenApiShard::PluginJisr
    } else if path.starts_with("/api/plugins/beliefs/") {
        OpenApiShard::PluginBeliefs
    } else if path.starts_with("/api/plugins/wake/") {
        OpenApiShard::PluginWake
    } else if path.starts_with("/api/plugins/compact/") {
        OpenApiShard::PluginCompact
    } else if path.starts_with("/api/plugins/tasks/") || PLUGIN_TASKS_PATHS.contains(&path) {
        OpenApiShard::PluginTasks
    } else if path.starts_with("/api/plugins/agents/") {
        OpenApiShard::PluginAgents
    } else if path == paths::ONBOARDING || path.starts_with("/api/onboarding/") {
        OpenApiShard::PluginOnboarding
    } else if path == paths::EXTERNAL_PLUGINS || path.starts_with("/api/plugins/external/") {
        OpenApiShard::PluginExternal
    } else if path == "/api/plugins/runtime" || path.starts_with("/api/plugins/runtime/") {
        OpenApiShard::PluginRuntime
    } else if AGENTS_SHARD_PATHS.contains(&path) {
        OpenApiShard::Agents
    } else if ROUTES_SHARD_PATHS.contains(&path) {
        OpenApiShard::Routes
    } else if TASKS_SHARD_PATHS.contains(&path) {
        OpenApiShard::Tasks
    } else {
        OpenApiShard::Server
    }
}

/// Checks that `rows` exactly covers every `(method, path, status)` in the `OpenAPI` document for
/// `shard`, runs each distinct test once, and asserts every status was observed through
/// `TestApp::send`.
pub(crate) fn assert_shard_covered(rows: &[Covered], shard: OpenApiShard) {
    let listed: BTreeSet<(String, String, u16)> = documented_statuses()
        .into_iter()
        .filter(|(_, path, _)| shard_for_path(path) == shard)
        .collect();

    let mut covered = BTreeSet::new();
    for row in rows {
        assert_eq!(
            shard_for_path(row.path),
            shard,
            "{} {} is assigned to the wrong OpenAPI test shard",
            row.method,
            row.path
        );
        covered.insert((row.method.to_owned(), row.path.to_owned(), row.status));
    }
    assert_eq!(covered, listed, "the table and the document disagree");

    run_each_once(rows);
    let got = statuses_got();
    for row in rows {
        assert!(
            got.contains(&(row.method.to_owned(), row.path.to_owned(), row.status)),
            "{} does not get {} from {} {}",
            row.name,
            row.status,
            row.method,
            row.path
        );
    }
}

/// Runs each test the table names once, on as many threads as the machine has cores, and fails
/// naming every test that failed.
fn run_each_once(rows: &[Covered]) {
    let mut tests: Vec<(&'static str, fn())> = Vec::new();
    for row in rows {
        if !tests.iter().any(|(name, _)| *name == row.name) {
            tests.push((row.name, row.test));
        }
    }
    let queue = std::sync::Mutex::new(tests);
    let failed = std::sync::Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism()
        .map_or(4, std::num::NonZero::get)
        .min(4);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let Some((name, test)) = queue.lock().unwrap().pop() else {
                        break;
                    };
                    if std::panic::catch_unwind(test).is_err() {
                        failed.lock().unwrap().push(name);
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "these tests failed: {failed:?}");
}
