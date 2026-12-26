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
    assert_eq!(
        app.call(Call::patch("/api/threads/1/work").json(&json!({ "priority": 2 })))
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
    assert_eq!(
        app.call(
            Call::patch(&paths::thread_work(&chan_a.room.get().to_string()))
                .token(&session)
                .json(&json!({ "priority": 2 })),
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
    assert_eq!(
        app.call(
            Call::patch("/api/threads/999999/work")
                .token(&session)
                .json(&json!({ "priority": 1 })),
        )
        .await
        .status,
        404
    );

    // 200 create canonical thread anchored to Channel A with Work facet fields.
    let create_res = app
        .call(Call::post(paths::THREADS).token(&session).json(&json!({
            "title": "Converge thread API",
            "channelId": chan_a.room.get(),
            "brief": "Expose canonical thread endpoints",
            "priority": 2,
            "size": "M",
            "today": true,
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
    let work = created.summary.work.as_ref().expect("attached work facet");
    assert_eq!(work.priority, 2);
    assert_eq!(work.size.as_deref(), Some("M"));
    assert!(work.today);

    let tid = created.summary.id.get().to_string();
    let legacy_task_id = work.task_id.get();
    let legacy_key = work.key.clone();

    // GET /api/threads/{id} resolves numeric id, handle, task:<id>, and legacy key.
    for alias in [
        tid.clone(),
        format!("thread-{tid}"),
        format!("task:{legacy_task_id}"),
        legacy_key,
    ] {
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

    // Legacy /api/tasks/{id} still reads the same backing work item seamlessly.
    let legacy_res = app
        .call(Call::get(&format!("/api/tasks/{legacy_task_id}")).token(&session))
        .await;
    assert_eq!(legacy_res.status, 200, "{}", legacy_res.text);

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
    assert_eq!(
        app.call(
            Call::patch(&paths::thread_work(&tid))
                .token(&session)
                .header("x-opensecond-scope", &other_scope)
                .json(&json!({ "priority": 1 })),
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

    // 200 send message into thread seamlessly via server-side routing (worker steer vs room turn).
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
    assert_eq!(steered.delivery, "worker");

    // Thread without a brief routes via room_turn seamlessly.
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

    // 200 update thread title, pin, status transitions, and clear brief.
    let patch_res = app
        .call(
            Call::patch(&paths::thread(&tid))
                .token(&session)
                .json(&json!({
                    "title": "Converge thread API v2",
                    "pinned": true,
                    "status": "parked"
                })),
        )
        .await;
    assert_eq!(patch_res.status, 200, "{}", patch_res.text);
    let patched: ThreadDetail = patch_res.read_as();
    assert_eq!(patched.summary.title, "Converge thread API v2");
    assert!(patched.summary.pinned);
    assert_eq!(patched.summary.status, ThreadStatus::Parked);

    // 200 update work facet (priority, deadline, goal=null, progress/total/unit, brief=null, status=active).
    let work_res = app
        .call(
            Call::patch(&paths::thread_work(&tid))
                .token(&session)
                .json(&json!({
                    "priority": 1,
                    "deadline": "2027-01-15",
                    "hard": true,
                    "size": "L",
                    "progress": 3,
                    "total": 6,
                    "unit": "steps",
                    "brief": null,
                    "status": "active"
                })),
        )
        .await;
    assert_eq!(work_res.status, 200, "{}", work_res.text);
    let updated_work: ThreadDetail = work_res.read_as();
    let wf = updated_work.summary.work.as_ref().expect("work facet");
    assert_eq!(wf.priority, 1);
    assert_eq!(
        wf.deadline.as_ref().map(opensecond_api::time::Day::as_str),
        Some("2027-01-15")
    );
    assert!(wf.hard);
    assert_eq!(wf.size.as_deref(), Some("L"));
    assert_eq!(wf.progress, Some(3));
    assert_eq!(wf.total, Some(6));
    assert_eq!(wf.unit.as_deref(), Some("steps"));
    assert_eq!(wf.brief, None);
    assert_eq!(updated_work.summary.status, ThreadStatus::Active);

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
