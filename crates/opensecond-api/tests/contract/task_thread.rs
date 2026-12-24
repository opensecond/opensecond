//! Task threads, "Branch as task", "Track as task", and thread composer steering.

use opensecond_api::chat::ChatMessage;
use opensecond_api::ids::{MessageId, RoomId, TaskId};
use opensecond_api::paths::{self, SessionRoute};
use opensecond_api::room_target::{PinnedTarget, RoomTarget};
use opensecond_api::rooms::{RoomRow, Switcher};
use opensecond_api::task_live::LiveState;
use opensecond_api::task_message::MessageTo;
use opensecond_api::task_thread::{
    AnchorThread, BranchTaskReply, BranchTaskRequest, ThreadMeta, ThreadSteerReply,
    ThreadSteerRequest, TrackSessionReply, TrackSessionRequest,
};
use opensecond_api::tasks::TaskStatus;

use crate::support::{assert_round_trip, fixture, from_value, with_unknown_fields};

#[test]
fn replies_round_trip_and_tolerate_unknown_fields() {
    let branch: BranchTaskReply = assert_round_trip("branch_task_reply.json");
    assert_eq!(branch.task, TaskId::new(42));
    assert_eq!(branch.room, RoomId::new(15));
    assert_eq!(branch.parent, RoomId::new(2));
    assert_eq!(branch.anchor, MessageId::new(108));
    assert_eq!(
        branch.thread.summary_line(),
        "↳ Fix login redirect · running · 3/7 · 12 replies"
    );

    let track: TrackSessionReply = assert_round_trip("track_session_reply.json");
    assert_eq!(track.session.as_str(), "r-a1b2");
    assert_eq!(
        track.thread.summary_line(),
        "↳ Refactor auth middleware · running · 1 reply"
    );

    let steer: ThreadSteerReply = assert_round_trip("thread_steer_reply.json");
    assert_eq!(steer.to, MessageTo::Worker);
    assert!(steer.queued);

    let mut raw = fixture("branch_task_reply.json");
    with_unknown_fields(&mut raw);
    let parsed: BranchTaskReply = from_value(raw);
    assert_eq!(parsed.room, RoomId::new(15));
}

#[test]
fn requests_write_clean_defaults() {
    let req = BranchTaskRequest {
        title: Some("Fix redirect".to_owned()),
        brief: None,
        model: None,
        target: Some(RoomTarget::Pinned(PinnedTarget {
            machine: "workstation".into(),
            cwd: "/srv/app".to_owned(),
            worktree: true,
        })),
        start: true,
    };
    let json = serde_json::to_value(&req).unwrap();
    assert_eq!(json["title"], "Fix redirect");
    assert_eq!(json["target"]["machine"], "workstation");
    assert!(json.get("brief").is_none());

    let track: TrackSessionRequest = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(track.room.is_main());
    assert!(track.title.is_none());

    let steer = ThreadSteerRequest {
        text: "Check the session cookie flag".to_owned(),
        files: Vec::new(),
        reply_to: None,
        reply_quote: None,
        quotes: Vec::new(),
    };
    assert_eq!(
        serde_json::to_value(&steer).unwrap(),
        serde_json::json!({ "text": "Check the session cookie flag", "files": [] })
    );
}

#[test]
fn message_and_room_wire_shapes_stay_compatible() {
    let msg: ChatMessage = serde_json::from_value(serde_json::json!({
        "id": 108,
        "mine": true,
        "text": "Fix login redirect",
        "time": "2m",
        "at": "2026-11-30T03:00:00.000Z",
        "files": [],
        "threads": [{
            "room": 15,
            "task": 42,
            "key": "T-42",
            "title": "Fix login redirect",
            "status": "working",
            "live": "running",
            "planDone": 3,
            "planTotal": 7,
            "replies": 12
        }]
    }))
    .unwrap();
    assert_eq!(msg.threads.len(), 1);
    assert_eq!(msg.threads[0].live, Some(LiveState::Running));

    let thread_row: RoomRow = serde_json::from_value(serde_json::json!({
        "id": 15,
        "name": "Fix login redirect",
        "project": null,
        "goal": null,
        "active": true,
        "unread": 2,
        "needs": 0,
        "ask": null,
        "busy": true,
        "doing": "Running tests",
        "last": null,
        "lastAt": null,
        "parent": 2,
        "task": 42,
        "anchor": 108
    }))
    .unwrap();
    assert!(thread_row.is_thread());
    assert_eq!(Switcher::new(&[thread_row]).open, [] as [&RoomRow; 0]);

    let meta: ThreadMeta = serde_json::from_value(serde_json::json!({
        "room": 15,
        "parent": 2,
        "parentName": "API",
        "task": 42,
        "anchor": 108,
        "anchorPreview": "Fix login redirect",
        "running": true
    }))
    .unwrap();
    assert!(meta.running);
    assert_eq!(meta.parent_name, "API");

    let summary = AnchorThread {
        room: RoomId::new(15),
        task: TaskId::new(42),
        key: "T-42".to_owned(),
        title: "Empty plan".to_owned(),
        status: TaskStatus::Todo,
        live: None,
        plan_done: None,
        plan_total: None,
        replies: 0,
        unread: 0,
        last_at: None,
        thread_group: None,
        surface: None,
        status_summary: None,
        thread_status: None,
        execution_activity: None,
        phase: None,
    };
    assert_eq!(summary.summary_line(), "↳ Empty plan · todo · 0 replies");

    assert_eq!(
        paths::message_branch(MessageId::new(108)),
        "/api/messages/108/branch"
    );
    assert_eq!(paths::room_steer(RoomId::new(15)), "/api/rooms/15/steer");
    assert_eq!(
        paths::session(&"r-a1b2".into(), SessionRoute::Track),
        "/api/runner/sessions/r-a1b2/track"
    );
}
