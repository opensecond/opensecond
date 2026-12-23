//! Unified failover pools (`/api/pools`), failover history (`/api/pools/failover-history`),
//! owner-synced provider preferences (`/api/providers/preferences`), unified room "start afresh",
//! Claude transcript relinking on failover, and removal of deprecated legacy model/account routes.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::SignedDuration;
use opensecond_api::agent_provider::{ClaudeCliState, ClaudeCliStatus};
use opensecond_api::ids::RoomId as ApiRoomId;
use opensecond_api::paths;
use opensecond_api::pools::{
    ContinuationOutcome, FailoverHistoryPage, PoolMemberWrite, PoolView, PoolWrite, PoolsPage,
};
use opensecond_api::providers::picker::{
    ModelKey, ModelSelection, PickerChange, PickerPage, ProviderPreferences,
};
use opensecond_api::providers::{ProviderDriver, ProvidersPage};
use opensecond_api::room_context::{ROOM_CONTEXT_EVENT, RoomContextEvent};
use opensecond_core::RoomId;
use opensecond_core::failover::LimitHit;
use opensecond_core::session::Session;
use opensecond_db::{Database, SettingKey};
use opensecond_server::app::{Dependencies, WorkerSetup};
use opensecond_server::config::AuthMode;
use opensecond_server::services::agent_provider::{ClaudeCliProbe, ClaudeProbeRequest};
use opensecond_server::services::claude::AgentAccount;
use opensecond_server::services::pools::SERVER_CLAUDE_POOL_ID;
use opensecond_server::services::room_context::ContextInput;
use opensecond_server::services::workers::WorkerRuntime;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::common::{Call, TestApp};
use crate::fake_cli::{FakeCli, agent, error_result, init, is_user, rejected, result};
use crate::worker_common::worker_config;

#[derive(Debug, Default)]
struct ReadyProbe;

impl ClaudeCliProbe for ReadyProbe {
    fn probe<'a>(
        &'a self,
        _request: &'a ClaudeProbeRequest,
    ) -> BoxFuture<'a, Option<ClaudeCliStatus>> {
        Box::pin(async {
            Some(ClaudeCliStatus {
                state: ClaudeCliState::Ready,
                binary_path: Some("/usr/local/bin/claude".to_owned()),
                version: Some("2.1.341".to_owned()),
                logged_in: true,
                auth_method: Some("claude.ai".to_owned()),
                subscription: Some("Claude Max".to_owned()),
                email: Some("owner@example.com".to_owned()),
                org_name: None,
                config_dir: None,
                detail: None,
            })
        })
    }
}

fn runner_instance(
    id: &str,
    driver: &str,
    device: &str,
    label: &str,
    family: &str,
    order: i64,
) -> Value {
    json!({
        "id": id,
        "driver": driver,
        "device": device,
        "label": label,
        "initials": "CA",
        "enabled": true,
        "order": order,
        "continuationFamily": family,
        "used5h": 15.0,
        "used7d": 25.0,
        "health": { "installed": true, "version": "2.1.341", "auth": "authenticated" },
        "source": "runner",
        "config": { "models": ["claude-opus-5-5", "claude-sonnet-5-5"] }
    })
}

async fn pool_test_app() -> TestApp {
    let mut config = worker_config();
    config.accounts = vec![
        AgentAccount {
            id: "personal".to_owned(),
            config_dir: None,
        },
        AgentAccount {
            id: "team".to_owned(),
            config_dir: Some(PathBuf::from("/srv/claude-team")),
        },
    ];
    let cli = FakeCli::new(|_, _| Vec::new());
    let app = TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| Dependencies {
        worker_setup: WorkerSetup {
            runtime: Some(WorkerRuntime {
                spawner: cli,
                config,
            }),
            ..WorkerSetup::default()
        },
        claude_probe: Arc::new(ReadyProbe),
        ..deps
    })
    .await;
    app.runners.on(&[
        ("laptop", "Laptop", "token-of-laptop"),
        ("offline", "Offline box", "token-of-offline"),
    ]);
    let claude_a = runner_instance("claude-a", "claude", "laptop", "Work Claude", "claude", 1);
    let claude_b = runner_instance("claude-b", "claude", "laptop", "Backup Claude", "claude", 2);
    let gemini = runner_instance("gemini-acp", "acp", "laptop", "Gemini ACP", "acp:gemini", 1);
    app.runners.answer(
        "laptop",
        "/providers",
        json!({ "instances": [claude_a.clone(), claude_b.clone(), gemini] }),
    );
    app.runners
        .answer("laptop", "/providers/claude-a", claude_a);
    app.runners
        .answer("laptop", "/providers/claude-b", claude_b);
    app.runners
        .refuse("offline", "/providers", "offline runner unreachable");
    app
}

struct SseStream {
    body: Body,
    buffer: String,
}

impl SseStream {
    async fn open(app: &TestApp, path: &str, session: &Session) -> Self {
        let response = app.send(Call::get(path).token(session).request()).await;
        assert_eq!(response.status(), 200);
        Self {
            body: response.into_body(),
            buffer: String::new(),
        }
    }

    async fn next_named(&mut self) -> (Option<String>, String) {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                let mut event_name = None;
                let mut data = Vec::new();
                for line in block.lines() {
                    if let Some(name) = line.strip_prefix("event: ") {
                        event_name = Some(name.trim().to_owned());
                    } else if let Some(d) = line.strip_prefix("data: ") {
                        data.push(d);
                    }
                }
                if data.is_empty() {
                    continue;
                }
                return (event_name, data.join("\n"));
            }
            let frame = tokio::time::timeout(Duration::from_secs(5), self.body.frame())
                .await
                .expect("SSE frame within 5 s")
                .expect("stream stays open")
                .expect("valid body frame");
            if let Ok(chunk) = frame.into_data() {
                self.buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    }

    async fn next_room_context(&mut self) -> RoomContextEvent {
        loop {
            let (name, data) = self.next_named().await;
            if name.as_deref() == Some(ROOM_CONTEXT_EVENT) {
                return serde_json::from_str(&data).expect("valid RoomContextEvent");
            }
        }
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end pool CRUD, sync, and cooldown story"
)]
pub(crate) async fn pools_crud_validates_syncs_and_preserves_cooldowns() {
    let app = pool_test_app().await;

    // Signed-in device required in both auth modes.
    for (method, path) in [
        ("GET", paths::POOLS.to_owned()),
        ("POST", paths::POOLS.to_owned()),
        ("GET", "/api/pools/server-claude".to_owned()),
        ("PUT", "/api/pools/server-claude".to_owned()),
        ("DELETE", "/api/pools/server-claude".to_owned()),
    ] {
        let call = match method {
            "GET" => Call::get(&path),
            "POST" => Call::post(&path).json(&json!({})),
            "PUT" => Call::put(&path).json(&json!({})),
            _ => Call::delete(&path),
        };
        assert_eq!(app.call(call).await.status, 401, "{method} {path}");
    }

    let report_app = TestApp::with_mode(AuthMode::Report).await;
    assert_eq!(report_app.call(Call::get(paths::POOLS)).await.status, 401);

    let session = app.sign_in().await;

    // Seeded server-claude pool is present on startup; unreachable runner is reported.
    let initial: PoolsPage = app
        .call(Call::get(paths::POOLS).token(&session))
        .await
        .read_as();
    assert_eq!(initial.unreachable, ["offline"]);
    let seeded = initial
        .pools
        .iter()
        .find(|p| p.id == SERVER_CLAUDE_POOL_ID)
        .expect("server-claude seeded on startup");
    assert_eq!(seeded.driver, ProviderDriver::Claude);
    assert_eq!(seeded.continuation_family, "claude");
    let member_ids: Vec<&str> = seeded
        .members
        .iter()
        .map(|m| m.instance_id.as_str())
        .collect();
    assert_eq!(member_ids, ["personal", "team"]);

    // 400 validation errors: incompatible continuation family, duplicate member, device mismatch, bad cooldown, empty label.
    for bad in [
        json!({
            "id": "bad-family",
            "label": "Bad Family",
            "continuationFamily": "claude",
            "driver": "claude",
            "enabled": true,
            "members": [
                { "instanceId": "claude-a", "device": "laptop", "order": 1 },
                { "instanceId": "gemini-acp", "device": "laptop", "order": 2 }
            ]
        }),
        json!({
            "id": "dup-member",
            "label": "Duplicate Member",
            "continuationFamily": "claude",
            "driver": "claude",
            "enabled": true,
            "members": [
                { "instanceId": "claude-a", "device": "laptop", "order": 1 },
                { "instanceId": "claude-a", "device": "laptop", "order": 2 }
            ]
        }),
        json!({
            "id": "wrong-device",
            "label": "Wrong Device",
            "continuationFamily": "claude",
            "driver": "claude",
            "device": "desktop",
            "enabled": true,
            "members": [
                { "instanceId": "claude-a", "device": "laptop", "order": 1 }
            ]
        }),
        json!({
            "id": "bad-cooldown",
            "label": "Bad Cooldown",
            "continuationFamily": "claude",
            "driver": "claude",
            "enabled": true,
            "defaultCooldownSecs": 10,
            "members": []
        }),
        json!({
            "id": "empty-label",
            "label": "",
            "continuationFamily": "claude",
            "driver": "claude",
            "enabled": true,
            "members": []
        }),
    ] {
        let resp = app
            .call(Call::post(paths::POOLS).token(&session).json(&bad))
            .await;
        assert_eq!(resp.status, 400, "{bad}: {}", resp.text);
    }

    // 404 when referencing an unknown provider instance.
    let missing_member = app
        .call(Call::post(paths::POOLS).token(&session).json(&json!({
            "id": "missing-member",
            "label": "Missing Member",
            "continuationFamily": "claude",
            "driver": "claude",
            "enabled": true,
            "members": [{ "instanceId": "ghost", "device": "laptop", "order": 1 }]
        })))
        .await;
    assert_eq!(missing_member.status, 404, "{}", missing_member.text);

    // 201 Create pool, syncs runner instances via PUT /providers/{id}, and writes audit log.
    let write = PoolWrite {
        id: Some("laptop-claude".to_owned()),
        label: "Laptop Claude".to_owned(),
        continuation_family: "claude".to_owned(),
        driver: ProviderDriver::Claude,
        device: Some("laptop".to_owned()),
        groups: vec!["eng".to_owned()],
        groups_only: false,
        enabled: true,
        default_cooldown_secs: Some(900),
        relink_on_failover: Some(true),
        members: vec![
            PoolMemberWrite {
                instance_id: "claude-a".to_owned(),
                device: "laptop".to_owned(),
                order: 1,
                groups: vec!["eng".to_owned()],
                groups_only: true,
                opt_in: false,
                enabled: true,
            },
            PoolMemberWrite {
                instance_id: "claude-b".to_owned(),
                device: "laptop".to_owned(),
                order: 2,
                groups: vec![],
                groups_only: false,
                opt_in: true,
                enabled: true,
            },
        ],
    };
    let created = app
        .call(Call::post(paths::POOLS).token(&session).json(&json!(write)))
        .await;
    assert_eq!(created.status, 201, "{}", created.text);
    let created_view: PoolView = created.read_as();
    assert_eq!(created_view.id, "laptop-claude");
    assert_eq!(created_view.members.len(), 2);
    assert_eq!(created_view.members[0].used_5h, Some(15.0));
    assert_eq!(created_view.members[0].used_7d, Some(25.0));
    assert!(created_view.members[0].can_work);

    let synced_a = app.runners.requests_to("/providers/claude-a");
    assert!(
        synced_a.iter().any(|r| r.verb == "PUT"
            && r.machine == "laptop"
            && r.body.as_ref().is_some_and(|b| b["groupsOnly"] == true)),
        "runner instance synced on create: {synced_a:?}"
    );
    let synced_b = app.runners.requests_to("/providers/claude-b");
    assert!(
        synced_b.iter().any(|r| r.verb == "PUT"
            && r.machine == "laptop"
            && r.body.as_ref().is_some_and(|b| b["optIn"] == true)),
        "runner second member synced on create: {synced_b:?}"
    );

    let db = Database::connect(&app.url).await.unwrap();
    let logs = db.log().recent(10).await.unwrap();
    assert!(
        logs.iter().any(|l| l.text.contains("Laptop Claude")),
        "audit log written: {logs:?}"
    );

    // 409 conflict on duplicate pool id.
    let conflict = app
        .call(Call::post(paths::POOLS).token(&session).json(&json!(write)))
        .await;
    assert_eq!(conflict.status, 409, "{}", conflict.text);

    // Inject active cooldown into LivePools -> surfaced on GET /api/pools/{id} AND GET /api/providers.
    let now = opensecond_core::Clock::now(app.clock.as_ref());
    let reset_at = now + SignedDuration::from_mins(20);
    app.state
        .pools()
        .live_pools()
        .with_pool_mut("laptop-claude", |pool| {
            pool.mark_out(
                "claude-a",
                &LimitHit {
                    why: "hit 5h limit".to_owned(),
                    until: Some(reset_at),
                },
                now,
            );
        });

    let fetched = app
        .call(Call::get("/api/pools/laptop-claude").token(&session))
        .await;
    assert_eq!(fetched.status, 200, "{}", fetched.text);
    let view: PoolView = fetched.read_as();
    let member_a = view
        .members
        .iter()
        .find(|m| m.instance_id == "claude-a")
        .unwrap();
    assert!(!member_a.can_work);
    assert_eq!(member_a.limited_why.as_deref(), Some("hit 5h limit"));
    assert!(member_a.limited_until.is_some());

    let providers: ProvidersPage = app
        .call(Call::get(paths::PROVIDERS).token(&session))
        .await
        .read_as();
    let prov_a = providers
        .instances
        .iter()
        .find(|i| i.device == "laptop" && i.id == "claude-a")
        .unwrap();
    assert_eq!(prov_a.continuation_family, "claude");
    assert_eq!(prov_a.limited_why.as_deref(), Some("hit 5h limit"));
    assert!(prov_a.limited_until.is_some());

    // 404 on unknown pool id for GET/PUT/DELETE.
    assert_eq!(
        app.call(Call::get("/api/pools/no-such").token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(
            Call::put("/api/pools/no-such")
                .token(&session)
                .json(&json!(write))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(Call::delete("/api/pools/no-such").token(&session))
            .await
            .status,
        404
    );

    // 400 on invalid update, 404 on update referencing missing member.
    let mut bad_update = write.clone();
    bad_update.default_cooldown_secs = Some(5);
    assert_eq!(
        app.call(
            Call::put("/api/pools/laptop-claude")
                .token(&session)
                .json(&json!(bad_update)),
        )
        .await
        .status,
        400
    );
    let mut missing_update = write.clone();
    missing_update.members[0].instance_id = "missing-one".to_owned();
    assert_eq!(
        app.call(
            Call::put("/api/pools/laptop-claude")
                .token(&session)
                .json(&json!(missing_update)),
        )
        .await
        .status,
        404
    );

    // 200 valid update: reorders members, preserves active cooldown on claude-a!
    let mut updated_write = write.clone();
    updated_write.label = "Laptop Claude Updated".to_owned();
    updated_write.members.swap(0, 1);
    updated_write.members[0].order = 1;
    updated_write.members[1].order = 2;
    let updated = app
        .call(
            Call::put("/api/pools/laptop-claude")
                .token(&session)
                .json(&json!(updated_write)),
        )
        .await;
    assert_eq!(updated.status, 200, "{}", updated.text);
    let updated_view: PoolView = updated.read_as();
    assert_eq!(updated_view.label, "Laptop Claude Updated");
    assert_eq!(updated_view.members[0].instance_id, "claude-b");
    assert_eq!(updated_view.members[1].instance_id, "claude-a");
    assert!(!updated_view.members[1].can_work);
    assert_eq!(
        updated_view.members[1].limited_why.as_deref(),
        Some("hit 5h limit"),
        "active cooldown survives pool update"
    );

    // 204 DELETE pool, then 404 on follow-up GET.
    let deleted = app
        .call(Call::delete("/api/pools/laptop-claude").token(&session))
        .await;
    assert_eq!(deleted.status, 204, "{}", deleted.text);
    assert_eq!(
        app.call(Call::get("/api/pools/laptop-claude").token(&session))
            .await
            .status,
        404
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "failover history ingestion, filtering, and cursor pagination test"
)]
pub(crate) async fn failover_history_records_runner_events_filters_and_paginates() {
    let app = pool_test_app().await;

    assert_eq!(
        app.call(Call::get(paths::POOL_FAILOVER_HISTORY))
            .await
            .status,
        401
    );
    let session = app.sign_in().await;

    // Out-of-bounds query -> 400.
    assert_eq!(
        app.call(
            Call::get(paths::POOL_FAILOVER_HISTORY)
                .query("limit=999")
                .token(&session),
        )
        .await
        .status,
        400
    );

    let send_runner_account_event = |body: Value| {
        let app = &app;
        async move {
            let reply = app
                .call(
                    Call::post("/api/runner/events")
                        .header("authorization", "Bearer token-of-laptop")
                        .json(&body),
                )
                .await;
            assert_eq!(reply.status, 200, "{}", reply.text);
        }
    };

    send_runner_account_event(json!({
        "machine": "laptop",
        "kind": "account",
        "at": "2026-11-25T10:00:00Z",
        "session": { "id": "r-101", "title": "Session 101", "project": "", "status": "running" },
        "poolId": "laptop-claude",
        "continuationFamily": "claude",
        "driver": "claude",
        "from": "claude-a",
        "to": "claude-b",
        "why": "hit its five-hour limit",
        "outcome": "relinked",
        "detail": "symlinked transcript",
        "roomId": 1
    }))
    .await;
    app.clock.advance(SignedDuration::from_secs(10));
    send_runner_account_event(json!({
        "machine": "laptop",
        "kind": "account",
        "at": "2026-11-25T10:01:00Z",
        "session": { "id": "r-102", "title": "Session 102", "project": "", "status": "running" },
        "poolId": "laptop-claude",
        "continuationFamily": "claude",
        "driver": "claude",
        "from": "claude-b",
        "why": "all members exhausted",
        "outcome": "exhausted",
        "resumeAt": "2026-11-25T12:00:00Z",
        "roomId": 1
    }))
    .await;
    app.clock.advance(SignedDuration::from_secs(10));
    send_runner_account_event(json!({
        "machine": "laptop",
        "kind": "account",
        "at": "2026-11-25T10:02:00Z",
        "session": { "id": "r-103", "title": "Session 103", "project": "", "status": "running" },
        "poolId": "laptop-codex",
        "continuationFamily": "codex:~/.codex",
        "driver": "codex",
        "from": "codex-a",
        "to": "codex-b",
        "why": "rate limit 429",
        "outcome": "resumed_shared",
        "roomId": 2
    }))
    .await;

    // Reverse chronological cursor pagination (`limit=2` then `before=<last_id>`).
    let page1: FailoverHistoryPage = app
        .call(
            Call::get(paths::POOL_FAILOVER_HISTORY)
                .query("limit=2")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(page1.events.len(), 2);
    assert!(page1.has_more);
    assert_eq!(page1.events[0].pool_id, "laptop-codex");
    assert_eq!(page1.events[0].outcome, ContinuationOutcome::ResumedShared);
    assert_eq!(page1.events[1].pool_id, "laptop-claude");
    assert_eq!(page1.events[1].outcome, ContinuationOutcome::Exhausted);
    assert!(page1.events[1].resume_at.is_some());

    let page2: FailoverHistoryPage = app
        .call(
            Call::get(paths::POOL_FAILOVER_HISTORY)
                .query(&format!("limit=2&before={}", page1.events[1].id))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(page2.events.len(), 1);
    assert!(!page2.has_more);
    let oldest = &page2.events[0];
    assert_eq!(oldest.from_instance, "claude-a");
    assert_eq!(oldest.to_instance.as_deref(), Some("claude-b"));
    assert_eq!(oldest.from_label.as_deref(), Some("Work Claude"));
    assert_eq!(oldest.to_label.as_deref(), Some("Backup Claude"));
    assert_eq!(oldest.outcome, ContinuationOutcome::Relinked);
    assert_eq!(oldest.detail.as_deref(), Some("symlinked transcript"));

    // Filter by pool, instance, device, and room.
    let by_pool: FailoverHistoryPage = app
        .call(
            Call::get(paths::POOL_FAILOVER_HISTORY)
                .query("pool=laptop-claude")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(by_pool.events.len(), 2);

    let by_instance: FailoverHistoryPage = app
        .call(
            Call::get(paths::POOL_FAILOVER_HISTORY)
                .query("instance=claude-b")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(by_instance.events.len(), 2);

    let by_room: FailoverHistoryPage = app
        .call(
            Call::get(paths::POOL_FAILOVER_HISTORY)
                .query("device=laptop&room=2")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(by_room.events.len(), 1);
    assert_eq!(by_room.events[0].from_instance, "codex-a");
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "preferences sync + picker order/hidden/pools + startAfresh + SSE"
)]
pub(crate) async fn provider_preferences_and_picker_order_hidden_pools_and_start_afresh() {
    let app = pool_test_app().await;

    assert_eq!(
        app.call(Call::get(paths::PROVIDER_PREFERENCES))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::put(paths::PROVIDER_PREFERENCES).json(&json!({})))
            .await
            .status,
        401
    );

    let session = app.sign_in().await;

    // 400 when exceeding bounds (more than 32 favorites).
    let too_many_favs: Vec<ModelKey> = (0..33)
        .map(|idx| ModelKey {
            instance_id: "claude-a".to_owned(),
            model: format!("m-{idx}"),
        })
        .collect();
    let bad = app
        .call(
            Call::put(paths::PROVIDER_PREFERENCES)
                .token(&session)
                .json(&json!({ "favorites": too_many_favs })),
        )
        .await;
    assert_eq!(bad.status, 400, "{}", bad.text);

    let prefs = ProviderPreferences {
        favorites: vec![ModelKey {
            instance_id: "claude-a".to_owned(),
            model: "claude-sonnet-5-5".to_owned(),
        }],
        model_order: [(
            "claude-a".to_owned(),
            vec!["claude-sonnet-5-5".to_owned(), "claude-opus-5-5".to_owned()],
        )]
        .into_iter()
        .collect(),
        hidden_models: vec![ModelKey {
            instance_id: "claude-a".to_owned(),
            model: "claude-opus-5-5".to_owned(),
        }],
        default_chat: Some(ModelSelection {
            instance_id: "claude-a".to_owned(),
            model: "claude-sonnet-5-5".to_owned(),
            options: Vec::new(),
            mode: None,
        }),
        default_tasks: Some(ModelSelection {
            instance_id: "claude-b".to_owned(),
            model: "claude-opus-5-5".to_owned(),
            options: Vec::new(),
            mode: None,
        }),
    };
    let saved = app
        .call(
            Call::put(paths::PROVIDER_PREFERENCES)
                .token(&session)
                .json(&json!(prefs)),
        )
        .await;
    assert_eq!(saved.status, 200, "{}", saved.text);
    assert_eq!(saved.read_as::<ProviderPreferences>(), prefs);

    let loaded: ProviderPreferences = app
        .call(Call::get(paths::PROVIDER_PREFERENCES).token(&session))
        .await
        .read_as();
    assert_eq!(loaded, prefs);

    // Picker applies modelOrder, filters hiddenModels, and exposes configured pools.
    let picker: PickerPage = app
        .call(Call::get(&paths::room_picker(ApiRoomId::new(1))).token(&session))
        .await
        .read_as();
    assert!(
        picker.pools.iter().any(|p| p.id == SERVER_CLAUDE_POOL_ID),
        "pools populated on picker: {:?}",
        picker.pools
    );
    assert_eq!(picker.model_order, prefs.model_order);
    assert_eq!(picker.hidden_models, prefs.hidden_models);
    if let Some(inst_a) = picker.instances.iter().find(|i| i.id == "claude-a") {
        let model_ids: Vec<&str> = inst_a.models.iter().map(|m| m.id.as_str()).collect();
        assert!(
            !model_ids.contains(&"claude-opus-5-5"),
            "hidden model excluded from picker models: {model_ids:?}"
        );
    }

    // Unified startAfresh clears kept session keys, clears room_context, emits None over SSE,
    // and records ManualReset in failover history.
    let db = Database::connect(&app.url).await.unwrap();
    db.settings()
        .set(
            &opensecond_db::agent_session_key::<Value>(RoomId::MAIN),
            &json!({ "id": "sess-old" }),
        )
        .await
        .unwrap();
    let acp_key: SettingKey<String> = SettingKey::named(format!("acpSession:{}", RoomId::MAIN));
    db.settings()
        .set(&acp_key, &"acp-old".to_owned())
        .await
        .unwrap();

    let mut sse = SseStream::open(&app, "/api/live?v=3", &session).await;
    assert_eq!(sse.next_named().await.0.as_deref(), Some("snapshot"));

    app.state
        .room_context()
        .record_usage(
            RoomId::MAIN,
            ContextInput {
                used_tokens: 12_000,
                max_tokens: 200_000,
                input_tokens: Some(12_000),
                cache_read_tokens: None,
                cache_write_tokens: None,
                model: Some("claude-sonnet-5-5".to_owned()),
                estimated: false,
            },
        )
        .await
        .unwrap();
    let recorded = sse.next_room_context().await;
    assert!(recorded.context.is_some());

    let afresh = app
        .call(
            Call::put(&paths::room_picker(ApiRoomId::new(1)))
                .token(&session)
                .json(&json!(PickerChange {
                    start_afresh: true,
                    ..PickerChange::default()
                })),
        )
        .await;
    assert_eq!(afresh.status, 200, "{}", afresh.text);

    let cleared = sse.next_room_context().await;
    assert_eq!(cleared.room, ApiRoomId::new(1));
    assert_eq!(cleared.context, None);

    assert_eq!(
        db.settings()
            .get(&opensecond_db::agent_session_key::<Value>(RoomId::MAIN))
            .await
            .unwrap(),
        None
    );
    assert_eq!(db.settings().get(&acp_key).await.unwrap(), None);

    let history: FailoverHistoryPage = app
        .call(Call::get(paths::POOL_FAILOVER_HISTORY).token(&session))
        .await
        .read_as();
    assert!(
        history
            .events
            .iter()
            .any(|e| e.outcome == ContinuationOutcome::ManualReset
                && e.room_id == Some(ApiRoomId::new(1))),
        "ManualReset recorded: {:?}",
        history.events
    );

    // Preferences survive server restart.
    let restarted = app.restart().await;
    let reloaded: ProviderPreferences = restarted
        .call(Call::get(paths::PROVIDER_PREFERENCES).token(&session))
        .await
        .read_as();
    assert_eq!(reloaded, prefs);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "auth checks, providers catalog, session/context reset, SSE, and failover history"
)]
pub(crate) async fn canonical_room_session_reset_clears_session_context_and_records_manual_reset() {
    let app = pool_test_app().await;

    // 401 without a signed-in device.
    assert_eq!(
        app.call(Call::post(&paths::room_session_reset(ApiRoomId::new(1))))
            .await
            .status,
        401
    );

    let session = app.sign_in().await;

    // 400 for invalid room id and 404 for unknown room id.
    assert_eq!(
        app.call(Call::post("/api/rooms/0/session/reset").token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::post(&paths::room_session_reset(ApiRoomId::new(999))).token(&session))
            .await
            .status,
        404
    );

    // GET /api/providers exposes the canonical model catalog, availability, mode choices, and ceiling.
    let providers: ProvidersPage = app
        .call(Call::get(paths::PROVIDERS).token(&session))
        .await
        .read_as();
    assert!(
        providers.ceiling.is_some(),
        "ceiling populated on /api/providers"
    );
    assert!(
        !providers.instances.is_empty(),
        "test app has server claude instances"
    );
    assert!(
        providers.instances.iter().all(|i| i.available.is_some()),
        "available populated on every instance"
    );
    let gemini = providers
        .instances
        .iter()
        .find(|i| i.id == "gemini-acp")
        .expect("gemini-acp present");
    assert!(
        !gemini.models.is_empty(),
        "models populated on gemini-acp: {gemini:?}"
    );
    assert_eq!(
        gemini.available,
        Some(true),
        "gemini-acp available: {gemini:?}"
    );
    let claude_a = providers
        .instances
        .iter()
        .find(|i| i.id == "claude-a")
        .expect("claude-a present");
    assert!(
        !claude_a.mode_choices.is_empty(),
        "modeChoices populated on claude-a: {claude_a:?}"
    );

    let db = Database::connect(&app.url).await.unwrap();
    db.settings()
        .set(
            &opensecond_db::agent_session_key::<Value>(RoomId::MAIN),
            &json!({ "id": "sess-canon" }),
        )
        .await
        .unwrap();
    let acp_key: SettingKey<String> = SettingKey::named(format!("acpSession:{}", RoomId::MAIN));
    db.settings()
        .set(&acp_key, &"acp-canon".to_owned())
        .await
        .unwrap();

    let mut sse = SseStream::open(&app, "/api/live?v=3", &session).await;
    assert_eq!(sse.next_named().await.0.as_deref(), Some("snapshot"));

    app.state
        .room_context()
        .record_usage(
            RoomId::MAIN,
            ContextInput {
                used_tokens: 9_000,
                max_tokens: 200_000,
                input_tokens: Some(9_000),
                cache_read_tokens: None,
                cache_write_tokens: None,
                model: Some("claude-sonnet-5-5".to_owned()),
                estimated: false,
            },
        )
        .await
        .unwrap();
    assert!(sse.next_room_context().await.context.is_some());

    let reset = app
        .call(Call::post(&paths::room_session_reset(ApiRoomId::new(1))).token(&session))
        .await;
    assert_eq!(reset.status, 204, "{}", reset.text);

    let cleared = sse.next_room_context().await;
    assert_eq!(cleared.room, ApiRoomId::new(1));
    assert_eq!(cleared.context, None);
    assert_eq!(
        db.settings()
            .get(&opensecond_db::agent_session_key::<Value>(RoomId::MAIN))
            .await
            .unwrap(),
        None
    );
    assert_eq!(db.settings().get(&acp_key).await.unwrap(), None);

    let history: FailoverHistoryPage = app
        .call(Call::get(paths::POOL_FAILOVER_HISTORY).token(&session))
        .await
        .read_as();
    assert!(
        history
            .events
            .iter()
            .any(|e| e.outcome == ContinuationOutcome::ManualReset
                && e.room_id == Some(ApiRoomId::new(1))
                && e.session_id.as_deref() == Some("sess-canon")),
        "ManualReset recorded: {:?}",
        history.events
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end legacy route removal and relink test"
)]
pub(crate) async fn legacy_routes_are_removed_and_claude_failover_tracks_relink_and_afresh() {
    let dir_first = TempDir::new().unwrap();
    let dir_second = TempDir::new().unwrap();
    let transcript = dir_first
        .path()
        .join("projects")
        .join("work")
        .join("sess-relink.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();

    let first_dir_str = dir_first.path().to_str().unwrap().to_owned();
    let cli = FakeCli::new(move |launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        if launch.var("CLAUDE_CONFIG_DIR") == Some(first_dir_str.as_str()) {
            vec![
                init("sess-relink"),
                rejected(1_900_000_000),
                error_result("You've hit your limit · resets 5pm"),
            ]
        } else {
            vec![init("sess-relink"), result("Continued on second")]
        }
    });
    let app = TestApp::with_agent(agent(
        &cli,
        crate::fake_cli::config(&[
            ("first", dir_first.path().to_str().unwrap()),
            ("second", dir_second.path().to_str().unwrap()),
        ]),
    ))
    .await;
    let session = app.sign_in().await;

    // Deprecated legacy endpoints return 404/405.
    for (method, path) in [
        ("GET", "/api/ember/model"),
        ("POST", "/api/ember/model"),
        ("GET", "/api/tasks/model"),
        ("POST", "/api/tasks/model"),
        ("GET", "/api/rooms/1/account"),
        ("POST", "/api/rooms/1/account"),
        ("GET", "/api/agent/accounts"),
        ("GET", "/api/accounts"),
        ("POST", "/api/accounts/use"),
        ("DELETE", "/api/accounts/first"),
    ] {
        let call = match method {
            "GET" => Call::get(path),
            "POST" => Call::post(path).json(&json!({})),
            _ => Call::delete(path),
        };
        let status = app
            .send(call.token(&session).request())
            .await
            .status()
            .as_u16();
        assert!(
            status == 404 || status == 405,
            "{method} {path} should be removed, got {status}"
        );
    }

    // Protected live endpoints remain mounted.
    assert_ne!(
        app.call(Call::post("/api/usage/check").token(&session))
            .await
            .status,
        404
    );

    // Claude failover relinks transcript into second account directory and records Relinked.
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "text": "hello" })),
        )
        .await
        .status,
        200
    );
    app.settle().await;

    let linked_dest = dir_second
        .path()
        .join("projects")
        .join("work")
        .join("sess-relink.jsonl");
    assert!(
        linked_dest.exists(),
        "transcript should be linked/copied to {}",
        linked_dest.display()
    );
    let launches = cli.launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(launches[1].flag("--resume"), Some("sess-relink"));

    let history: FailoverHistoryPage = app
        .call(Call::get(paths::POOL_FAILOVER_HISTORY).token(&session))
        .await
        .read_as();
    assert!(
        history.events.iter().any(|e| {
            e.pool_id == SERVER_CLAUDE_POOL_ID
                && e.from_instance == "first"
                && e.to_instance.as_deref() == Some("second")
                && e.outcome == ContinuationOutcome::Relinked
        }),
        "Relinked event recorded: {:?}",
        history.events
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end failover without transcript relink test"
)]
pub(crate) async fn claude_failover_with_relink_disabled_starts_afresh() {
    let dir_first = TempDir::new().unwrap();
    let dir_second = TempDir::new().unwrap();
    let transcript = dir_first
        .path()
        .join("projects")
        .join("work")
        .join("sess-norelink.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();

    let first_dir_str = dir_first.path().to_str().unwrap().to_owned();
    let cli = FakeCli::new(move |launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        if launch.var("CLAUDE_CONFIG_DIR") == Some(first_dir_str.as_str()) {
            vec![
                init("sess-norelink"),
                rejected(1_900_000_000),
                error_result("You've hit your limit · resets 5pm"),
            ]
        } else {
            vec![init("sess-fresh"), result("Started fresh on second")]
        }
    });
    let app = TestApp::with_agent(agent(
        &cli,
        crate::fake_cli::config(&[
            ("first", dir_first.path().to_str().unwrap()),
            ("second", dir_second.path().to_str().unwrap()),
        ]),
    ))
    .await;
    let session = app.sign_in().await;

    // Disable relinkOnFailover on server-claude.
    let current: PoolView = app
        .call(Call::get("/api/pools/server-claude").token(&session))
        .await
        .read_as();
    let update = PoolWrite {
        id: Some(current.id),
        label: current.label,
        continuation_family: current.continuation_family,
        driver: current.driver,
        device: current.device,
        groups: current.groups,
        groups_only: current.groups_only,
        enabled: current.enabled,
        default_cooldown_secs: Some(current.default_cooldown_secs),
        relink_on_failover: Some(false),
        members: current
            .members
            .into_iter()
            .map(|m| PoolMemberWrite {
                instance_id: m.instance_id,
                device: m.device,
                order: m.order,
                groups: m.groups,
                groups_only: m.groups_only,
                opt_in: m.opt_in,
                enabled: m.enabled,
            })
            .collect(),
    };
    let updated = app
        .call(
            Call::put("/api/pools/server-claude")
                .token(&session)
                .json(&json!(update)),
        )
        .await;
    assert_eq!(updated.status, 200, "{}", updated.text);

    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "text": "hello" })),
        )
        .await
        .status,
        200
    );
    app.settle().await;

    let linked_dest = dir_second
        .path()
        .join("projects")
        .join("work")
        .join("sess-norelink.jsonl");
    assert!(
        !linked_dest.exists(),
        "transcript should NOT be relinked when relinkOnFailover is false"
    );
    let launches = cli.launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(launches[1].flag("--resume"), None);

    let history: FailoverHistoryPage = app
        .call(Call::get(paths::POOL_FAILOVER_HISTORY).token(&session))
        .await
        .read_as();
    assert!(
        history.events.iter().any(|e| {
            e.pool_id == SERVER_CLAUDE_POOL_ID
                && e.from_instance == "first"
                && e.to_instance.as_deref() == Some("second")
                && e.outcome == ContinuationOutcome::StartedAfresh
        }),
        "StartedAfresh event recorded: {:?}",
        history.events
    );
}
