//! Integration tests for the canonical `/api/threads/*` HTTP API and legacy compatibility
//! adapters (`/api/tasks/*`, `/api/runner/sessions/*`).
#![expect(
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "comprehensive end-to-end coverage across 200/400/401/403/404 status codes"
)]

use opensecond_api::canonical_threads::{SendThreadMessageReply, ThreadDetail, ThreadListResponse};
use opensecond_api::compat::FEATURE_CANONICAL_THREADS;
use opensecond_api::execution::{ExecutionActivity, ThreadStatus};
use opensecond_api::paths;
use opensecond_api::scopes::ScopeView;
use opensecond_api::state::State;
use opensecond_core::SpaceId;
use opensecond_db::{Database, NewSpace};
use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
pub(crate) async fn canonical_threads_cover_crud_messages_work_and_rebac() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // 401 without signed-in device on all mutating endpoints.
    assert_eq!(
        app.call(Call::post(paths::THREADS).json(&json!({ "title": "Unauth" })))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::patch("/api/threads/1").json(&json!({ "title": "Unauth" })))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::post("/api/threads/1/messages").json(&json!({ "text": "hi" })))
            .await
            .status,
        401
    );

    // Create a primary Channel in Personal Space (1) and a separate Channel in a new Space (2).
    let chan_a_res = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "Engineering", "visibility": "private" })),
        )
        .await;
    assert_eq!(chan_a_res.status, 200, "{}", chan_a_res.text);
    let chan_a: ScopeView = chan_a_res.read_as();

    let db = Database::connect(&app.url).await.unwrap();
    let other_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "External".to_owned(),
                ..NewSpace::default()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let chan_b_res = app
        .call(Call::post(paths::CHANNELS).token(&session).json(
            &json!({ "name": "Partner", "visibility": "private", "spaceId": other_space.id.get() }),
        ))
        .await;
    assert_eq!(chan_b_res.status, 200, "{}", chan_b_res.text);
    let chan_b: ScopeView = chan_b_res.read_as();

    // 400 invalid query filter & invalid caller scope header & invalid create body.
    assert_eq!(
        app.call(
            Call::get(paths::THREADS)
                .query("status=not_a_status")
                .token(&session),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(paths::THREADS)
                .token(&session)
                .json(&json!({ "title": "" })),
        )
        .await
        .status,
        400
    );
    // Ongoing channel id rejected by GET/PATCH/POST/PATCH-work.
    assert_eq!(
        app.call(Call::get(&paths::thread(&chan_a.room.get().to_string())).token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::thread(&chan_a.room.get().to_string()))
                .token(&session)
                .json(&json!({ "title": "Nope" })),
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_messages(&chan_a.room.get().to_string()))
                .token(&session)
                .json(&json!({ "text": "Nope" })),
        )
        .await
        .status,
        400
    );

    // 403 Space/Channel mismatch on list & create.
    assert_eq!(
        app.call(
            Call::get(paths::THREADS)
                .query(&format!(
                    "spaceId={}&channelId={}",
                    other_space.id.get(),
                    chan_a.room.get()
                ))
                .token(&session),
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(Call::post(paths::THREADS).token(&session).json(&json!({
            "title": "Mismatch",
            "channelId": chan_a.room.get(),
            "spaceId": other_space.id.get()
        })),)
            .await
            .status,
        403
    );

    // 404 missing channel on create, missing thread on GET/PATCH/POST/PATCH-work.
    assert_eq!(
        app.call(
            Call::post(paths::THREADS)
                .token(&session)
                .json(&json!({ "title": "Orphan", "channelId": 999_999 })),
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(Call::get("/api/threads/999999").token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(
            Call::patch("/api/threads/999999")
                .token(&session)
                .json(&json!({ "title": "Missing" })),
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post("/api/threads/999999/messages")
                .token(&session)
                .json(&json!({ "text": "Missing" })),
        )
        .await
        .status,
        404
    );

    // 200 create canonical pure Core bounded thread anchored to Channel A.
    let create_res = app
        .call(Call::post(paths::THREADS).token(&session).json(&json!({
            "title": "Converge thread API",
            "channelId": chan_a.room.get(),
            "start": false
        })))
        .await;
    assert_eq!(create_res.status, 200, "{}", create_res.text);
    let created: ThreadDetail = create_res.read_as();
    assert_eq!(created.summary.channel_id, chan_a.room);
    assert_eq!(created.summary.space_id, SpaceId::PERSONAL.get());
    assert_eq!(created.summary.status, ThreadStatus::Active);
    assert_eq!(created.summary.activity, ExecutionActivity::Idle);
    assert_eq!(
        created.summary.handle,
        format!("thread-{}", created.summary.id.get())
    );
    assert!(created.summary.work.is_none());

    let tid = created.summary.id.get().to_string();

    // GET /api/threads/{id} resolves numeric id and thread-<id> handle.
    for alias in [tid.clone(), format!("thread-{tid}")] {
        let res = app
            .call(Call::get(&paths::thread(&alias)).token(&session))
            .await;
        assert_eq!(res.status, 200, "alias {alias}: {}", res.text);
        let detail: ThreadDetail = res.read_as();
        assert_eq!(detail.summary.id, created.summary.id);
    }

    // 304 Not Modified when If-None-Match matches the thread detail ETag.
    let detail_res = app
        .call(Call::get(&paths::thread(&tid)).token(&session))
        .await;
    assert_eq!(detail_res.status, 200, "{}", detail_res.text);
    let etag = detail_res.header("etag").to_owned();
    let not_mod = app
        .call(
            Call::get(&paths::thread(&tid))
                .token(&session)
                .header(opensecond_api::headers::IF_NONE_MATCH, &etag),
        )
        .await;
    assert_eq!(not_mod.status, 304, "{}", not_mod.text);
    assert_eq!(not_mod.text, "");

    // 403 cross-Space containment via x-opensecond-scope header.
    let other_scope = chan_b.room.get().to_string();
    assert_eq!(
        app.call(
            Call::get(&paths::thread(&tid))
                .token(&session)
                .header("x-opensecond-scope", &other_scope),
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::thread(&tid))
                .token(&session)
                .header("x-opensecond-scope", &other_scope)
                .json(&json!({ "title": "Blocked" })),
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(&paths::thread_messages(&tid))
                .token(&session)
                .header("x-opensecond-scope", &other_scope)
                .json(&json!({ "text": "Blocked" })),
        )
        .await
        .status,
        403
    );

    // 200 list threads filtered by channel/status/query.
    let list_res = app
        .call(
            Call::get(paths::THREADS)
                .query(&format!(
                    "channelId={}&status=active&q=converge",
                    chan_a.room.get()
                ))
                .token(&session),
        )
        .await;
    assert_eq!(list_res.status, 200, "{}", list_res.text);
    let listed: ThreadListResponse = list_res.read_as();
    assert_eq!(listed.total, 1);
    assert_eq!(listed.threads[0].id, created.summary.id);

    // 200 send message into Core bounded thread via room_turn.
    let steer_res = app
        .call(
            Call::post(&paths::thread_messages(&tid))
                .token(&session)
                .json(&json!({ "text": "Check status and share updates" })),
        )
        .await;
    assert_eq!(steer_res.status, 200, "{}", steer_res.text);
    let steered: SendThreadMessageReply = steer_res.read_as();
    assert!(steered.ok);
    assert_eq!(steered.thread_id, Some(created.summary.id));
    assert_eq!(steered.delivery, "room_turn");

    // Second pure Core bounded thread routes via room_turn seamlessly.
    let chat_created: ThreadDetail = app
        .call(Call::post(paths::THREADS).token(&session).json(&json!({
            "title": "Quick channel chat",
            "channelId": chan_a.room.get(),
            "start": false
        })))
        .await
        .read_as();
    let chat_tid = chat_created.summary.id.get().to_string();
    let chat_msg_res = app
        .call(
            Call::post(&paths::thread_messages(&chat_tid))
                .token(&session)
                .json(&json!({ "text": "Let us discuss options" })),
        )
        .await;
    assert_eq!(chat_msg_res.status, 200, "{}", chat_msg_res.text);
    let chat_sent: SendThreadMessageReply = chat_msg_res.read_as();
    assert!(chat_sent.ok);
    assert_eq!(chat_sent.thread_id, Some(chat_created.summary.id));
    assert_eq!(chat_sent.delivery, "room_turn");

    // 200 update thread title, pin, and status transitions.
    let patch_res = app
        .call(
            Call::patch(&paths::thread(&tid))
                .token(&session)
                .json(&json!({
                    "title": "Converge thread API v2",
                    "pinned": true,
                    "status": "done"
                })),
        )
        .await;
    assert_eq!(patch_res.status, 200, "{}", patch_res.text);
    let patched: ThreadDetail = patch_res.read_as();
    assert_eq!(patched.summary.title, "Converge thread API v2");
    assert!(patched.summary.pinned);
    assert_eq!(patched.summary.status, ThreadStatus::Done);

    // Reopen to active.
    let reopen_res = app
        .call(
            Call::patch(&paths::thread(&tid))
                .token(&session)
                .json(&json!({ "status": "active" })),
        )
        .await;
    assert_eq!(reopen_res.status, 200, "{}", reopen_res.text);
    assert_eq!(
        reopen_res.read_as::<ThreadDetail>().summary.status,
        ThreadStatus::Active
    );

    // Archive hides thread from default list unless includeArchived=true.
    let arch_res = app
        .call(
            Call::patch(&paths::thread(&tid))
                .token(&session)
                .json(&json!({ "status": "archived" })),
        )
        .await;
    assert_eq!(arch_res.status, 200, "{}", arch_res.text);
    assert_eq!(
        arch_res.read_as::<ThreadDetail>().summary.status,
        ThreadStatus::Archived
    );
    let hidden_list: ThreadListResponse = app
        .call(
            Call::get(paths::THREADS)
                .query(&format!("channelId={}", chan_a.room.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(hidden_list.total, 1);
    assert!(
        hidden_list
            .threads
            .iter()
            .all(|t| t.id != created.summary.id)
    );
    let with_arch: ThreadListResponse = app
        .call(
            Call::get(paths::THREADS)
                .query(&format!(
                    "channelId={}&includeArchived=true",
                    chan_a.room.get()
                ))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(with_arch.total, 2);
    assert!(with_arch.threads.iter().any(|t| t.id == created.summary.id));

    // /api/state advertises the canonical_threads compat feature and canonical execution fields.
    let needs_you_res = app
        .call(
            Call::patch(&paths::thread(&chat_tid))
                .token(&session)
                .json(&json!({ "status": "needs_you" })),
        )
        .await;
    assert_eq!(needs_you_res.status, 200, "{}", needs_you_res.text);
    let state_res = app.call(Call::get(paths::STATE).token(&session)).await;
    assert_eq!(state_res.status, 200);
    let state: State = state_res.read_as();
    assert!(
        state
            .features
            .iter()
            .any(|f| f == FEATURE_CANONICAL_THREADS)
    );
    let exec = state
        .executions
        .iter()
        .find(|e| e.thread_id == Some(chat_created.summary.id))
        .expect("canonical execution entry present for waiting thread");
    assert_eq!(exec.thread_status, Some(ThreadStatus::NeedsYou));
    assert_eq!(
        exec.execution_activity,
        Some(ExecutionActivity::WaitingInput)
    );
}

#[tokio::test]
pub(crate) async fn canonical_threads_require_auth_when_enforced() {
    let app = TestApp::new().await;
    assert_eq!(app.call(Call::get(paths::THREADS)).await.status, 401);
    assert_eq!(app.call(Call::get("/api/threads/1")).await.status, 401);
}

#[tokio::test]
pub(crate) async fn thread_reply_route_supports_idempotent_client_id() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // 401 without a signed-in device.
    assert_eq!(
        app.call(Call::post("/api/threads/1/reply").json(&json!({ "text": "hi" })))
            .await
            .status,
        401
    );

    // 404 on unknown thread.
    assert_eq!(
        app.call(
            Call::post("/api/threads/999999/reply")
                .token(&session)
                .json(&json!({ "text": "hi" }))
        )
        .await
        .status,
        404
    );

    // Create a channel and bounded thread.
    let chan: ScopeView = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "reply-channel", "visibility": "private" })),
        )
        .await
        .read_as();
    let other_space = Database::connect(&app.url)
        .await
        .unwrap()
        .spaces()
        .create(
            &NewSpace {
                name: "OtherReplySpace".to_owned(),
                ..NewSpace::default()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let chan_other: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "other-reply-channel",
            "visibility": "private",
            "spaceId": other_space.id.get(),
        })))
        .await
        .read_as();
    let created: ThreadDetail = app
        .call(Call::post(paths::THREADS).token(&session).json(&json!({
            "channelId": chan.room.get(),
            "title": "Reply test thread",
        })))
        .await
        .read_as();
    let tid = created.summary.id.get();
    let reply_path = format!("/api/threads/{tid}/reply");

    // 400 on blank message without files.
    assert_eq!(
        app.call(
            Call::post(&reply_path)
                .token(&session)
                .json(&json!({ "text": "   " }))
        )
        .await
        .status,
        400
    );

    // 403 on cross-channel caller scope mismatch.
    assert_eq!(
        app.call(
            Call::post(&reply_path)
                .token(&session)
                .header("x-opensecond-scope", &chan_other.room.get().to_string())
                .json(&json!({ "text": "forbidden" }))
        )
        .await
        .status,
        403
    );

    // 200 idempotent clientId: retry returns the exact same messageId without duplicating.
    let db = Database::connect(&app.url).await.unwrap();
    let first_res = app
        .call(Call::post(&reply_path).token(&session).json(&json!({
            "text": "once only",
            "clientId": "reply-cid-1",
        })))
        .await;
    assert_eq!(first_res.status, 200, "{}", first_res.text);
    let first: SendThreadMessageReply = first_res.read_as();
    assert!(first.message_id.is_some());
    assert_eq!(first.client_id.as_deref(), Some("reply-cid-1"));

    let after_first = db
        .messages()
        .latest_page(opensecond_core::RoomId::new(tid), 50)
        .await
        .unwrap()
        .messages;
    let user_count_after_first = after_first
        .iter()
        .filter(|m| m.author == opensecond_core::message::Author::User)
        .count();
    assert_eq!(
        after_first
            .iter()
            .filter(|m| m.client_id.as_deref() == Some("reply-cid-1"))
            .count(),
        1
    );

    let retry_res = app
        .call(Call::post(&reply_path).token(&session).json(&json!({
            "text": "retry body",
            "clientId": "reply-cid-1",
        })))
        .await;
    assert_eq!(retry_res.status, 200, "{}", retry_res.text);
    let retry: SendThreadMessageReply = retry_res.read_as();
    assert_eq!(retry.message_id, first.message_id);
    assert_eq!(retry.client_id.as_deref(), Some("reply-cid-1"));
    assert!(!retry.started);

    let msgs = db
        .messages()
        .latest_page(opensecond_core::RoomId::new(tid), 50)
        .await
        .unwrap()
        .messages;
    let user_count_after_retry = msgs
        .iter()
        .filter(|m| m.author == opensecond_core::message::Author::User)
        .count();
    assert_eq!(user_count_after_retry, user_count_after_first);
    assert_eq!(
        msgs.iter()
            .filter(|m| m.client_id.as_deref() == Some("reply-cid-1"))
            .count(),
        1
    );
    assert_eq!(msgs.iter().filter(|m| m.text == "retry body").count(), 0);
}

#[tokio::test]
pub(crate) async fn thread_send_now_route_covers_documented_statuses() {
    use opensecond_api::canonical_threads::SendNowThreadReply;

    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // 401 without a signed-in device.
    assert_eq!(
        app.call(Call::post("/api/threads/1/send-now").json(&json!({})))
            .await
            .status,
        401
    );

    // 400 on invalid messageId body.
    assert_eq!(
        app.call(
            Call::post("/api/threads/1/send-now")
                .token(&session)
                .json(&json!({ "messageId": "bad" }))
        )
        .await
        .status,
        400
    );

    // 404 on unknown thread.
    assert_eq!(
        app.call(
            Call::post("/api/threads/999999/send-now")
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        404
    );

    let chan: ScopeView = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "sendnow-channel", "visibility": "private" })),
        )
        .await
        .read_as();
    let other_space = Database::connect(&app.url)
        .await
        .unwrap()
        .spaces()
        .create(
            &NewSpace {
                name: "OtherSendNowSpace".to_owned(),
                ..NewSpace::default()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let chan_other: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "other-sendnow-channel",
            "visibility": "private",
            "spaceId": other_space.id.get(),
        })))
        .await
        .read_as();
    let created: ThreadDetail = app
        .call(Call::post(paths::THREADS).token(&session).json(&json!({
            "channelId": chan.room.get(),
            "title": "Send now test thread",
        })))
        .await
        .read_as();
    let path = paths::thread_send_now(created.summary.id.get());

    // 403 on cross-space caller scope mismatch.
    assert_eq!(
        app.call(
            Call::post(&path)
                .token(&session)
                .header("x-opensecond-scope", &chan_other.room.get().to_string())
                .json(&json!({}))
        )
        .await
        .status,
        403
    );

    // 200 idempotent no-op when nothing is queued.
    let res = app
        .call(Call::post(&path).token(&session).json(&json!({})))
        .await;
    assert_eq!(res.status, 200, "{}", res.text);
    let reply: SendNowThreadReply = res.read_as();
    assert!(reply.ok);
    assert!(!reply.interrupted);
    assert!(!reply.delivered);
}

#[tokio::test]
pub(crate) async fn state_and_sync_reflect_new_thread_metadata_and_room_event() {
    use opensecond_api::room_target::{PinnedTarget, RoomTarget};
    use opensecond_api::sync::SyncResponse;
    use opensecond_server::services::sync::SyncLiveEvent;

    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // Create a non-default Space with a pinned target and a channel inside it.
    let db = Database::connect(&app.url).await.unwrap();
    let space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Field".to_owned(),
                ..NewSpace::default()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    app.runners.on(&[("box", "Workbox", "tok")]);
    app.state
        .room_targets()
        .set_space_target(
            space.id,
            Some(RoomTarget::Pinned(PinnedTarget {
                machine: "box".into(),
                cwd: "/work/demo-app".to_owned(),
                worktree: false,
            })),
        )
        .await
        .unwrap();
    let chan: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "ops-channel",
            "visibility": "private",
            "spaceId": space.id.get(),
        })))
        .await
        .read_as();

    // Subscribe before POST /api/threads (without initialMessage) so we catch the room_updated event.
    let mut sse_rx = app.state.sync().subscribe();
    let create_res = app
        .call(Call::post(paths::THREADS).token(&session).json(&json!({
            "channelId": chan.room.get(),
            "title": "Check live wiring",
        })))
        .await;
    assert_eq!(create_res.status, 200, "{}", create_res.text);
    let created: ThreadDetail = create_res.read_as();
    let thread_id = created.summary.id;

    // Verify a RoomUpdated SSE event was published for the new thread room immediately.
    let mut saw_room_updated = false;
    while let Ok(event) =
        tokio::time::timeout(std::time::Duration::from_millis(200), sse_rx.recv()).await
    {
        let Ok(event) = event else {
            break;
        };
        if let SyncLiveEvent::RoomUpdated { space_id, payload } = event
            && payload.room_id == thread_id
        {
            assert!(!payload.deleted);
            assert_eq!(space_id, Some(space.id));
            let room = payload.room.expect("hydrated room row in RoomUpdated");
            assert_eq!(room.space, Some(space.id.get()));
            assert_eq!(room.kind.as_deref(), Some("bounded"));
            assert!(!room.device_is_cloud);
            assert_eq!(room.device_name.as_deref(), Some("Workbox"));
            assert_eq!(room.project_name.as_deref(), Some("demo-app"));
            saw_room_updated = true;
            break;
        }
    }
    assert!(
        saw_room_updated,
        "expected RoomUpdated SSE event for new thread room {thread_id:?}"
    );

    // Verify GET /api/sync sees the new thread room immediately.
    let sync_res = app.call(Call::get("/api/sync").token(&session)).await;
    assert_eq!(sync_res.status, 200, "{}", sync_res.text);
    let sync_boot: SyncResponse = sync_res.read_as();
    let sync_room = sync_boot
        .rooms
        .iter()
        .find(|r| r.id == thread_id)
        .expect("new thread room in /api/sync");
    assert_eq!(sync_room.space, Some(space.id.get()));
    assert!(!sync_room.device_is_cloud);
    assert_eq!(sync_room.device_name.as_deref(), Some("Workbox"));

    // Assign an agent to the thread, then verify GET /api/sync reflects assigned_agent_id and
    // settled=false (note: GET /api/state's state.rooms uses owners_rows, which excludes bounded
    // task-thread rooms).
    let assign_res = app
        .call(
            Call::post(&format!("/api/threads/{}/assign", thread_id.get()))
                .token(&session)
                .json(&json!({
                    "assigneeKind": "agent",
                    "assigneeAgentId": "main",
                })),
        )
        .await;
    assert_eq!(assign_res.status, 200, "{}", assign_res.text);

    let sync_assigned_res = app.call(Call::get("/api/sync").token(&session)).await;
    assert_eq!(sync_assigned_res.status, 200, "{}", sync_assigned_res.text);
    let sync_assigned: SyncResponse = sync_assigned_res.read_as();
    let sync_assigned_room = sync_assigned
        .rooms
        .iter()
        .find(|r| r.id == thread_id)
        .expect("assigned thread room in /api/sync");
    assert_eq!(
        sync_assigned_room
            .assigned_agent_id
            .as_ref()
            .map(opensecond_api::ids::ConfiguredAgentId::as_str),
        Some("main")
    );
    assert!(!sync_assigned_room.settled);

    // Hatch a specialist bot so we have a direct room in GET /api/state with a non-main bot.
    let hatched_res = app
        .call(
            Call::post("/api/agents/hatch")
                .token(&session)
                .json(&json!({
                    "prompt": "A bot that watches builds",
                    "roomId": opensecond_core::RoomId::MAIN.get(),
                })),
        )
        .await;
    assert_eq!(hatched_res.status, 201, "{}", hatched_res.text);
    let hatched_json = hatched_res.json();
    let dm_room_id = hatched_json["dmRoomId"].as_i64().expect("dmRoomId");
    let hatched_agent_id = hatched_json["agentId"]
        .as_str()
        .or_else(|| hatched_json["agent"]["id"].as_str())
        .expect("hatched agent id")
        .to_owned();

    // Verify GET /api/state enriches state.rooms AFTER with_scopes sets space, kind, and agents:
    // - chan inherits the Space target (device_name/device_is_cloud/project_name)
    // - dm_room gets assigned_agent_id populated for the hatched bot
    // - bounded task-thread room remains excluded from state.rooms (owners_rows contract)
    let state_res = app.call(Call::get(paths::STATE).token(&session)).await;
    assert_eq!(state_res.status, 200, "{}", state_res.text);
    let state: State = state_res.read_as();
    assert!(!state.rooms.iter().any(|r| r.id == thread_id));

    let chan_row = state
        .rooms
        .iter()
        .find(|r| r.id == chan.room)
        .expect("channel row in /api/state");
    assert_eq!(chan_row.space, Some(space.id.get()));
    assert!(!chan_row.device_is_cloud);
    assert_eq!(chan_row.device_name.as_deref(), Some("Workbox"));
    assert_eq!(chan_row.project_name.as_deref(), Some("demo-app"));
    assert!(!chan_row.settled);

    let dm_row = state
        .rooms
        .iter()
        .find(|r| r.id.get() == dm_room_id)
        .expect("hatched DM room in /api/state");
    assert_eq!(dm_row.kind.as_deref(), Some("direct"));
    assert_eq!(
        dm_row
            .assigned_agent_id
            .as_ref()
            .map(opensecond_api::ids::ConfiguredAgentId::as_str),
        Some(hatched_agent_id.as_str())
    );

    // Mark the thread done and verify GET /api/sync reports settled=true.
    let done_res = app
        .call(
            Call::patch(&paths::thread(&thread_id.get().to_string()))
                .token(&session)
                .json(&json!({ "status": "done" })),
        )
        .await;
    assert_eq!(done_res.status, 200, "{}", done_res.text);

    let sync_after_res = app.call(Call::get("/api/sync").token(&session)).await;
    assert_eq!(sync_after_res.status, 200, "{}", sync_after_res.text);
    let sync_after: SyncResponse = sync_after_res.read_as();
    let sync_room_after = sync_after
        .rooms
        .iter()
        .find(|r| r.id == thread_id)
        .expect("done thread room in /api/sync");
    assert!(sync_room_after.settled);
}

#[tokio::test]
pub(crate) async fn core_branch_track_scheduled_and_provenance_cover_statuses() {
    use opensecond_core::RoomId;
    use opensecond_core::message::{Author, NewMessage};

    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // GET /api/scheduled: 401 and 200.
    assert_eq!(app.call(Call::get(paths::SCHEDULED)).await.status, 401);
    assert_eq!(
        app.call(Call::get(paths::SCHEDULED).token(&session))
            .await
            .status,
        200
    );

    // POST /api/messages/{id}/branch: 401, 400, 404, 200.
    assert_eq!(
        app.call(Call::post("/api/messages/1/branch").json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post("/api/messages/0/branch")
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/messages/999999/branch")
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        404
    );
    let msg = app
        .state
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Branch this thread".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let branched = app
        .call(
            Call::post(&format!("/api/messages/{}/branch", msg.id.get()))
                .token(&session)
                .json(&json!({ "title": "Branched Core Thread" })),
        )
        .await;
    assert_eq!(branched.status, 200, "{}", branched.text);

    // POST /api/runner/sessions/r-{id}/track: 401, 400, 404.
    assert_eq!(
        app.call(Call::post("/api/runner/sessions/r-abc/track").json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post("/api/runner/sessions/r-abc/track")
                .token(&session)
                .json(&json!({ "room": "bad" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/runner/sessions/r-abc/track")
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        404
    );

    // POST /api/builds/provenance: 401, 400, 403, 200, 409.
    let valid_build = json!({
        "platform": "server",
        "repo": "acme/demo",
        "buildNumber": "build-1",
        "version": "1.0.0",
        "commitSha": "0123456789abcdef0123456789abcdef01234567",
        "publishedAt": "2026-12-30T02:00:00Z"
    });
    assert_eq!(
        app.call(Call::post(paths::BUILDS_PROVENANCE).json(&valid_build))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(paths::BUILDS_PROVENANCE)
                .token(&session)
                .json(&json!({ "platform": "server", "repo": "", "buildNumber": "b", "commitSha": "bad", "publishedAt": "not-a-ts" }))
        )
        .await
        .status,
        400
    );
    let exec_token = app.issue_room_token(RoomId::MAIN).await;
    assert_eq!(
        app.call(
            Call::post(paths::BUILDS_PROVENANCE)
                .header("authorization", &format!("Bearer {}", exec_token.as_str()))
                .json(&valid_build)
        )
        .await
        .status,
        403
    );
    assert_eq!(
        app.call(
            Call::post(paths::BUILDS_PROVENANCE)
                .token(&session)
                .json(&valid_build)
        )
        .await
        .status,
        200
    );
    let conflict_build = json!({
        "platform": "server",
        "repo": "acme/demo",
        "buildNumber": "build-1",
        "version": "1.0.0",
        "commitSha": "fedcba9876543210fedcba9876543210fedcba98",
        "publishedAt": "2026-12-30T02:01:00Z"
    });
    assert_eq!(
        app.call(
            Call::post(paths::BUILDS_PROVENANCE)
                .token(&session)
                .json(&conflict_build)
        )
        .await
        .status,
        409
    );
}

#[tokio::test]
pub(crate) async fn core_thread_assign_and_delegation_cover_statuses() {
    use opensecond_core::agents::AgentId;

    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let thread: ThreadDetail = app
        .call(Call::post(paths::THREADS).token(&session).json(&json!({
            "title": "Delegation root thread",
            "channelId": 1
        })))
        .await
        .read_as();
    let tid = thread.summary.id.get();

    // POST /api/threads/{id}/assign: 401, 400, 404, 200, 403.
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{tid}/assign"))
                .json(&json!({ "assigneeKind": "human" }))
        )
        .await
        .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post("/api/threads/1/assign")
                .token(&session)
                .json(&json!({ "assigneeKind": "human" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/threads/999999/assign")
                .token(&session)
                .json(&json!({ "assigneeKind": "human" }))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{tid}/assign"))
                .token(&session)
                .json(&json!({ "assigneeKind": "human" }))
        )
        .await
        .status,
        200
    );
    // Create a disabled specialist agent to cover 403 on assign & delegate.
    let created_agent = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "disabled-helper",
            "name": "DisabledHelper",
            "principal": "owner",
            "principalKind": "internal_specialist",
            "homeSpace": 1,
            "createDmRoom": true
        })))
        .await;
    assert!(created_agent.status == 200 || created_agent.status == 201);
    let created_agent_json = created_agent.json();
    let agent_id_str = created_agent_json["agent"]["id"]
        .as_str()
        .or_else(|| created_agent_json["id"].as_str())
        .unwrap()
        .to_owned();
    let _ = app
        .call(
            Call::patch(&format!("/api/agents/{agent_id_str}"))
                .token(&session)
                .json(&json!({ "enabled": false })),
        )
        .await;
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{tid}/assign"))
                .token(&session)
                .json(&json!({
                    "assigneeKind": "agent",
                    "assigneeAgentId": agent_id_str
                }))
        )
        .await
        .status,
        403
    );

    // Re-enable agent and create an active delegate child.
    let _ = app
        .call(
            Call::patch(&format!("/api/agents/{agent_id_str}"))
                .token(&session)
                .json(&json!({ "enabled": true })),
        )
        .await;
    let _ = app
        .call(
            Call::post(&format!("/api/threads/{tid}/assign"))
                .token(&session)
                .json(&json!({ "assigneeKind": "agent", "assigneeAgentId": "main" })),
        )
        .await;

    // POST /api/threads/{id}/delegate: 401, 400, 404, 422, 200, 409.
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{tid}/delegate")).json(&json!({ "children": [] }))
        )
        .await
        .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{tid}/delegate"))
                .token(&session)
                .json(&json!({ "children": [] }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/threads/999999/delegate")
                .token(&session)
                .json(&json!({
                    "children": [{ "title": "sub", "assigneeAgentId": "main", "brief": "do" }]
                }))
        )
        .await
        .status,
        404
    );
    // 403 disabled agent on delegate
    let disabled_agent = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "blocked-worker",
            "name": "BlockedWorker",
            "principal": "owner",
            "principalKind": "internal_specialist",
            "homeSpace": 1,
            "createDmRoom": true
        })))
        .await;
    let disabled_agent_json = disabled_agent.json();
    let blocked_id = disabled_agent_json["agent"]["id"]
        .as_str()
        .or_else(|| disabled_agent_json["id"].as_str())
        .unwrap()
        .to_owned();
    let _ = app
        .call(
            Call::patch(&format!("/api/agents/{blocked_id}"))
                .token(&session)
                .json(&json!({ "enabled": false })),
        )
        .await;
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{tid}/delegate"))
                .token(&session)
                .json(&json!({
                    "children": [{ "title": "sub", "assigneeAgentId": blocked_id, "brief": "do" }]
                }))
        )
        .await
        .status,
        403
    );
    // 422 excessive fan-out (> max batch size)
    let too_many: Vec<_> = (0..25)
        .map(|i| {
            json!({
                "title": format!("child-{i}"),
                "assigneeAgentId": agent_id_str,
                "brief": "go"
            })
        })
        .collect();
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{tid}/delegate"))
                .token(&session)
                .json(&json!({ "children": too_many }))
        )
        .await
        .status,
        422
    );
    // 200 delegate child
    let del_res = app
        .call(
            Call::post(&format!("/api/threads/{tid}/delegate"))
                .token(&session)
                .json(&json!({
                    "children": [{
                        "title": "Subtask A",
                        "assigneeAgentId": agent_id_str,
                        "brief": "do work"
                    }]
                })),
        )
        .await;
    assert_eq!(del_res.status, 200, "{}", del_res.text);
    let child_id = del_res.json()["children"][0]["threadId"].as_i64().unwrap();

    // 409 delegation cycle on assign (assigning child back to ancestor's active agent "main")
    let _ = AgentId::MAIN;
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{child_id}/assign"))
                .token(&session)
                .json(&json!({ "assigneeKind": "agent", "assigneeAgentId": "main" }))
        )
        .await
        .status,
        409
    );
    // 409 delegation cycle on delegate (child delegating back to "main" without allowReentry)
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{child_id}/delegate"))
                .token(&session)
                .json(&json!({
                    "children": [{ "title": "loop", "assigneeAgentId": "main", "brief": "cycle" }]
                }))
        )
        .await
        .status,
        409
    );

    // GET /api/threads/{id}/delegations: 401, 400, 404, 200.
    assert_eq!(
        app.call(Call::get(&format!("/api/threads/{tid}/delegations")))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::get("/api/threads/bad/delegations").token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::get("/api/threads/999999/delegations").token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(Call::get(&format!("/api/threads/{tid}/delegations")).token(&session))
            .await
            .status,
        200
    );

    // POST /api/threads/{id}/delegation/cancel: 401, 400, 404, 200.
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{child_id}/delegation/cancel")).json(&json!({}))
        )
        .await
        .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post("/api/threads/bad/delegation/cancel")
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post("/api/threads/999999/delegation/cancel")
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post(&format!("/api/threads/{child_id}/delegation/cancel"))
                .token(&session)
                .json(&json!({ "mode": "single" }))
        )
        .await
        .status,
        200
    );
}
