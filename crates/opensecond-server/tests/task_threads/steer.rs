use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_api::task_message::MessageTo;
use opensecond_api::task_thread::{BranchTaskReply, ThreadSteerReply};
use opensecond_api::tasks::TaskStatus;
use opensecond_api::trace::MessageTrace;
use opensecond_core::task::{TaskId, Who};
use serde_json::json;

use crate::common::Call;
use crate::fake_cli::{FakeCli, init, is_user, result};
use crate::support::{create_room, send_room_turn, thread_app, wait_until};
use crate::worker_common::until_ended;

fn tool_use_line(id: &str, note: &str, command: &str) -> String {
    json!({
        "type": "assistant",
        "parent_tool_use_id": null,
        "message": {
            "content": [
                { "type": "text", "text": note },
                { "type": "tool_use", "id": id, "name": "Bash", "input": { "command": command } }
            ]
        }
    })
    .to_string()
}

fn tool_result_line(id: &str, output: &str) -> String {
    json!({
        "type": "user",
        "message": {
            "content": [{ "type": "tool_result", "tool_use_id": id, "content": output }]
        }
    })
    .to_string()
}

#[tokio::test]
async fn steer_and_talk_queue_when_running_and_interrupt_clears_live_without_ask() {
    let cli = FakeCli::new(|_, line| {
        if is_user(line) {
            vec![init("s-hold")]
        } else {
            Vec::new()
        }
    });
    let app = thread_app(Some(cli.clone()), false).await;
    let session = app.sign_in().await;
    let api_room = create_room(&app, "API").await;
    let anchor = send_room_turn(&app, &session, api_room.id, "Check auth timeout").await;

    let branched: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(anchor.id))
                .token(&session)
                .json(&json!({ "title": "Fix timeout", "start": true })),
        )
        .await
        .read_as();
    let task = TaskId::new(branched.task.get());

    wait_until("worker running", || async {
        cli.launches().len() == 1 && app.state.workers().is_running(task)
    })
    .await;

    // Steer while running queues for next turn.
    let steer: ThreadSteerReply = app
        .call(
            Call::post(&paths::room_steer(branched.room))
                .token(&session)
                .json(&json!({ "text": "Also check retry backoff" })),
        )
        .await
        .read_as();
    assert!(steer.ok);
    assert_eq!(steer.to, MessageTo::Worker);
    assert!(steer.queued);

    // Legacy POST /api/talk on a thread room routes cleanly into the thread without invoking EchoAssistant.
    let talk_res = app
        .call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "room": branched.room.get(), "text": "Add timeout metric" })),
        )
        .await;
    assert_eq!(talk_res.status, 200, "{}", talk_res.text);

    // Stop button (POST /api/settings { interrupt: true, room }) stops the active worker cleanly.
    let stop_res = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "interrupt": true, "room": branched.room.get() })),
        )
        .await;
    assert_eq!(stop_res.status, 200, "{}", stop_res.text);

    until_ended(&app, task).await;
    assert_eq!(cli.stopped(), vec![0]);

    let state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", branched.room.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert!(state.live.is_none());
    assert!(
        state
            .chat
            .iter()
            .any(|m| m.mine && m.text.contains("Also check retry backoff"))
    );
    assert!(
        state
            .chat
            .iter()
            .any(|m| m.mine && m.text.contains("Add timeout metric"))
    );
    assert!(
        !state
            .chat
            .iter()
            .any(|m| !m.mine && m.text.starts_with("Room echo:")),
        "thread must not fall back to room EchoAssistant"
    );
    let history = app.state.tasks().history_of(task).await.unwrap();
    assert!(
        !history
            .iter()
            .any(|h| h.text.starts_with("Stopped without finishing")),
        "manual interrupt should not emit Stopped without finishing ask: {history:?}"
    );
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "end-to-end integration test")]
async fn steer_resumes_same_session_when_idle_and_mirrors_masked_traces_and_done_summary() {
    let secret = format!("ghp_{}", "a".repeat(36));
    let cli_secret = secret.clone();
    let cli = FakeCli::new(move |launch, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let prompt = line["message"]["content"].as_str().unwrap_or_default();
        if launch.args.iter().any(|a| a == "--resume") {
            vec![
                init("s-worker-1"),
                tool_use_line(
                    "t-2",
                    &format!("Verified token {cli_secret}"),
                    &format!("GITHUB_TOKEN={cli_secret} cargo test"),
                ),
                tool_result_line("t-2", &format!("ok {cli_secret}")),
                result(&format!("Resumed check finished; leaked={cli_secret}")),
            ]
        } else {
            vec![
                init("s-worker-1"),
                tool_use_line(
                    "t-1",
                    &format!("Running tool with {cli_secret}"),
                    &format!("GITHUB_TOKEN={cli_secret} cargo check"),
                ),
                tool_result_line("t-1", &format!("ok {cli_secret}")),
                result(&format!("Initial run ok on {prompt}; key={cli_secret}")),
            ]
        }
    });
    let app = thread_app(Some(cli.clone()), false).await;
    let session = app.sign_in().await;
    let api_room = create_room(&app, "API").await;
    let anchor = send_room_turn(&app, &session, api_room.id, "Check auth lock").await;

    let branched: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(anchor.id))
                .token(&session)
                .json(&json!({ "title": "Auth lock fix", "start": true })),
        )
        .await
        .read_as();
    let task = TaskId::new(branched.task.get());

    until_ended(&app, task).await;
    assert_eq!(cli.launches().len(), 1);

    let after_first: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", branched.room.get()))
                .token(&session),
        )
        .await
        .read_as();
    let first_answer = after_first
        .chat
        .iter()
        .rfind(|m| !m.mine && !m.event && m.blocks.is_empty())
        .expect("worker answer mirrored to thread");
    assert!(!first_answer.text.contains(&secret));
    assert!(first_answer.text.contains("[secret: ghp_"));
    assert!(
        after_first
            .chat
            .iter()
            .any(|m| m.blocks.iter().any(|b| matches!(
                b,
                opensecond_api::chat::MessageBlock::Decision(card)
                    if card.question.contains("stopped before finishing")
            ))),
        "worker ask decision card mirrored inline"
    );

    let trace: MessageTrace = app
        .call(Call::get(&paths::message_trace(first_answer.id)).token(&session))
        .await
        .read_as();
    let trace_json = serde_json::to_string(&trace).unwrap();
    assert!(!trace_json.contains(&secret));
    assert!(trace_json.contains("[secret: ghp_"));

    // Steer while idle resumes immediately on the same session id (--resume s-worker-1),
    // forwarding multiple ordered quotes in the worker prompt.
    let steer: ThreadSteerReply = app
        .call(
            Call::post(&paths::room_steer(branched.room))
                .token(&session)
                .json(&json!({
                    "text": "Double check unit tests",
                    "quotes": [
                        { "messageId": first_answer.id, "excerpt": "Initial run ok" },
                        { "messageId": anchor.id }
                    ]
                })),
        )
        .await
        .read_as();
    assert_eq!(steer.to, MessageTo::Worker);
    assert!(!steer.queued);

    wait_until("second resumed worker turn", || async {
        cli.launches().len() == 2 && !app.state.workers().is_running(task)
    })
    .await;
    let resume_launch = &cli.launches()[1];
    assert_eq!(resume_launch.flag("--resume"), Some("s-worker-1"));
    let expected_anchor_who = if anchor.mine {
        "their own message"
    } else {
        "your message"
    };
    let said_prompt = cli.said().last().cloned().unwrap();
    assert!(said_prompt.contains("(referencing 2 quotes:"));
    assert!(said_prompt.contains("1. quoting from your message,"));
    assert!(said_prompt.contains("Initial run ok"));
    assert!(said_prompt.contains(&format!("2. replying to {expected_anchor_who},")));
    assert!(said_prompt.contains("Double check unit tests"));

    // TaskService::done mirrors masked summary into thread and leaves supervisor ownership intact.
    let done_issue = app
        .state
        .tasks()
        .done(
            task,
            &format!("All checks passed (masked {secret})"),
            Who::Worker,
        )
        .await
        .unwrap();
    assert_eq!(done_issue.status, TaskStatus::Done);

    let after_done: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", branched.room.get()))
                .token(&session),
        )
        .await
        .read_as();
    let done_msg = after_done
        .chat
        .iter()
        .rfind(|m| !m.mine && !m.event)
        .expect("done summary mirrored");
    assert!(done_msg.text.contains("All checks passed"));
    assert!(!done_msg.text.contains(&secret));
    assert_eq!(
        done_msg
            .author_agent_id
            .as_ref()
            .map(opensecond_api::ids::ConfiguredAgentId::as_str),
        Some("main")
    );

    let posted = app
        .state
        .talk()
        .post_assistant_message(
            opensecond_core::RoomId::new(branched.room.get()),
            "Posted assistant update".to_owned(),
            &[],
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        posted
            .author_agent_id
            .as_ref()
            .map(opensecond_api::ids::ConfiguredAgentId::as_str),
        Some("main")
    );
}
