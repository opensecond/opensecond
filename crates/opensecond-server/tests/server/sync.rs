//! Integration and adversarial security tests for `GET /api/sync`, `GET /api/live?v=5&scope=home`,
//! `POST /api/talk` idempotent `clientId`, Guest history cutoff isolation, and atomic member removal.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests assert HTTP responses, SSE frames, and SQLite rows directly"
)]

use std::io::Read as _;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use opensecond_api::paths;
use opensecond_api::scopes::ScopeView;
use opensecond_api::sync::SyncResponse;
use opensecond_api::talk::TalkReply;
use opensecond_core::agents::{Agent, AgentId, AgentPrincipalKind};
use opensecond_core::approvals::{ActionKind, Approver, NewApproval};
use opensecond_core::execution::{
    EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
};
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::sync::{RetentionPolicy, SyncEntityKind, SyncOp};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{Database, NewSpace};
use opensecond_server::config::AuthMode;
use serde_json::{Value, json};
use tower::ServiceExt as _;

use crate::common::{Call, TestApp};

#[derive(Debug)]
struct SseFrame {
    id: Option<String>,
    event: Option<String>,
    data: String,
}

async fn read_sse_frames_until(
    body: &mut Body,
    mut done: impl FnMut(&[SseFrame]) -> bool,
) -> Vec<SseFrame> {
    let mut buf = String::new();
    let mut frames = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if done(&frames) {
            return frames;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return frames;
        }
        let next = tokio::time::timeout(remaining, body.frame()).await;
        match next {
            Ok(Some(Ok(frame))) => {
                if let Ok(bytes) = frame.into_data() {
                    buf.push_str(&String::from_utf8_lossy(&bytes));
                    while let Some(pos) = buf.find("\n\n") {
                        let chunk = buf.drain(..pos + 2).collect::<String>();
                        let mut id = None;
                        let mut event = None;
                        let mut data_lines = Vec::new();
                        for line in chunk.lines() {
                            let line = line.trim_end_matches('\r');
                            if line.is_empty() || line.starts_with(':') {
                                continue;
                            }
                            if let Some(v) = line.strip_prefix("id:") {
                                id = Some(v.trim().to_owned());
                            } else if let Some(v) = line.strip_prefix("event:") {
                                event = Some(v.trim().to_owned());
                            } else if let Some(v) = line.strip_prefix("data:") {
                                data_lines.push(v.trim_start().to_owned());
                            }
                        }
                        if !data_lines.is_empty() {
                            frames.push(SseFrame {
                                id,
                                event,
                                data: data_lines.join("\n"),
                            });
                        }
                    }
                }
            }
            _ => return frames,
        }
    }
}

async fn mint_mcp_token(app: &TestApp, room: RoomId, agent: &str) -> String {
    let agent_id = AgentId::parse(agent).unwrap();
    let identity = ExecutionIdentity {
        actor_agent_id: agent_id.clone(),
        space_id: SpaceId::PERSONAL,
        scope_id: room,
        thread_id: None,
        run_id: None,
        session_id: Some("r-test-session".to_owned()),
        runtime_kind: RuntimeKind::CodingRunner,
        policy: ExecutionPolicy::Coding,
        lane: ExecutionLaneKey::Channel {
            scope_id: room,
            agent_id,
        },
        fence_token: 1,
        delegation: None,
        is_guest: false,
    };
    app.state
        .execution_tokens()
        .issue(identity, EndpointKind::Runner, None, None, None)
        .await
        .unwrap()
        .as_str()
        .to_owned()
}

async fn seed_guest_agent(app: &TestApp, id: &str, name: &str, home_space: SpaceId) -> Agent {
    let db = Database::connect(&app.url).await.unwrap();
    db.agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse(id).unwrap(),
                name: name.to_owned(),
                home_space,
                principal_kind: AgentPrincipalKind::InternalSpecialist,
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            app.clock_now(),
        )
        .await
        .unwrap()
}

#[tokio::test]
pub(crate) async fn sync_rejects_unauth_and_mcp_execution_tokens_in_both_auth_modes() {
    for mode in [AuthMode::Enforce, AuthMode::Report] {
        let app = TestApp::with_mode(mode).await;
        let mcp_token = mint_mcp_token(&app, RoomId::MAIN, "main").await;

        // Unauthenticated requests are rejected with 401 on /api/sync and Home SSE even in Report mode.
        let unauth_sync = app.call(Call::get(paths::SYNC)).await;
        assert_eq!(unauth_sync.status, 401, "mode={mode:?} /api/sync unauth");

        let unauth_home = app
            .send(
                Request::get("/api/live?v=5&scope=home")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(
            unauth_home.status(),
            StatusCode::UNAUTHORIZED,
            "mode={mode:?} home live unauth"
        );

        let unauth_as_agent_room = app
            .send(
                Request::get("/api/live?room=1&asAgent=main")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(
            unauth_as_agent_room.status(),
            StatusCode::UNAUTHORIZED,
            "mode={mode:?} room live asAgent unauth"
        );

        // MCP execution tokens are rejected fail-closed with 403 on /api/sync, Home SSE, and room SSE.
        let mcp_sync = app
            .call(Call::get(paths::SYNC).header("authorization", &format!("Bearer {mcp_token}")))
            .await;
        assert_eq!(mcp_sync.status, 403, "mode={mode:?} /api/sync mcp");
        assert_eq!(mcp_sync.json()["code"], "execution_token_forbidden");

        let mcp_home = app
            .call(
                Call::get(paths::LIVE)
                    .query("v=5&scope=home")
                    .header("authorization", &format!("Bearer {mcp_token}")),
            )
            .await;
        assert_eq!(mcp_home.status, 403, "mode={mode:?} home live mcp");

        let mcp_room = app
            .send(
                Request::get("/api/live?room=1&v=5")
                    .header("authorization", format!("Bearer {mcp_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(
            mcp_room.status(),
            StatusCode::FORBIDDEN,
            "mode={mode:?} room live mcp"
        );
    }
}

#[tokio::test]
pub(crate) async fn sync_bootstrap_etag_compression_delta_pagination_and_resets() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    // Seed enough payload (> 1 KiB) for zstd/gzip compression checks.
    for i in 0..8 {
        db.messages()
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: format!("payload-{i}-{}", "x".repeat(220)),
                    reply_to: None,
                },
                app.clock_now(),
            )
            .await
            .unwrap();
    }

    // 400 validation errors.
    assert_eq!(
        app.call(Call::get(paths::SYNC).query("limit=0").token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::get(paths::SYNC).query("rooms=abc").token(&session))
            .await
            .status,
        400
    );

    // Bootstrap envelope with exact camelCase contract keys.
    let boot = app
        .call(Call::get(paths::SYNC).query("since=0").token(&session))
        .await;
    assert_eq!(boot.status, 200, "{}", boot.text);
    let boot_json: Value = boot.json();
    for key in [
        "seq",
        "reset",
        "hasMore",
        "serverTime",
        "serverSchemaEpoch",
        "spaces",
        "rooms",
        "agents",
        "roomMembers",
        "messagesByRoom",
        "threads",
        "approvals",
        "entities",
        "tombstones",
    ] {
        assert!(boot_json.get(key).is_some(), "missing camelCase key {key}");
    }
    assert_eq!(boot_json["reset"], false);
    assert_eq!(boot_json["hasMore"], false);
    let etag = boot.header("etag").to_owned();
    assert!(etag.starts_with("W/\""), "expected weak ETag, got {etag}");
    let head_seq = boot_json["seq"].as_u64().unwrap();
    assert!(head_seq > 0);

    // 304 Not Modified for BOTH since=0 and since=<head_seq> using bootstrap ETag.
    let nm_zero = app
        .call(
            Call::get(paths::SYNC)
                .query("since=0")
                .token(&session)
                .header("if-none-match", &etag),
        )
        .await;
    assert_eq!(nm_zero.status, 304);
    let nm_head = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!("since={head_seq}"))
                .token(&session)
                .header("if-none-match", &etag),
        )
        .await;
    assert_eq!(nm_head.status, 304);

    // Compression checks: zstd and gzip on > 1 KiB response.
    let router = app.router();
    let zstd_resp = router
        .clone()
        .oneshot(
            Request::get("/api/sync?since=0")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .header("accept-encoding", "zstd")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(zstd_resp.status(), StatusCode::OK);
    assert_eq!(
        zstd_resp
            .headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("zstd")
    );
    let zstd_bytes = zstd_resp.into_body().collect().await.unwrap().to_bytes();
    let zstd_decoded = zstd::stream::decode_all(&zstd_bytes[..]).unwrap();
    let zstd_env: SyncResponse = serde_json::from_slice(&zstd_decoded).unwrap();
    assert_eq!(zstd_env.seq, head_seq);

    let gzip_resp = router
        .oneshot(
            Request::get("/api/sync?since=0")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .header("accept-encoding", "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(gzip_resp.status(), StatusCode::OK);
    assert_eq!(
        gzip_resp
            .headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("gzip")
    );
    let gzip_bytes = gzip_resp.into_body().collect().await.unwrap().to_bytes();
    let mut gzip_decoded = Vec::new();
    flate2::read::GzDecoder::new(&gzip_bytes[..])
        .read_to_end(&mut gzip_decoded)
        .unwrap();
    let gzip_env: SyncResponse = serde_json::from_slice(&gzip_decoded).unwrap();
    assert_eq!(gzip_env.seq, head_seq);

    // Incremental delta + pagination (limit=2 -> hasMore: true).
    for i in 0..4 {
        db.messages()
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: format!("delta-{i}"),
                    reply_to: None,
                },
                app.clock_now(),
            )
            .await
            .unwrap();
    }
    let page1: SyncResponse = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!("since={head_seq}&limit=2"))
                .token(&session),
        )
        .await
        .read_as();
    assert!(!page1.reset);
    assert!(page1.has_more);
    assert!(page1.seq > head_seq);
    assert_eq!(page1.messages_by_room.get("1").map_or(0, Vec::len), 2);

    let page2: SyncResponse = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!("since={}&limit=10", page1.seq))
                .token(&session),
        )
        .await
        .read_as();
    assert!(!page2.reset);
    assert!(!page2.has_more);
    assert_eq!(page2.messages_by_room.get("1").map_or(0, Vec::len), 2);

    // Ahead cursor (since > head_seq) triggers reset: true.
    let ahead: SyncResponse = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!("since={}", page2.seq + 500))
                .token(&session),
        )
        .await
        .read_as();
    assert!(ahead.reset);
    assert_eq!(ahead.seq, page2.seq);

    // Pruned cursor (since < min_retained_seq) triggers reset: true.
    db.sync_changes()
        .prune(
            app.clock_now(),
            RetentionPolicy {
                max_rows: 1,
                max_age_ms: 14 * 24 * 60 * 60 * 1_000,
            },
        )
        .await
        .unwrap();
    let pruned: SyncResponse = app
        .call(Call::get(paths::SYNC).query("since=1").token(&session))
        .await
        .read_as();
    assert!(pruned.reset);
}

#[tokio::test]
pub(crate) async fn sync_enforces_guest_cutoff_preserves_guest_authorship_and_atomic_removal() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    let ext_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "GuestHome".to_owned(),
                ..NewSpace::default()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let guest = seed_guest_agent(&app, "visitor", "Visitor", ext_space.id).await;

    let group: ScopeView = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "shared-group", "visibility": "private" })),
        )
        .await
        .read_as();
    let sibling: ScopeView = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "secret-sibling", "visibility": "private" })),
        )
        .await
        .read_as();
    let group_id = RoomId::new(group.room.get());
    let sibling_id = RoomId::new(sibling.room.get());

    // Pre-cutoff message in group AND secret message in sibling room.
    db.messages()
        .append(
            NewMessage {
                room: group_id,
                author: Author::User,
                text: "PRE_CUTOFF_SECRET_GROUP".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    db.messages()
        .append(
            NewMessage {
                room: sibling_id,
                author: Author::User,
                text: "SIBLING_ROOM_SECRET".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();

    // Add cross-Space Guest with sharePastMessages: false.
    let add_res = app
        .call(
            Call::post(&paths::room_members(group.room))
                .token(&session)
                .json(&json!({
                    "agentId": guest.id.as_str(),
                    "sharePastMessages": false,
                })),
        )
        .await;
    assert_eq!(add_res.status, 200, "{}", add_res.text);

    // Before any post-cutoff messages are appended, bootstrap MUST redact PRE_CUTOFF_SECRET_GROUP
    // from both messagesByRoom AND rooms[].last.
    let boot_pre: Value = app
        .call(
            Call::get(paths::SYNC)
                .query("since=0&asAgent=visitor")
                .token(&session),
        )
        .await
        .json();
    let boot_pre_text = serde_json::to_string(&boot_pre).unwrap();
    assert!(
        !boot_pre_text.contains("PRE_CUTOFF_SECRET_GROUP"),
        "pre-cutoff message or preview leaked: {boot_pre_text}"
    );
    assert!(
        !boot_pre_text.contains("SIBLING_ROOM_SECRET"),
        "sibling room message leaked: {boot_pre_text}"
    );
    let since_before_guest_msg = boot_pre["seq"].as_u64().unwrap();

    // Subscribe to Home SSE v=5 as visitor BEFORE posting post-cutoff guest message.
    let mut sse_body = app
        .send(
            Request::get(format!(
                "/api/live?v=5&scope=home&asAgent=visitor&since={since_before_guest_msg}"
            ))
            .header(
                "authorization",
                format!("Bearer {}", session.tokens.access.as_str()),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .into_body();

    // Open a room-scoped SSE stream for the Guest and verify global workspace broadcasts are excluded.
    let mut scoped_room_sse = app
        .send(
            Request::get(format!(
                "/api/live?room={}&v=5&asAgent=visitor",
                group_id.get()
            ))
            .header(
                "authorization",
                format!("Bearer {}", session.tokens.access.as_str()),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .into_body();
    let _sibling_broadcast = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "scoped-sse-hidden-sibling", "visibility": "private" })),
        )
        .await;

    // Append post-cutoff message authored by the Guest.
    let guest_msg = db
        .messages()
        .append_attributed(
            NewMessage {
                room: group_id,
                author: Author::Assistant,
                text: "POST_CUTOFF_GUEST_NOTE".to_owned(),
                reply_to: None,
            },
            Some(&guest.id),
            0,
            None,
            app.clock_now(),
        )
        .await
        .unwrap();
    assert!(guest_msg.author_is_guest);
    let guest_chat = opensecond_api::chat::ChatMessage {
        id: opensecond_api::ids::MessageId::new(guest_msg.id.get()),
        mine: false,
        event: false,
        text: guest_msg.text.clone(),
        time: "now".to_owned(),
        at: opensecond_api::time::Timestamp::from(guest_msg.created_at.to_string()),
        files: Vec::new(),
        reply: None,
        quotes: Vec::new(),
        refs: Vec::new(),
        trace: None,
        threads: Vec::new(),
        rollup: None,
        pinned: false,
        proposals: Vec::new(),
        author_agent_id: Some(opensecond_api::ids::ConfiguredAgentId::new(
            guest.id.as_str(),
        )),
        suggested_replies: Vec::new(),
        blocks: Vec::new(),
        recalled_from: Vec::new(),
        queued: false,
    };
    let guest_seq = app
        .state
        .sync()
        .publish_message(
            group_id,
            None,
            &guest_msg,
            &guest_chat,
            Some(guest.id.as_str().to_owned()),
            Some(guest.name.clone()),
        )
        .await;
    app.state.live().push_message_with_sync(
        group_id,
        None,
        guest_chat,
        Some(guest_seq),
        None,
        true,
    );

    // Verify /api/sync delta carries isGuestAuthored: true and never leaks secrets.
    let delta: Value = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!("since={since_before_guest_msg}&asAgent=visitor"))
                .token(&session),
        )
        .await
        .json();
    let msgs = delta["messagesByRoom"][&group_id.get().to_string()]
        .as_array()
        .unwrap();
    assert!(
        msgs.iter()
            .any(|m| { m["text"] == "POST_CUTOFF_GUEST_NOTE" && m["isGuestAuthored"] == true })
    );
    let delta_text = serde_json::to_string(&delta).unwrap();
    assert!(!delta_text.contains("PRE_CUTOFF_SECRET_GROUP"));
    assert!(!delta_text.contains("SIBLING_ROOM_SECRET"));

    // Verify SSE v=5 frame preserves isGuestAuthored: true and id: <seq>.
    let frames = read_sse_frames_until(&mut sse_body, |fs| {
        fs.iter().any(|f| {
            f.event.as_deref() == Some("chat_message") && f.data.contains("POST_CUTOFF_GUEST_NOTE")
        })
    })
    .await;
    let guest_frame = frames
        .iter()
        .find(|f| {
            f.event.as_deref() == Some("chat_message") && f.data.contains("POST_CUTOFF_GUEST_NOTE")
        })
        .expect("guest chat_message SSE frame");
    assert!(
        guest_frame
            .id
            .as_deref()
            .and_then(|s| s.parse::<u64>().ok())
            .is_some()
    );
    let parsed_frame: Value = serde_json::from_str(&guest_frame.data).unwrap();
    assert_eq!(parsed_frame["isGuestAuthored"], true);

    // Scoped room SSE MUST receive the allowed room message without leaking global `rooms` events.
    let scoped_room_frames = read_sse_frames_until(&mut scoped_room_sse, |fs| {
        fs.iter().any(|f| {
            f.event.as_deref() == Some("chat_message") && f.data.contains("POST_CUTOFF_GUEST_NOTE")
        })
    })
    .await;
    assert!(
        scoped_room_frames.iter().any(|f| {
            f.event.as_deref() == Some("chat_message") && f.data.contains("POST_CUTOFF_GUEST_NOTE")
        }),
        "expected guest chat_message on scoped room SSE"
    );
    assert!(
        scoped_room_frames
            .iter()
            .all(|f| f.event.as_deref() != Some("rooms")),
        "scoped room SSE leaked global rooms event: {:?}",
        scoped_room_frames
            .iter()
            .map(|f| &f.event)
            .collect::<Vec<_>>()
    );

    // Issue an active durable lease for the Guest in group_id, then remove the Guest.
    let guest_lease = mint_mcp_token(&app, group_id, guest.id.as_str()).await;
    assert!(
        app.state
            .execution_tokens()
            .resolve_any(&guest_lease)
            .is_some()
    );

    let before_remove_seq = app.state.sync().store().head_seq().await.unwrap();
    let rm_res = app
        .call(Call::delete(&paths::room_member(group.room, guest.id.as_str())).token(&session))
        .await;
    assert_eq!(rm_res.status, 200, "{}", rm_res.text);

    // Active lease MUST be revoked immediately.
    assert!(
        app.state
            .execution_tokens()
            .resolve_any(&guest_lease)
            .is_none()
    );

    // Owner delta sync MUST include room_member delete tombstone.
    let owner_delta: SyncResponse = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!("since={before_remove_seq}"))
                .token(&session),
        )
        .await
        .read_as();
    let expected_key = format!("{}:{}", group_id.get(), guest.id.as_str());
    assert!(owner_delta.tombstones.iter().any(|t| {
        t.entity_kind == opensecond_api::sync::SyncEntityKind::RoomMember
            && t.entity_id == expected_key
    }));

    // Removed Guest requesting that room on /api/sync is rejected fail-closed with 403.
    let removed_sync = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!("rooms={}&asAgent=visitor", group_id.get()))
                .token(&session),
        )
        .await;
    assert_eq!(removed_sync.status, 403);
}

#[tokio::test]
pub(crate) async fn home_live_v5_replays_last_event_id_and_emits_all_seven_typed_events() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let baseline = app.state.sync().store().head_seq().await.unwrap();

    // Emit all 7 entity families: space, room, agent, group_info (room_member), thread, approval, chat_message.
    let space = db
        .spaces()
        .create(
            &NewSpace {
                name: "LiveHomeSpace".to_owned(),
                ..NewSpace::default()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let agent = seed_guest_agent(&app, "helper", "Helper", space.id).await;
    let chan: ScopeView = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "live-home-chan", "visibility": "private", "spaceId": space.id.get() })),
        )
        .await
        .read_as();
    let _ = app
        .call(
            Call::post(&paths::room_members(chan.room))
                .token(&session)
                .json(&json!({ "agentId": agent.id.as_str() })),
        )
        .await;
    let _ = app
        .call(Call::post(paths::THREADS).token(&session).json(&json!({
            "channelId": chan.room.get(),
            "title": "Live home thread",
        })))
        .await;
    let _ = db
        .approvals()
        .create_or_find_pending(
            &NewApproval {
                agent: agent.id.clone(),
                kind: ActionKind::Send,
                target: "dest@example.com".to_owned(),
                summary: "Test approval".to_owned(),
                text: Some("body".to_owned()),
                files: Vec::new(),
                amount_cents: None,
                approver: Approver::Owner,
                task: None,
                guest_routed: false,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    db.messages()
        .append(
            NewMessage {
                room: RoomId::new(chan.room.get()),
                author: Author::User,
                text: "LIVE_HOME_MESSAGE".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    // Explicitly record an agent upsert to guarantee agent_updated appears in replay.
    db.sync_changes()
        .record(&opensecond_db::NewSyncChange::new(
            SyncEntityKind::Agent,
            agent.id.as_str(),
            None,
            Some(space.id),
            SyncOp::Upsert,
            app.clock_now(),
        ))
        .await
        .unwrap();

    let expected_events = [
        "chat_message",
        "agent_updated",
        "room_updated",
        "group_info_updated",
        "thread_updated",
        "approval_updated",
        "space_updated",
    ];
    let response = app
        .send(
            Request::get("/api/live?v=5&scope=home")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .header("last-event-id", baseline.to_string())
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "home live SSE returned non-200 status"
    );
    let mut body = response.into_body();

    let frames = read_sse_frames_until(&mut body, |fs| {
        expected_events
            .iter()
            .all(|name| fs.iter().any(|f| f.event.as_deref() == Some(*name)))
    })
    .await;

    let mut prev_seq = 0_u64;
    for f in &frames {
        let seq =
            f.id.as_deref()
                .and_then(|s| s.parse::<u64>().ok())
                .expect("every v=5 entity frame carries numeric SSE id:<seq>");
        assert!(
            seq > prev_seq,
            "seqs must strictly increase: {prev_seq} -> {seq}"
        );
        prev_seq = seq;
    }
    for name in expected_events {
        assert!(
            frames.iter().any(|f| f.event.as_deref() == Some(name)),
            "missing SSE v=5 event `{name}` in replay: {:?}",
            frames.iter().map(|f| &f.event).collect::<Vec<_>>()
        );
    }

    // Keep the same open stream and verify live broadcast arrives with strictly greater seq.
    let sent = app
        .call(Call::post(paths::TALK).token(&session).json(&json!({
            "room": chan.room.get(),
            "text": "LIVE_BROADCAST_MESSAGE",
            "clientId": "live-bc-cid-1",
        })))
        .await;
    assert_eq!(sent.status, 200, "{}", sent.text);

    let live_frames = read_sse_frames_until(&mut body, |fs| {
        fs.iter().any(|f| {
            f.event.as_deref() == Some("chat_message") && f.data.contains("LIVE_BROADCAST_MESSAGE")
        })
    })
    .await;
    let live_msg = live_frames
        .iter()
        .find(|f| {
            f.event.as_deref() == Some("chat_message") && f.data.contains("LIVE_BROADCAST_MESSAGE")
        })
        .unwrap_or_else(|| {
            panic!(
                "missing live broadcast chat_message on open Home SSE stream: {:?}",
                live_frames.iter().map(|f| &f.event).collect::<Vec<_>>()
            )
        });
    let live_seq = live_msg
        .id
        .as_deref()
        .and_then(|s| s.parse::<u64>().ok())
        .expect("live broadcast frame carries numeric SSE id:<seq>");
    assert!(
        live_seq > prev_seq,
        "live broadcast seq must exceed replay seq: {prev_seq} -> {live_seq}"
    );
    let live_payload: Value = serde_json::from_str(&live_msg.data).unwrap();
    assert_eq!(live_payload["clientId"], "live-bc-cid-1");
}

#[tokio::test]
pub(crate) async fn talk_returns_committed_id_and_deduplicates_client_id() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let first_res = app
        .call(Call::post(paths::TALK).token(&session).json(&json!({
            "room": 1,
            "text": "hello idempotent",
            "clientId": "talk-cid-001",
        })))
        .await;
    assert_eq!(first_res.status, 200, "{}", first_res.text);
    let first: TalkReply = first_res.read_as();
    let msg_id = first
        .id
        .expect("regular room /api/talk must return committed id");
    assert_eq!(first.client_id.as_deref(), Some("talk-cid-001"));

    let retry_res = app
        .call(Call::post(paths::TALK).token(&session).json(&json!({
            "room": 1,
            "text": "duplicate retry text",
            "clientId": "talk-cid-001",
        })))
        .await;
    assert_eq!(retry_res.status, 200, "{}", retry_res.text);
    let retry: TalkReply = retry_res.read_as();
    assert_eq!(retry.id, Some(msg_id));
    assert_eq!(retry.client_id.as_deref(), Some("talk-cid-001"));
    assert!(!retry.started);

    let db = Database::connect(&app.url).await.unwrap();
    let stored = db
        .messages()
        .latest_page(RoomId::MAIN, 20)
        .await
        .unwrap()
        .messages;
    assert_eq!(
        stored
            .iter()
            .filter(|m| m.text == "hello idempotent")
            .count(),
        1
    );
    assert_eq!(
        stored
            .iter()
            .filter(|m| m.text == "duplicate retry text")
            .count(),
        0
    );
}

#[tokio::test]
pub(crate) async fn bootstrap_prioritizes_most_recent_rooms_and_active_task_threads() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let max_rooms = opensecond_core::sync::MAX_SYNC_ROOMS;

    // Create older channels with low room IDs (exceeding MAX_SYNC_ROOMS).
    let base_ts = "2026-12-20T08:00:00Z".parse::<jiff::Timestamp>().unwrap();
    let mut oldest_rooms = Vec::new();
    for i in 0..(max_rooms - 3) {
        let ch: ScopeView = app
            .call(
                Call::post(paths::CHANNELS)
                    .token(&session)
                    .json(&json!({ "name": format!("old-ch-{i}"), "visibility": "private" })),
            )
            .await
            .read_as();
        let rid = RoomId::new(ch.room.get());
        db.messages()
            .append(
                NewMessage {
                    room: rid,
                    author: Author::User,
                    text: format!("old-{i}"),
                    reply_to: None,
                },
                base_ts + jiff::SignedDuration::from_secs(i64::try_from(i).unwrap()),
            )
            .await
            .unwrap();
        oldest_rooms.push(rid);
    }

    // Create 2 empty channels that must NOT consume bootstrap hydration slots.
    let mut empty_rooms = Vec::new();
    for i in 0..2 {
        let ch: ScopeView = app
            .call(
                Call::post(paths::CHANNELS)
                    .token(&session)
                    .json(&json!({ "name": format!("empty-ch-{i}"), "visibility": "private" })),
            )
            .await
            .read_as();
        empty_rooms.push(RoomId::new(ch.room.get()));
    }

    // Create 6 newer channels (high IDs > MAX_SYNC_ROOMS) with newer timestamps.
    let newer_base = base_ts + jiff::SignedDuration::from_secs(10_000);
    let mut newer_channels = Vec::new();
    for i in 0..6 {
        let ch: ScopeView = app
            .call(
                Call::post(paths::CHANNELS)
                    .token(&session)
                    .json(&json!({ "name": format!("new-ch-{i}"), "visibility": "private" })),
            )
            .await
            .read_as();
        let rid = RoomId::new(ch.room.get());
        db.messages()
            .append(
                NewMessage {
                    room: rid,
                    author: Author::User,
                    text: format!("new-{i}"),
                    reply_to: None,
                },
                newer_base + jiff::SignedDuration::from_secs(i64::from(i)),
            )
            .await
            .unwrap();
        newer_channels.push(rid);
    }

    // Create 3 active task threads under the newest channel with the newest message timestamps.
    let thread_base = newer_base + jiff::SignedDuration::from_secs(1_000);
    let host_channel = newer_channels[0];
    let mut thread_rooms = Vec::new();
    for i in 0..3 {
        let created = app
            .call(Call::post(paths::THREADS).token(&session).json(&json!({
                "channelId": host_channel.get(),
                "title": format!("Active task thread {i}"),
            })))
            .await;
        assert_eq!(created.status, 200, "{}", created.text);
        let thread_json: Value = serde_json::from_str(&created.text).unwrap();
        let tid = RoomId::new(thread_json["id"].as_i64().unwrap());
        db.messages()
            .append(
                NewMessage {
                    room: tid,
                    author: Author::User,
                    text: format!("thread-msg-{i}"),
                    reply_to: None,
                },
                thread_base + jiff::SignedDuration::from_secs(i64::from(i)),
            )
            .await
            .unwrap();
        thread_rooms.push(tid);
    }

    let boot: SyncResponse = app
        .call(Call::get(paths::SYNC).query("since=0").token(&session))
        .await
        .read_as();

    assert!(boot.messages_by_room.len() <= max_rooms);
    assert_eq!(boot.messages_by_room.len(), max_rooms);

    for rid in &newer_channels {
        assert!(
            boot.messages_by_room.contains_key(&rid.get().to_string()),
            "expected recent channel {} in bootstrap messagesByRoom",
            rid.get()
        );
    }
    for tid in &thread_rooms {
        assert!(
            boot.messages_by_room.contains_key(&tid.get().to_string()),
            "expected active task thread {} in bootstrap messagesByRoom",
            tid.get()
        );
    }
    for empty_id in &empty_rooms {
        assert!(
            !boot
                .messages_by_room
                .contains_key(&empty_id.get().to_string()),
            "empty room {} must not occupy bootstrap hydration slot",
            empty_id.get()
        );
    }
    // The oldest rooms beyond the cap must have been evicted first.
    let evicted = oldest_rooms
        .iter()
        .filter(|rid| !boot.messages_by_room.contains_key(&rid.get().to_string()))
        .count();
    assert!(
        evicted >= 6,
        "expected oldest low-activity rooms to be evicted past cap {max_rooms}, evicted={evicted}"
    );
}

#[tokio::test]
async fn stage_one_bootstrap_precompresses_zstd_matches_etag_and_decompresses_requests() {
    use std::io::Write as _;

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let base = app.clock_now();

    for i in 0..5 {
        db.messages()
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: format!("payload line {i} {}", "x".repeat(120)),
                    reply_to: None,
                },
                base + jiff::SignedDuration::from_secs(i),
            )
            .await
            .unwrap();
    }

    // Stage-1 bootstrap with roomsLimit=1&messagesPerRoom=2 and Accept-Encoding: zstd.
    let req = Request::get(format!(
        "{}?since=0&rooms={}&roomsLimit=1&messagesPerRoom=2",
        paths::SYNC,
        RoomId::MAIN.get()
    ))
    .header(
        "authorization",
        format!("Bearer {}", session.tokens.access.as_str()),
    )
    .header("accept-encoding", "zstd")
    .body(Body::empty())
    .unwrap();
    let resp = app.send(req).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(
        resp.headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("zstd")
    );
    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_owned();
    let raw_zstd = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let decompressed = zstd::stream::decode_all(std::io::Cursor::new(&raw_zstd)).unwrap();
    let parsed: SyncResponse = serde_json::from_slice(&decompressed).unwrap();
    assert_eq!(parsed.messages_by_room.len(), 1);
    assert_eq!(
        parsed
            .messages_by_room
            .get(&RoomId::MAIN.get().to_string())
            .unwrap()
            .len(),
        2
    );

    // Matching If-None-Match returns 304 Not Modified.
    let not_mod = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!(
                    "since=0&rooms={}&roomsLimit=1&messagesPerRoom=2",
                    RoomId::MAIN.get()
                ))
                .header("if-none-match", &etag)
                .token(&session),
        )
        .await;
    assert_eq!(not_mod.status, 304);

    // RequestDecompressionLayer transparently decompresses zstd and gzip POST bodies.
    let talk_json = serde_json::to_vec(&json!({
        "room": RoomId::MAIN.get(),
        "text": "hello compressed world",
    }))
    .unwrap();
    let zstd_body = zstd::bulk::compress(&talk_json, 3).unwrap();
    let post_zstd = Request::post(paths::TALK)
        .header(
            "authorization",
            format!("Bearer {}", session.tokens.access.as_str()),
        )
        .header("content-type", "application/json")
        .header("content-encoding", "zstd")
        .body(Body::from(zstd_body))
        .unwrap();
    let zstd_ans = crate::common::Answer::read(app.send(post_zstd).await).await;
    assert!(
        zstd_ans.status == 200 || zstd_ans.status == 202,
        "zstd POST failed: {} {}",
        zstd_ans.status,
        zstd_ans.text
    );

    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    enc.write_all(&talk_json).unwrap();
    let gzip_body = enc.finish().unwrap();
    let post_gzip = Request::post(paths::TALK)
        .header(
            "authorization",
            format!("Bearer {}", session.tokens.access.as_str()),
        )
        .header("content-type", "application/json")
        .header("content-encoding", "gzip")
        .body(Body::from(gzip_body))
        .unwrap();
    let gzip_ans = crate::common::Answer::read(app.send(post_gzip).await).await;
    assert!(
        gzip_ans.status == 200 || gzip_ans.status == 202,
        "gzip POST failed: {} {}",
        gzip_ans.status,
        gzip_ans.text
    );
}

#[tokio::test]
async fn sync_include_summaries_hydrates_compact_metadata_and_separates_cache_and_etag() {
    use opensecond_api::room_notifications::NotificationMode;
    use opensecond_core::agents::{AgentAccount, AgentTool, Channel, ChannelKind};
    use opensecond_core::room_context::RoomContextSnapshot;
    use opensecond_core::room_notifications::{
        NotificationMode as CoreNotificationMode, RoomNotificationPrefs,
    };
    use opensecond_core::secret_link::SecretName;

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    // Seed an agent with role, tools, MCP config path, Slack token secret, and account secret.
    // None of the secret names, config paths, or persona text may leak into agentSummaries.
    let helper = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("helper-one").unwrap(),
                name: "Helper One".to_owned(),
                role: Some("Analyst".to_owned()),
                persona: Some("SUPER_SECRET_PERSONA_MARKER".to_owned()),
                home_space: SpaceId::PERSONAL,
                principal_kind: AgentPrincipalKind::InternalSpecialist,
                worker_shell: true,
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();
    db.agents()
        .replace_tools(
            &helper.id,
            &[
                AgentTool::Server {
                    name: "search".to_owned(),
                },
                AgentTool::Mcp {
                    name: "calendar".to_owned(),
                    config: "/srv/private/calendar-secret-path.json".to_owned(),
                },
            ],
        )
        .await
        .unwrap();
    db.agents()
        .replace_channels(
            &helper.id,
            &[Channel {
                kind: ChannelKind::Slack,
                workspace: Some("T0SECRETWORKSPACE".to_owned()),
                address: "C0SECRETADDR".to_owned(),
                token_secret: Some(SecretName::parse("SLACK_BOT_TOKEN_SECRET").unwrap()),
            }],
        )
        .await
        .unwrap();
    db.agents()
        .replace_accounts(
            &helper.id,
            &[AgentAccount {
                label: "admin".to_owned(),
                secret: SecretName::parse("ADMIN_ACCOUNT_SECRET").unwrap(),
            }],
        )
        .await
        .unwrap();

    // Create a group channel with a brief, member, context usage, pinned message, and notifications.
    let ch: ScopeView = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "planning-room", "visibility": "private" })),
        )
        .await
        .read_as();
    let room_id = RoomId::new(ch.room.get());
    let add_member = app
        .call(
            Call::post(&format!("/api/rooms/{}/members", room_id.get()))
                .token(&session)
                .json(&json!({ "agentId": "helper-one", "mode": "listen", "isLead": true })),
        )
        .await;
    assert_eq!(add_member.status, 200, "{}", add_member.text);
    db.rooms()
        .set_group_brief(
            room_id,
            Some("Weekly planning summary brief."),
            Some("owner"),
        )
        .await
        .unwrap();
    db.room_context()
        .upsert(&RoomContextSnapshot {
            room: room_id,
            used_tokens: 4_200,
            max_tokens: 200_000,
            percent: 2,
            input_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            model: Some("default-model".to_owned()),
            estimated: false,
            compacted_at: None,
            updated_at: now,
        })
        .await
        .unwrap();
    let pinned_msg = db
        .messages()
        .append(
            NewMessage {
                room: room_id,
                author: Author::User,
                text: "Pinned milestone note".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    db.pinned_messages().pin(pinned_msg.id, now).await.unwrap();
    db.room_notifications()
        .upsert(
            room_id,
            &RoomNotificationPrefs {
                mode: CoreNotificationMode::Important,
                ..RoomNotificationPrefs::default()
            },
            now,
        )
        .await
        .unwrap();

    // Non-summary sync omits all folded summary fields.
    let plain_ans = app
        .call(Call::get(paths::SYNC).query("since=0").token(&session))
        .await;
    assert_eq!(plain_ans.status, 200, "{}", plain_ans.text);
    let plain_etag = plain_ans.header("etag").to_owned();
    let plain_json: Value = plain_ans.json();
    for absent in [
        "agentSummaries",
        "groupSummaries",
        "roomContexts",
        "pinnedCounts",
        "roomNotifications",
    ] {
        assert!(
            plain_json.get(absent).is_none(),
            "non-summary sync must omit {absent}"
        );
    }

    // Requesting includeSummaries=true with plain_etag MUST return 200 (never collide on cache/ETag).
    let summary_ans = app
        .call(
            Call::get(paths::SYNC)
                .query("since=0&includeSummaries=true")
                .header("if-none-match", &plain_etag)
                .token(&session),
        )
        .await;
    assert_eq!(summary_ans.status, 200, "{}", summary_ans.text);
    let summary_etag = summary_ans.header("etag").to_owned();
    assert_ne!(
        summary_etag, plain_etag,
        "ETag must differentiate summaries"
    );
    assert!(
        summary_etag.contains(":s\""),
        "unexpected summary ETag: {summary_etag}"
    );

    // Verify no secrets, config paths, channel addresses, or persona leaked.
    for forbidden in [
        "SUPER_SECRET_PERSONA_MARKER",
        "/srv/private/calendar-secret-path.json",
        "T0SECRETWORKSPACE",
        "C0SECRETADDR",
        "SLACK_BOT_TOKEN_SECRET",
        "ADMIN_ACCOUNT_SECRET",
    ] {
        assert!(
            !summary_ans.text.contains(forbidden),
            "summary response leaked forbidden value {forbidden}"
        );
    }

    let summary_env: SyncResponse = summary_ans.read_as();
    let helper_summary = summary_env
        .agent_summaries
        .iter()
        .find(|a| a.agent_id.as_str() == "helper-one")
        .expect("helper-one in agentSummaries");
    assert_eq!(helper_summary.role.as_deref(), Some("Analyst"));
    assert!(helper_summary.model_label.is_some());
    assert!(
        helper_summary
            .capabilities
            .contains(&"tool:search".to_owned())
    );
    assert!(
        helper_summary
            .capabilities
            .contains(&"mcp:calendar".to_owned())
    );
    assert!(
        helper_summary
            .capabilities
            .contains(&"channel:slack".to_owned())
    );
    assert!(
        helper_summary
            .capabilities
            .contains(&"worker_shell".to_owned())
    );

    let room_key = room_id.get().to_string();
    let group_summary = summary_env
        .group_summaries
        .iter()
        .find(|g| g.room_id.get() == room_id.get())
        .expect("room in groupSummaries");
    assert_eq!(group_summary.agent_count, 2);
    assert_eq!(group_summary.member_count, 3);
    assert_eq!(
        group_summary.brief_preview.as_deref(),
        Some("Weekly planning summary brief.")
    );
    assert_eq!(group_summary.members.len(), 2);
    assert!(
        group_summary
            .members
            .iter()
            .any(|m| m.agent_id.as_str() == "helper-one" && m.is_lead)
    );
    assert_eq!(
        summary_env
            .room_contexts
            .get(&room_key)
            .map(|c| c.used_tokens),
        Some(4_200)
    );
    assert_eq!(summary_env.pinned_counts.get(&room_key).copied(), Some(1));
    assert_eq!(
        summary_env
            .room_notifications
            .get(&room_key)
            .map(|n| &n.mode),
        Some(&NotificationMode::Important)
    );

    // Matching summary ETag returns 304 Not Modified.
    let nm = app
        .call(
            Call::get(paths::SYNC)
                .query("since=0&includeSummaries=true")
                .header("if-none-match", &summary_etag)
                .token(&session),
        )
        .await;
    assert_eq!(nm.status, 304);

    // snake_case alias include_summaries=true works identically.
    let alias_ans = app
        .call(
            Call::get(paths::SYNC)
                .query("since=0&include_summaries=true")
                .token(&session),
        )
        .await;
    assert_eq!(alias_ans.status, 200);
    let alias_env: SyncResponse = alias_ans.read_as();
    assert_eq!(alias_env.agent_summaries, summary_env.agent_summaries);
    assert_eq!(alias_env.group_summaries, summary_env.group_summaries);
}

#[tokio::test]
async fn sync_include_summaries_enforces_scope_isolation_for_guests_and_narrowed_agents() {
    use opensecond_core::room_context::RoomContextSnapshot;
    use opensecond_core::room_notifications::{
        NotificationMode as CoreNotificationMode, RoomNotificationPrefs,
    };

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let ext_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "GuestSpace".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let guest = seed_guest_agent(&app, "guest-one", "Guest One", ext_space.id).await;
    let _hidden_agent = seed_guest_agent(
        &app,
        "secret-personal-agent",
        "Secret Personal",
        SpaceId::PERSONAL,
    )
    .await;

    let allowed_ch: ScopeView = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "guest-allowed", "visibility": "private" })),
        )
        .await
        .read_as();
    let disallowed_ch: ScopeView = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "owner-only", "visibility": "private" })),
        )
        .await
        .read_as();
    let allowed_id = RoomId::new(allowed_ch.room.get());
    let disallowed_id = RoomId::new(disallowed_ch.room.get());

    // Pre-cutoff pinned message in allowed room (must NOT be counted for guest).
    let pre_cutoff = db
        .messages()
        .append(
            NewMessage {
                room: allowed_id,
                author: Author::User,
                text: "Pre-cutoff secret pin".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    db.pinned_messages().pin(pre_cutoff.id, now).await.unwrap();

    // Invite guest with sharePastMessages: false.
    let invite = app
        .call(
            Call::post(&format!("/api/rooms/{}/members", allowed_id.get()))
                .token(&session)
                .json(&json!({
                    "agentId": guest.id.as_str(),
                    "mode": "mention",
                    "sharePastMessages": false
                })),
        )
        .await;
    assert_eq!(invite.status, 200, "{}", invite.text);

    // Seed disallowed room brief, context, pin, and notification prefs.
    db.rooms()
        .set_group_brief(
            disallowed_id,
            Some("OWNER_ONLY_BRIEF_SECRET"),
            Some("owner"),
        )
        .await
        .unwrap();
    db.room_context()
        .upsert(&RoomContextSnapshot {
            room: disallowed_id,
            used_tokens: 99_999,
            max_tokens: 200_000,
            percent: 50,
            input_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            model: Some("secret-model".to_owned()),
            estimated: false,
            compacted_at: None,
            updated_at: now,
        })
        .await
        .unwrap();
    let hidden_pin = db
        .messages()
        .append(
            NewMessage {
                room: disallowed_id,
                author: Author::User,
                text: "Hidden pin".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    db.pinned_messages().pin(hidden_pin.id, now).await.unwrap();
    db.room_notifications()
        .upsert(
            disallowed_id,
            &RoomNotificationPrefs {
                mode: CoreNotificationMode::Muted,
                ..RoomNotificationPrefs::default()
            },
            now,
        )
        .await
        .unwrap();

    let scoped_ans = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!(
                    "since=0&includeSummaries=true&asAgent={}",
                    guest.id.as_str()
                ))
                .token(&session),
        )
        .await;
    assert_eq!(scoped_ans.status, 200, "{}", scoped_ans.text);
    assert!(
        !scoped_ans.text.contains("OWNER_ONLY_BRIEF_SECRET"),
        "scoped summary leaked disallowed brief"
    );
    assert!(
        !scoped_ans.text.contains("secret-personal-agent"),
        "scoped summary leaked disallowed agent"
    );

    let env: SyncResponse = scoped_ans.read_as();
    assert!(
        env.agent_summaries
            .iter()
            .all(|a| a.agent_id.as_str() != "secret-personal-agent")
    );
    assert!(
        env.agent_summaries
            .iter()
            .any(|a| a.agent_id.as_str() == guest.id.as_str())
    );
    let allowed_key = allowed_id.get().to_string();
    let disallowed_key = disallowed_id.get().to_string();
    assert!(
        env.group_summaries
            .iter()
            .any(|g| g.room_id.get() == allowed_id.get())
    );
    assert!(
        env.group_summaries
            .iter()
            .all(|g| g.room_id.get() != disallowed_id.get())
    );
    assert!(!env.room_contexts.contains_key(&disallowed_key));
    assert!(!env.room_notifications.contains_key(&disallowed_key));
    assert!(!env.pinned_counts.contains_key(&disallowed_key));
    assert!(
        !env.pinned_counts.contains_key(&allowed_key),
        "pre-cutoff pinned message must not be counted for guest"
    );
}

#[tokio::test]
async fn sync_static_zstd_dict_negotiation_fallback_and_vary_headers() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    for i in 0..4 {
        db.messages()
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: format!("Summary updated for review cycle {i}."),
                    reply_to: None,
                },
                now + jiff::SignedDuration::from_secs(i),
            )
            .await
            .unwrap();
    }

    let expected_vary = "accept-encoding, x-opensecond-zstd-dict";

    // 1. Accept-Encoding: zstd + X-OpenSecond-Zstd-Dict: v1 -> dict-compressed response.
    let dict_resp = app
        .send(
            Request::get("/api/sync?since=0&includeSummaries=true")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .header("accept-encoding", "zstd")
                .header(opensecond_api::headers::OPENSECOND_ZSTD_DICT, "v1")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(dict_resp.status(), StatusCode::OK);
    assert_eq!(
        dict_resp
            .headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("zstd")
    );
    assert_eq!(
        dict_resp
            .headers()
            .get(opensecond_api::headers::OPENSECOND_ZSTD_DICT)
            .and_then(|v| v.to_str().ok()),
        Some("v1")
    );
    assert_eq!(
        dict_resp
            .headers()
            .get("vary")
            .and_then(|v| v.to_str().ok()),
        Some(expected_vary)
    );
    let etag = dict_resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_owned();
    let dict_bytes = dict_resp.into_body().collect().await.unwrap().to_bytes();
    assert!(
        zstd::stream::decode_all(&dict_bytes[..]).is_err(),
        "dict response must require dictionary v1"
    );
    let dict_decoded = opensecond_server::services::sync_dict::decompress_with_dict_v1(&dict_bytes)
        .expect("decode with dict v1");
    let dict_env: SyncResponse = serde_json::from_slice(&dict_decoded).unwrap();

    // 2. Accept-Encoding: zstd ONLY -> plain zstd, no dict header.
    let plain_resp = app
        .send(
            Request::get("/api/sync?since=0&includeSummaries=true")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .header("accept-encoding", "zstd")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(plain_resp.status(), StatusCode::OK);
    assert_eq!(
        plain_resp
            .headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("zstd")
    );
    assert!(
        plain_resp
            .headers()
            .get(opensecond_api::headers::OPENSECOND_ZSTD_DICT)
            .is_none()
    );
    assert_eq!(
        plain_resp
            .headers()
            .get("vary")
            .and_then(|v| v.to_str().ok()),
        Some(expected_vary)
    );
    let plain_bytes = plain_resp.into_body().collect().await.unwrap().to_bytes();
    let plain_decoded = zstd::stream::decode_all(&plain_bytes[..]).unwrap();
    let plain_env: SyncResponse = serde_json::from_slice(&plain_decoded).unwrap();
    assert_eq!(plain_env.seq, dict_env.seq);
    assert!(
        dict_bytes.len() < plain_bytes.len(),
        "expected dict zstd ({}) < plain zstd ({})",
        dict_bytes.len(),
        plain_bytes.len()
    );

    // 3. Unsupported dict version (v2) -> plain zstd fallback.
    let v2_resp = app
        .send(
            Request::get("/api/sync?since=0&includeSummaries=true")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .header("accept-encoding", "zstd")
                .header(opensecond_api::headers::OPENSECOND_ZSTD_DICT, "v2")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(v2_resp.status(), StatusCode::OK);
    assert_eq!(
        v2_resp
            .headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("zstd")
    );
    assert!(
        v2_resp
            .headers()
            .get(opensecond_api::headers::OPENSECOND_ZSTD_DICT)
            .is_none()
    );

    // 4. Accept-Encoding: gzip + X-OpenSecond-Zstd-Dict: v1 -> gzip without dict header.
    let gzip_resp = app
        .send(
            Request::get("/api/sync?since=0&includeSummaries=true")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .header("accept-encoding", "gzip")
                .header(opensecond_api::headers::OPENSECOND_ZSTD_DICT, "v1")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(gzip_resp.status(), StatusCode::OK);
    assert_eq!(
        gzip_resp
            .headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("gzip")
    );
    assert!(
        gzip_resp
            .headers()
            .get(opensecond_api::headers::OPENSECOND_ZSTD_DICT)
            .is_none()
    );
    assert_eq!(
        gzip_resp
            .headers()
            .get("vary")
            .and_then(|v| v.to_str().ok()),
        Some(expected_vary)
    );

    // 5. Accept-Encoding: identity + X-OpenSecond-Zstd-Dict: v1 -> uncompressed identity.
    let id_resp = app
        .send(
            Request::get("/api/sync?since=0&includeSummaries=true")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .header("accept-encoding", "identity")
                .header(opensecond_api::headers::OPENSECOND_ZSTD_DICT, "v1")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(id_resp.status(), StatusCode::OK);
    assert!(id_resp.headers().get("content-encoding").is_none());
    assert!(
        id_resp
            .headers()
            .get(opensecond_api::headers::OPENSECOND_ZSTD_DICT)
            .is_none()
    );
    assert_eq!(
        id_resp.headers().get("vary").and_then(|v| v.to_str().ok()),
        Some(expected_vary)
    );

    // 6. 304 Not Modified also carries Vary: accept-encoding, x-opensecond-zstd-dict.
    let nm_resp = app
        .send(
            Request::get("/api/sync?since=0&includeSummaries=true")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .header("if-none-match", &etag)
                .header("accept-encoding", "zstd")
                .header(opensecond_api::headers::OPENSECOND_ZSTD_DICT, "v1")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(nm_resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(
        nm_resp.headers().get("vary").and_then(|v| v.to_str().ok()),
        Some(expected_vary)
    );
}

#[tokio::test]
async fn sync_reports_real_unread_matching_state_and_delta_includes_message_rooms() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    let active_room = db
        .rooms()
        .create("Unread Active", app.clock_now())
        .await
        .unwrap();
    let archived_room = db
        .rooms()
        .create("Unread Archived", app.clock_now())
        .await
        .unwrap();
    db.rooms()
        .set_archived(archived_room.id, Some(app.clock_now()))
        .await
        .unwrap();

    for idx in 0..3 {
        db.messages()
            .append_attributed(
                NewMessage {
                    room: active_room.id,
                    author: Author::Assistant,
                    text: format!("unread-{idx}"),
                    reply_to: None,
                },
                Some(&AgentId::MAIN),
                0,
                None,
                app.clock_now(),
            )
            .await
            .unwrap();
    }
    db.messages()
        .append_attributed(
            NewMessage {
                room: archived_room.id,
                author: Author::Assistant,
                text: "archived-reply".to_owned(),
                reply_to: None,
            },
            Some(&AgentId::MAIN),
            0,
            None,
            app.clock_now(),
        )
        .await
        .unwrap();

    // Bootstrap /api/sync matches /api/state unread counts (including archived rooms reporting 0).
    let state: opensecond_api::state::State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let boot: SyncResponse = app
        .call(Call::get(paths::SYNC).query("since=0").token(&session))
        .await
        .read_as();

    let state_active = state
        .rooms
        .iter()
        .find(|r| r.id.get() == active_room.id.get())
        .unwrap();
    let sync_active = boot
        .rooms
        .iter()
        .find(|r| r.id.get() == active_room.id.get())
        .unwrap();
    let sync_archived = boot
        .rooms
        .iter()
        .find(|r| r.id.get() == archived_room.id.get())
        .unwrap();
    assert_eq!(state_active.unread, 3);
    assert_eq!(sync_active.unread, state_active.unread);
    assert_eq!(sync_archived.unread, 0);

    // Appending a new assistant message (without explicit room mutation) updates rooms[].unread in delta sync.
    db.messages()
        .append_attributed(
            NewMessage {
                room: active_room.id,
                author: Author::Assistant,
                text: "unread-delta".to_owned(),
                reply_to: None,
            },
            Some(&AgentId::MAIN),
            0,
            None,
            app.clock_now(),
        )
        .await
        .unwrap();
    let delta: SyncResponse = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!("since={}", boot.seq))
                .token(&session),
        )
        .await
        .read_as();
    let delta_active = delta
        .rooms
        .iter()
        .find(|r| r.id.get() == active_room.id.get())
        .expect("delta sync must include room row when a new message arrives");
    assert_eq!(delta_active.unread, 4);
}

#[tokio::test]
async fn post_talk_advances_seen_through_and_publishes_room_updated_before_reply() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    let room = db
        .rooms()
        .create("Talk Seen", app.clock_now())
        .await
        .unwrap();
    let old_msg = db
        .messages()
        .append_attributed(
            NewMessage {
                room: room.id,
                author: Author::Assistant,
                text: "old-1".to_owned(),
                reply_to: None,
            },
            Some(&AgentId::MAIN),
            0,
            None,
            app.clock_now(),
        )
        .await
        .unwrap();
    assert_eq!(db.messages().count_unread(room.id, None).await.unwrap(), 1);

    // Open Home SSE before sending so we observe live event ordering.
    let sse_resp = app
        .send(
            Request::get("/api/live?v=5&scope=home")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(sse_resp.status(), StatusCode::OK);
    let mut sse_body = sse_resp.into_body();

    app.assistant.answers(&[], Some("new-reply"));
    let talk_res = app
        .call(Call::post(paths::TALK).token(&session).json(&json!({
            "room": room.id.get(),
            "text": "I read it",
        })))
        .await;
    assert_eq!(talk_res.status, 200, "{}", talk_res.text);
    let talk_reply: TalkReply = talk_res.read_as();
    let user_msg_id = talk_reply.id.unwrap();
    app.settle().await;

    let frames = read_sse_frames_until(&mut sse_body, |frames| {
        let saw_cleared = frames.iter().any(|f| {
            f.event.as_deref() == Some("room_updated")
                && serde_json::from_str::<Value>(&f.data).is_ok_and(|v| {
                    v.get("roomId").and_then(Value::as_i64) == Some(room.id.get())
                        && v.get("room")
                            .and_then(|r| r.get("unread"))
                            .and_then(Value::as_u64)
                            == Some(0)
                })
        });
        let saw_reply = frames
            .iter()
            .any(|f| f.event.as_deref() == Some("chat_message") && f.data.contains("new-reply"));
        saw_cleared && saw_reply
    })
    .await;

    let clear_pos = frames
        .iter()
        .position(|f| {
            f.event.as_deref() == Some("room_updated")
                && serde_json::from_str::<Value>(&f.data).is_ok_and(|v| {
                    v.get("roomId").and_then(Value::as_i64) == Some(room.id.get())
                        && v.get("room")
                            .and_then(|r| r.get("unread"))
                            .and_then(Value::as_u64)
                            == Some(0)
                })
        })
        .expect("expected live room_updated clearing unread to 0");
    let reply_pos = frames
        .iter()
        .position(|f| f.event.as_deref() == Some("chat_message") && f.data.contains("new-reply"))
        .expect("expected assistant reply chat_message");
    assert!(
        clear_pos < reply_pos,
        "room_updated(unread=0) must be published before assistant reply"
    );

    let stored_room = db.rooms().get(room.id).await.unwrap().unwrap();
    assert!(stored_room.seen_through.unwrap().get() >= user_msg_id.get());
    assert!(stored_room.seen_through.unwrap().get() > old_msg.id.get());

    // Only the new assistant reply after the owner's message is unread (1, not 2).
    let state: opensecond_api::state::State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let sync: SyncResponse = app
        .call(Call::get(paths::SYNC).query("since=0").token(&session))
        .await
        .read_as();
    assert_eq!(
        state
            .rooms
            .iter()
            .find(|r| r.id.get() == room.id.get())
            .unwrap()
            .unread,
        1
    );
    assert_eq!(
        sync.rooms
            .iter()
            .find(|r| r.id.get() == room.id.get())
            .unwrap()
            .unread,
        1
    );
}

#[tokio::test]
async fn post_seen_clears_unread_advances_sync_delta_and_publishes_home_sse() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    let room = db
        .rooms()
        .create("Seen Live", app.clock_now())
        .await
        .unwrap();
    db.messages()
        .append_attributed(
            NewMessage {
                room: room.id,
                author: Author::Assistant,
                text: "msg-1".to_owned(),
                reply_to: None,
            },
            Some(&AgentId::MAIN),
            0,
            None,
            app.clock_now(),
        )
        .await
        .unwrap();
    db.messages()
        .append_attributed(
            NewMessage {
                room: room.id,
                author: Author::Assistant,
                text: "msg-2".to_owned(),
                reply_to: None,
            },
            Some(&AgentId::MAIN),
            0,
            None,
            app.clock_now(),
        )
        .await
        .unwrap();

    let boot: SyncResponse = app
        .call(Call::get(paths::SYNC).query("since=0").token(&session))
        .await
        .read_as();
    assert_eq!(
        boot.rooms
            .iter()
            .find(|r| r.id.get() == room.id.get())
            .unwrap()
            .unread,
        2
    );

    let sse_resp = app
        .send(
            Request::get("/api/live?v=5&scope=home")
                .header(
                    "authorization",
                    format!("Bearer {}", session.tokens.access.as_str()),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(sse_resp.status(), StatusCode::OK);
    let mut sse_body = sse_resp.into_body();

    let seen_res = app
        .call(Call::post("/api/seen").token(&session).json(&json!({
            "room": room.id.get(),
        })))
        .await;
    assert_eq!(seen_res.status, 200, "{}", seen_res.text);

    let frames = read_sse_frames_until(&mut sse_body, |frames| {
        frames.iter().any(|f| {
            f.event.as_deref() == Some("room_updated")
                && serde_json::from_str::<Value>(&f.data).is_ok_and(|v| {
                    v.get("roomId").and_then(Value::as_i64) == Some(room.id.get())
                        && v.get("room")
                            .and_then(|r| r.get("unread"))
                            .and_then(Value::as_u64)
                            == Some(0)
                })
        })
    })
    .await;
    assert!(
        frames.iter().any(|f| {
            f.event.as_deref() == Some("room_updated")
                && serde_json::from_str::<Value>(&f.data).is_ok_and(|v| {
                    v.get("roomId").and_then(Value::as_i64) == Some(room.id.get())
                        && v.get("room")
                            .and_then(|r| r.get("unread"))
                            .and_then(Value::as_u64)
                            == Some(0)
                })
        }),
        "POST /api/seen must publish room_updated with unread=0 on Home SSE"
    );

    let delta: SyncResponse = app
        .call(
            Call::get(paths::SYNC)
                .query(&format!("since={}", boot.seq))
                .token(&session),
        )
        .await
        .read_as();
    assert!(delta.seq > boot.seq);
    assert_eq!(
        delta
            .rooms
            .iter()
            .find(|r| r.id.get() == room.id.get())
            .expect("delta sync must include cleared room")
            .unread,
        0
    );
}
