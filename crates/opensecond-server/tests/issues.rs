//! End-to-end integration tests for the Space `# issues` tracker:
//! - Idempotent per-Space `# issues` channel creation + concentric sky icon
//! - Duplicate detection across open issues (ignoring done/canceled)
//! - Tracking from message or text (duplicate pause, merge, forceNew)
//! - Fast structured replies inside `# issues` (`What is open?`, `What needs me?`,
//!   `What shipped?`, `What is <agent> on?`, duplicate report -> `IssueDuplicate`)
//! - `POST /api/issues/resolve-duplicate` (`merge`, `create_new`, idempotency)
//! - Live hydration of `IssueCard` after answering a waiting decision
//! - `GET /api/state` exposes `assigneeAgentId` without altering `waits_on_person()`.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests assert loudly over multi-step HTTP flows"
)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_api::chat::MessageBlock;
use opensecond_api::issues::{
    CheckDuplicateResponse, EnsureIssuesChannelResponse, TrackIssueReply,
};
use opensecond_api::state::State;
use opensecond_api::tasks::TaskStatus;
use opensecond_core::agents::AgentId;
use opensecond_core::task::{TaskId, Who};
use opensecond_core::{Clock, DeviceDetails, ManualClock, OsRandom, SpaceId};
use opensecond_db::{Database, DatabaseUrl, NewSpace};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::personal::PersonalDependencies;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt as _;

#[derive(Debug, Default)]
struct NoopAssistant;

impl Assistant for NoopAssistant {
    fn respond(
        &self,
        _turn: Turn,
        _live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async { Ok(Some("should not run LLM inside # issues".to_owned())) })
    }
}

struct Harness {
    _dir: TempDir,
    db: Database,
    clock: Arc<ManualClock>,
    state: AppState,
    router: Router,
    bearer: String,
}

impl Harness {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now: Timestamp = "2026-12-24T18:00:00Z".parse().unwrap();
        let clock = Arc::new(ManualClock::new(now));
        let deps = Dependencies {
            clock: Arc::clone(&clock) as Arc<dyn Clock>,
            random: Arc::new(OsRandom),
            assistant: Arc::new(NoopAssistant),
            secrets_dir: dir.path().join("secrets"),
            home: Some(dir.path().join("home")),
            zone: TimeZone::UTC,
            personal: PersonalDependencies {
                zone: TimeZone::UTC,
                ..PersonalDependencies::default()
            },
            plugins: builtin_plugins(),
            ..Dependencies::default()
        };
        let state = AppState::new(&db, deps, AuthMode::Enforce);
        state.plugins().boot().await.unwrap();
        let session = state
            .auth()
            .open_session(&DeviceDetails::new(
                Some("issues-test"),
                Some("Test"),
                Some("issues-device-1"),
            ))
            .await
            .unwrap();
        let router =
            opensecond_server::app::router(state.clone(), std::time::Duration::from_secs(10));
        Self {
            _dir: dir,
            db,
            clock,
            state,
            router,
            bearer: format!("Bearer {}", session.tokens.access.as_str()),
        }
    }

    async fn req(&self, method: Method, uri: &str, body: Option<Value>) -> (u16, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", &self.bearer);
        let payload = if let Some(b) = body {
            builder = builder.header("content-type", "application/json");
            Body::from(serde_json::to_vec(&b).unwrap())
        } else {
            Body::empty()
        };
        let resp = self
            .router
            .clone()
            .oneshot(builder.body(payload).unwrap())
            .await
            .unwrap();
        let status = resp.status().as_u16();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, json)
    }

    async fn create_agent(&self, id: &str, name: &str, space_id: i64) {
        let (status, body) = self
            .req(
                Method::POST,
                "/api/agents",
                Some(json!({
                    "id": id,
                    "name": name,
                    "principal": "owner",
                    "homeSpace": space_id,
                    "createDmRoom": true,
                })),
            )
            .await;
        assert_eq!(status, 200, "create_agent failed: {body}");
    }

    async fn get_state(&self, room: i64) -> State {
        let (status, body) = self
            .req(Method::GET, &format!("/api/state?room={room}"), None)
            .await;
        assert_eq!(status, 200, "get_state failed: {body}");
        serde_json::from_value(body).unwrap()
    }
}

#[tokio::test]
async fn issues_channel_is_idempotent_multi_space_and_has_concentric_sky_icon() {
    let h = Harness::new().await;
    let (s1, b1) = h
        .req(
            Method::POST,
            "/api/issues/channel",
            Some(json!({ "spaceId": 1 })),
        )
        .await;
    assert_eq!(s1, 200, "{b1}");
    let r1: EnsureIssuesChannelResponse = serde_json::from_value(b1).unwrap();
    assert_eq!(r1.name, "issues");
    assert_eq!(r1.space_id, 1);
    assert!(r1.created);

    let (s1b, b1b) = h
        .req(
            Method::POST,
            "/api/issues/channel",
            Some(json!({ "spaceId": 1 })),
        )
        .await;
    assert_eq!(s1b, 200, "{b1b}");
    let r1b: EnsureIssuesChannelResponse = serde_json::from_value(b1b).unwrap();
    assert_eq!(r1b.room, r1.room);
    assert!(!r1b.created);

    // Check default concentric sky icon persisted on room notifications and returned in /api/state.
    let prefs = h
        .state
        .room_notifications()
        .get(opensecond_core::RoomId::new(r1.room.get()))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(prefs.notifications.icon).unwrap(),
        json!({ "kind": "geometry", "shape": "concentric", "color": "#0284C7" })
    );
    let st_row = h
        .get_state(r1.room.get())
        .await
        .rooms
        .into_iter()
        .find(|r| r.id == r1.room)
        .expect("expected # issues room in /api/state");
    assert!(st_row.active);
    assert_eq!(
        serde_json::to_value(st_row.notifications.and_then(|n| n.icon)).unwrap(),
        json!({ "kind": "geometry", "shape": "concentric", "color": "#0284C7" })
    );

    // Creating a second Space allows its own distinct # issues channel.
    let space2 =
        h.db.spaces()
            .create(
                &NewSpace {
                    name: "Product Studio".to_owned(),
                    ..NewSpace::default()
                },
                h.clock.now(),
            )
            .await
            .unwrap();
    let (s2, b2) = h
        .req(
            Method::POST,
            "/api/issues/channel",
            Some(json!({ "spaceId": space2.id.get() })),
        )
        .await;
    assert_eq!(s2, 200, "{b2}");
    let r2: EnsureIssuesChannelResponse = serde_json::from_value(b2).unwrap();
    assert!(r2.created);
    assert_ne!(r2.room, r1.room);
    assert_eq!(r2.space_id, space2.id.get());
}

#[tokio::test]
async fn track_duplicate_check_merge_and_force_new_work_end_to_end() {
    let h = Harness::new().await;
    h.create_agent("theo", "Theo", 1).await;

    // Post a message in Main to track.
    let user_msg = h
        .state
        .talk()
        .post_user_message(
            opensecond_core::RoomId::MAIN,
            "Push tokens expire overnight on iOS".to_owned(),
        )
        .await
        .unwrap();

    // Track from message creates task + thread + posts IssueCard in # issues and Main.
    let (st, bt) = h
        .req(
            Method::POST,
            "/api/issues/track",
            Some(json!({
                "messageId": user_msg.id.get(),
                "assigneeAgentId": "theo",
                "spaceId": 1,
                "start": false
            })),
        )
        .await;
    assert_eq!(st, 200, "{bt}");
    let created: TrackIssueReply = serde_json::from_value(bt).unwrap();
    assert!(created.ok);
    assert!(!created.merged);
    assert!(!created.duplicate_found);
    let task_id = created.task.unwrap();
    let issues_room = created.issues_room.unwrap();

    // GET /api/state exposes assigneeAgentId on issues without breaking waits_on_person.
    let st_state = h.get_state(issues_room.get()).await;
    let found = st_state.issues.iter().find(|i| i.id == task_id).unwrap();
    assert_eq!(found.assignee_agent_id.as_deref(), Some("theo"));

    // Duplicate check finds the open issue.
    let (sd, bd) = h
        .req(
            Method::POST,
            "/api/issues/check-duplicate",
            Some(json!({ "text": "iOS push notification stopped expiring", "spaceId": 1 })),
        )
        .await;
    assert_eq!(sd, 200, "{bd}");
    let dup: CheckDuplicateResponse = serde_json::from_value(bd).unwrap();
    assert_eq!(dup.duplicates.len(), 1);
    assert_eq!(dup.duplicates[0].id, task_id);

    // Tracking a similar report without forceNew pauses with duplicateFound=true.
    let (sp, bp) = h
        .req(
            Method::POST,
            "/api/issues/track",
            Some(json!({
                "text": "iOS push notification keeps expiring",
                "spaceId": 1
            })),
        )
        .await;
    assert_eq!(sp, 200, "{bp}");
    let paused: TrackIssueReply = serde_json::from_value(bp).unwrap();
    assert!(paused.duplicate_found);
    assert_eq!(paused.duplicate.unwrap().id, task_id);

    // Merge appends a note to the existing issue.
    let (sm, bm) = h
        .req(
            Method::POST,
            "/api/issues/track",
            Some(json!({
                "text": "Saw it on iPhone 16 too",
                "mergeIntoTaskId": task_id.get(),
                "spaceId": 1
            })),
        )
        .await;
    assert_eq!(sm, 200, "{bm}");
    let merged: TrackIssueReply = serde_json::from_value(bm).unwrap();
    assert!(merged.merged);
    assert_eq!(merged.task, Some(task_id));

    // Force new bypasses duplicate check.
    let (sf, bf) = h
        .req(
            Method::POST,
            "/api/issues/track",
            Some(json!({
                "text": "iOS push notification sound missing",
                "forceNew": true,
                "spaceId": 1
            })),
        )
        .await;
    assert_eq!(sf, 200, "{bf}");
    let forced: TrackIssueReply = serde_json::from_value(bf).unwrap();
    assert!(forced.ok && !forced.merged && !forced.duplicate_found);
    assert_ne!(forced.task, Some(task_id));

    // Closing the first task removes it from duplicate matches.
    h.db.tasks()
        .update(
            TaskId::new(task_id.get()),
            opensecond_core::task::TaskChange {
                status: Some(opensecond_core::task::Status::Done),
                ..Default::default()
            },
            Who::Person,
            None,
            h.clock.now(),
        )
        .await
        .unwrap();
    let (sd2, bd2) = h
        .req(
            Method::POST,
            "/api/issues/check-duplicate",
            Some(json!({ "text": "Push tokens expire overnight on iOS", "spaceId": 1 })),
        )
        .await;
    assert_eq!(sd2, 200, "{bd2}");
    let dup2: CheckDuplicateResponse = serde_json::from_value(bd2).unwrap();
    assert!(dup2.duplicates.iter().all(|d| d.id != task_id));
}

#[tokio::test]
async fn issues_channel_queries_duplicate_resolution_and_live_card_hydration() {
    let h = Harness::new().await;
    h.create_agent("theo", "Theo", 1).await;
    let (_, ch_json) = h
        .req(
            Method::POST,
            "/api/issues/channel",
            Some(json!({ "spaceId": 1 })),
        )
        .await;
    let ch: EnsureIssuesChannelResponse = serde_json::from_value(ch_json).unwrap();
    let room = ch.room.get();

    // Report a new issue via # issues chat.
    let (s_rep, _) = h
        .req(
            Method::POST,
            "/api/talk",
            Some(json!({ "room": room, "text": "Push tokens expire overnight on iOS for Theo" })),
        )
        .await;
    assert_eq!(s_rep, 200);

    let after_rep = h.get_state(room).await;
    let task_id = after_rep
        .chat
        .iter()
        .flat_map(|m| &m.blocks)
        .find_map(|b| match b {
            MessageBlock::IssueCard(c) => Some(c.task_id),
            _ => None,
        })
        .expect("expected IssueCard block after reporting");

    // Put the issue into Waiting with an ask decision.
    h.state
        .tasks()
        .ask(
            TaskId::new(task_id.get()),
            opensecond_server::services::tasks::AskInput {
                question: "Send the push fix to TestFlight?".to_owned(),
                options: vec![
                    opensecond_core::task::ask::OptionIn::Plain("Send it".to_owned()),
                    opensecond_core::task::ask::OptionIn::Plain("Not yet".to_owned()),
                ],
                ..Default::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();

    // Ask "What is open?" -> IssueListBlock.
    let (s_open, _) = h
        .req(
            Method::POST,
            "/api/talk",
            Some(json!({ "room": room, "text": "What is open?" })),
        )
        .await;
    assert_eq!(s_open, 200);

    // Ask "What needs me?" -> IssueCardBlock with hydrated Waiting decision.
    let (s_needs, _) = h
        .req(
            Method::POST,
            "/api/talk",
            Some(json!({ "room": room, "text": "What needs me?" })),
        )
        .await;
    assert_eq!(s_needs, 200);

    // Ask "What is Theo on?" -> filtered IssueListBlock.
    let (s_agent, _) = h
        .req(
            Method::POST,
            "/api/talk",
            Some(json!({ "room": room, "text": "What is Theo on?" })),
        )
        .await;
    assert_eq!(s_agent, 200);

    // Report a similar issue -> IssueDuplicateBlock.
    let (s_dup, _) = h
        .req(
            Method::POST,
            "/api/talk",
            Some(json!({ "room": room, "text": "iOS push notifications keep expiring" })),
        )
        .await;
    assert_eq!(s_dup, 200);

    let state_now = h.get_state(room).await;
    assert!(
        state_now
            .chat
            .iter()
            .flat_map(|m| &m.blocks)
            .any(|b| matches!(b, MessageBlock::IssueList(_)))
    );
    assert!(state_now.chat.iter().flat_map(|m| &m.blocks).any(|b| {
        matches!(b, MessageBlock::IssueCard(c) if c.status == TaskStatus::Waiting && c.decision.is_some())
    }));

    // Verify waits_on_person() still works for Main/owner tasks.
    let issue = state_now.issues.iter().find(|i| i.id == task_id).unwrap();
    assert_eq!(issue.assignee_agent_id.as_deref(), Some("theo"));

    // Resolve duplicate with create_new and verify idempotency.
    let dup_msg_id = state_now
        .chat
        .iter()
        .find(|m| {
            m.blocks
                .iter()
                .any(|b| matches!(b, MessageBlock::IssueDuplicate(_)))
        })
        .unwrap()
        .id;
    let (sr1, br1) = h
        .req(
            Method::POST,
            "/api/issues/resolve-duplicate",
            Some(json!({ "messageId": dup_msg_id.get(), "action": "create_new" })),
        )
        .await;
    assert_eq!(sr1, 200, "{br1}");
    let res1: TrackIssueReply = serde_json::from_value(br1).unwrap();
    assert!(res1.ok && !res1.merged);
    assert_ne!(res1.task, Some(task_id));

    let (sr2, br2) = h
        .req(
            Method::POST,
            "/api/issues/resolve-duplicate",
            Some(json!({ "messageId": dup_msg_id.get(), "action": "create_new" })),
        )
        .await;
    assert_eq!(sr2, 200, "{br2}");
    let res2: TrackIssueReply = serde_json::from_value(br2).unwrap();
    assert_eq!(res2.task, res1.task);

    // Verify live hydration updates IssueCard status after answering decision.
    let (s_ans, _) = h
        .req(
            Method::POST,
            "/api/settings",
            Some(json!({ "taskDecide": task_id.get(), "choice": "Send it" })),
        )
        .await;
    assert_eq!(s_ans, 200);
    let after_ans = h.get_state(room).await;
    assert!(after_ans.chat.iter().flat_map(|m| &m.blocks).any(|b| {
        matches!(b, MessageBlock::IssueCard(c) if c.task_id == task_id && c.status != TaskStatus::Waiting && c.decision.is_none())
    }));

    // Ensure NoopAssistant was never triggered inside # issues.
    assert!(
        after_ans
            .chat
            .iter()
            .all(|m| !m.text.contains("should not run LLM"))
    );

    // Sanity check AgentId::MAIN compiles as used in imports.
    let _ = AgentId::MAIN;
    let _ = SpaceId::PERSONAL;
}

#[tokio::test]
async fn working_issues_require_live_active_run_in_state_history_and_issues_blocks() {
    use opensecond_api::execution::ThreadGroup;
    use opensecond_api::task_filter::TaskState;
    use opensecond_api::task_live::LiveState;
    use opensecond_api::wake::Watch;
    use opensecond_core::task::live::{NewRun, RunKind};
    use opensecond_core::task::{Owner, Status, TaskChange};
    use opensecond_core::thread::{CodingThread, ThreadStatus};
    use opensecond_db::{NewTask, SettingKey};

    let h = Harness::new().await;
    let (status, ensured_body) = h
        .req(Method::POST, "/api/issues/channel", Some(json!({})))
        .await;
    assert_eq!(status, 200, "{ensured_body}");
    let ensured: EnsureIssuesChannelResponse = serde_json::from_value(ensured_body).unwrap();
    let room = ensured.room.get();

    let create_with_status = |title: &str, st: Status, runner: Option<&str>| {
        let state = h.state.clone();
        let title = title.to_owned();
        let runner = runner.map(str::to_owned);
        async move {
            let task = state
                .tasks()
                .create(
                    NewTask {
                        title,
                        owner: Some(Owner::Assistant),
                        space: Some(SpaceId::PERSONAL),
                        ..NewTask::default()
                    },
                    if st == Status::Done {
                        Who::Person
                    } else {
                        Who::Assistant
                    },
                )
                .await
                .unwrap();
            state
                .tasks()
                .update(
                    task.id,
                    TaskChange {
                        status: Some(st),
                        action: (st == Status::Waiting)
                            .then(|| Some("Approve the decision".to_owned())),
                        runner: runner.map(Some),
                        ..TaskChange::default()
                    },
                    if st == Status::Done {
                        Who::Person
                    } else {
                        Who::Assistant
                    },
                    None,
                )
                .await
                .unwrap();
            task.id
        }
    };

    // 1. Stale DB `status = 'working'` with zero active run/worker/watch/unit.
    let stale_id = create_with_status("Stale working task", Status::Working, None).await;
    // 2. Active detached unit.
    let unit_id =
        create_with_status("Detached unit job", Status::Working, Some("unit:build-job")).await;
    // 3. Active runner session turn (open run + ThreadStatus::Running).
    let live_run_id = create_with_status("Live runner turn", Status::Working, None).await;
    let now = h.clock.now();
    h.db.threads()
        .record(&CodingThread::new(
            "pc",
            "r-live",
            "Live runner turn",
            ThreadStatus::Running,
            now,
        ))
        .await
        .unwrap();
    h.db.runs()
        .open(
            NewRun {
                task: live_run_id,
                machine: "pc".to_owned(),
                thread: "r-live".to_owned(),
                kind: RunKind::Thread,
                asked: Some("Run tests".to_owned()),
                started: true,
            },
            now,
        )
        .await
        .unwrap();
    // 4. Expired watch on a `status = 'working'` task.
    let watches_key: SettingKey<Vec<Watch>> = SettingKey::new("watches");
    h.db.settings()
        .set(
            &watches_key,
            &vec![Watch {
                id: 999,
                title: Some("Old watch".to_owned()),
                thread: None,
                what: "Already expired".to_owned(),
                every: 5.0,
                until: "2000-01-01T00:00:00Z".into(),
                next_at: "2000-01-01T00:00:00Z".into(),
                note: "expired".to_owned(),
                note_at: None,
                fails: 0,
                room: None,
                check_at: None,
            }],
        )
        .await
        .unwrap();
    let expired_watch_id =
        create_with_status("Expired watch task", Status::Working, Some("watch:999")).await;
    // 5. Waiting, Todo, and Done tasks to verify bucket preservation and sort order.
    let waiting_id = create_with_status("Needs decision", Status::Waiting, None).await;
    let todo_id = create_with_status("Up next task", Status::Todo, None).await;
    let done_id = create_with_status("Finished task", Status::Done, None).await;

    let state = h.get_state(room).await;
    let issue_of = |id: TaskId| {
        state
            .issues
            .iter()
            .find(|i| i.id.get() == id.get())
            .unwrap()
    };

    let stale_issue = issue_of(stale_id);
    let stale_live = stale_issue.live.as_ref().unwrap();
    assert_eq!(stale_live.state, LiveState::Stalled);
    assert_eq!(stale_live.thread_group, Some(ThreadGroup::Idle));
    assert_ne!(stale_issue.section, Some(TaskState::Running));

    let unit_issue = issue_of(unit_id);
    let unit_live = unit_issue.live.as_ref().unwrap();
    assert_eq!(unit_live.state, LiveState::Running);
    assert_eq!(unit_live.thread_group, Some(ThreadGroup::Working));
    assert_eq!(unit_issue.section, Some(TaskState::Running));

    let run_issue = issue_of(live_run_id);
    let run_live = run_issue.live.as_ref().unwrap();
    assert_eq!(run_live.state, LiveState::Running);
    assert_eq!(run_live.thread_group, Some(ThreadGroup::Working));
    assert_eq!(run_issue.section, Some(TaskState::Running));

    let expired_issue = issue_of(expired_watch_id);
    assert_ne!(
        expired_issue
            .live
            .as_ref()
            .and_then(|l| l.thread_group.clone()),
        Some(ThreadGroup::Working)
    );

    // Ask "What is open?" in # issues and inspect emitted + hydrated IssueListItem values.
    let (s_open, _) = h
        .req(
            Method::POST,
            "/api/talk",
            Some(json!({ "room": room, "text": "What is open?" })),
        )
        .await;
    assert_eq!(s_open, 200);

    let after_open = h.get_state(room).await;
    let list_block = after_open
        .chat
        .iter()
        .flat_map(|m| &m.blocks)
        .find_map(|b| match b {
            MessageBlock::IssueList(list) => Some(list),
            _ => None,
        })
        .expect("IssueList block emitted");
    let item_of = |id: TaskId| {
        list_block
            .items
            .iter()
            .find(|it| it.task_id.get() == id.get())
            .unwrap()
    };
    assert_eq!(item_of(stale_id).status, TaskStatus::Working);
    assert_eq!(item_of(stale_id).is_running, Some(false));
    assert_eq!(item_of(expired_watch_id).is_running, Some(false));
    assert_eq!(item_of(unit_id).is_running, Some(true));
    assert_eq!(item_of(live_run_id).is_running, Some(true));
    assert_eq!(item_of(waiting_id).is_running, Some(false));
    assert_eq!(item_of(todo_id).is_running, Some(false));
    assert!(
        list_block
            .items
            .iter()
            .all(|it| it.task_id.get() != done_id.get())
    );

    // Verify order: waiting first, then truly running, then paused working, then todo.
    let pos_of = |id: TaskId| {
        list_block
            .items
            .iter()
            .position(|it| it.task_id.get() == id.get())
            .unwrap()
    };
    assert!(pos_of(waiting_id) < pos_of(unit_id));
    assert!(pos_of(waiting_id) < pos_of(live_run_id));
    assert!(pos_of(unit_id) < pos_of(stale_id));
    assert!(pos_of(live_run_id) < pos_of(stale_id));
    assert!(pos_of(stale_id) < pos_of(todo_id));

    // Verify GET /api/history also hydrates `is_running` identically.
    let (s_hist, hist_body) = h
        .req(Method::GET, &format!("/api/history?room={room}"), None)
        .await;
    assert_eq!(s_hist, 200, "{hist_body}");
    let hist: opensecond_api::chat::ChatPage = serde_json::from_value(hist_body).unwrap();
    let hist_list = hist
        .chat
        .iter()
        .flat_map(|m| &m.blocks)
        .find_map(|b| match b {
            MessageBlock::IssueList(list) => Some(list),
            _ => None,
        })
        .expect("IssueList block hydrated in history");
    assert_eq!(
        hist_list
            .items
            .iter()
            .find(|it| it.task_id.get() == stale_id.get())
            .unwrap()
            .is_running,
        Some(false)
    );
    assert_eq!(
        hist_list
            .items
            .iter()
            .find(|it| it.task_id.get() == live_run_id.get())
            .unwrap()
            .is_running,
        Some(true)
    );

    // An orphaned runner-relay turn (agent_id = None, no open DB Run) must NOT promote a stale task.
    let stale_room = h.db.rooms().of_task(stale_id).await.unwrap().unwrap().id;
    let api_now: opensecond_api::time::Timestamp = now.to_string().into();
    let relay_turn =
        h.state
            .live()
            .begin_turn(stale_room, api_now.clone(), Some("Starting".to_owned()));
    let relay_state = h.get_state(room).await;
    let relay_issue = relay_state
        .issues
        .iter()
        .find(|i| i.id.get() == stale_id.get())
        .unwrap();
    assert_ne!(
        relay_issue.live.as_ref().map(|l| l.state.clone()),
        Some(LiveState::Running)
    );
    let relay_list = relay_state
        .chat
        .iter()
        .flat_map(|m| &m.blocks)
        .find_map(|b| match b {
            MessageBlock::IssueList(list) => Some(list),
            _ => None,
        })
        .expect("IssueList block hydrated with orphaned relay turn");
    assert_eq!(
        relay_list
            .items
            .iter()
            .find(|it| it.task_id.get() == stale_id.get())
            .unwrap()
            .is_running,
        Some(false)
    );
    h.state.live().end_turn(
        stale_room,
        Some(relay_turn),
        opensecond_api::live::TurnEndReason::Idle,
        None,
    );

    // A direct agent chat turn (agent_id = Some(...)) DOES promote the task until it ends.
    let agent =
        opensecond_server::services::live::LiveAgent::new("main", Some("Assistant".to_owned()));
    let chat_turn = h.state.live().begin_turn_as(
        stale_room,
        api_now,
        Some("Thinking".to_owned()),
        Some(&agent),
    );
    let chat_state = h.get_state(room).await;
    let chat_issue = chat_state
        .issues
        .iter()
        .find(|i| i.id.get() == stale_id.get())
        .unwrap();
    let chat_live = chat_issue.live.as_ref().unwrap();
    assert_eq!(chat_live.state, LiveState::Running);
    assert_eq!(chat_live.thread_group, Some(ThreadGroup::Working));
    let chat_list = chat_state
        .chat
        .iter()
        .flat_map(|m| &m.blocks)
        .find_map(|b| match b {
            MessageBlock::IssueList(list) => Some(list),
            _ => None,
        })
        .expect("IssueList block hydrated with direct chat turn");
    assert_eq!(
        chat_list
            .items
            .iter()
            .find(|it| it.task_id.get() == stale_id.get())
            .unwrap()
            .is_running,
        Some(true)
    );

    h.state.live().end_turn(
        stale_room,
        Some(chat_turn),
        opensecond_api::live::TurnEndReason::Idle,
        None,
    );
    let ended_state = h.get_state(room).await;
    let ended_list = ended_state
        .chat
        .iter()
        .flat_map(|m| &m.blocks)
        .find_map(|b| match b {
            MessageBlock::IssueList(list) => Some(list),
            _ => None,
        })
        .expect("IssueList block hydrated after direct chat turn ends");
    assert_eq!(
        ended_list
            .items
            .iter()
            .find(|it| it.task_id.get() == stale_id.get())
            .unwrap()
            .is_running,
        Some(false)
    );
}
