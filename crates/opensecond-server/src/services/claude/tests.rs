//! Unit tests for Claude activity line formatting and step projection.

use opensecond_api as api;
use opensecond_core::RoomId;

use super::activity::{first_sentence, show};
use super::stream::Said;
use crate::services::live_steps::Activity;
use crate::services::talk::LiveSink;

/// The status line after each of `lines` of the CLI's output, read in a turn.
fn lines_shown(lines: &[&str]) -> Vec<Option<String>> {
    let hub = crate::services::live::LiveHub::default();
    let room = RoomId::MAIN;
    let mut activity = Activity::new(LiveSink::new(hub.clone(), room));
    lines
        .iter()
        .map(|line| {
            show(&mut activity, &Said::read(line));
            hub.now(room).and_then(|live| live.doing)
        })
        .collect()
}

#[test]
fn a_turn_s_trail_has_its_calls_helpers_and_failures() {
    let hub = crate::services::live::LiveHub::default();
    let room = RoomId::MAIN;
    let mut activity = Activity::new(LiveSink::new(hub.clone(), room));
    for line in [
        r#"{"type":"system","subtype":"thinking_tokens","estimated_tokens":50}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a-1",
            "name":"Agent","input":{"description":"Find the loader"}}]}}"#,
        r#"{"type":"assistant","parent_tool_use_id":"a-1","message":{"content":[
            {"type":"tool_use","id":"h-1","name":"Read","input":{"file_path":"/x/chat.rs"}}]}}"#,
        r#"{"type":"user","message":{"content":[
            {"type":"tool_result","tool_use_id":"a-1","content":"found"}]}}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t-1",
            "name":"Bash","input":{"command":"make"}}]}}"#,
        r#"{"type":"user","message":{"content":[
            {"type":"tool_result","tool_use_id":"t-1","content":"boom","is_error":true}]}}"#,
    ] {
        show(&mut activity, &Said::read(line));
    }
    let live = hub.now(room).unwrap_or_default();
    let trail: Vec<String> = live
        .steps
        .iter()
        .map(|step| format!("{} {} {} {}", step.id, step.status, step.kind, step.label))
        .collect();
    assert_eq!(
        trail,
        [
            "a-1 done subagent Helper agent: Find the loader",
            "t-1 failed tool Running: make",
        ]
    );
    assert_eq!(live.subagents.len(), 1);
    assert_eq!(live.subagents[0].role, "Find the loader");
    assert_eq!(live.subagents[0].tool_count, 1);
    assert_eq!(
        live.subagents[0].current_step.as_deref(),
        Some("Reading chat.rs")
    );
    assert_eq!(
        live.subagents[0].status,
        api::live::LiveSubagentStatus::Done
    );
}

#[test]
fn a_turn_s_thinking_calls_and_their_ends_move_the_status_line() {
    let server = opensecond_api::mcp::SERVER_NAME;
    let mcp = format!(
        r#"{{"type":"assistant","parent_tool_use_id":null,"message":{{"content":[
            {{"type":"tool_use","id":"t-2","name":"mcp__{server}__task","input":{{"id":12}}}}]}}}}"#
    );
    let shown = lines_shown(&[
        r#"{"type":"system","subtype":"thinking_tokens","estimated_tokens":50}"#,
        r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[
            {"type":"thinking","thinking":"","signature":"s"}]}}"#,
        r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[
            {"type":"tool_use","id":"t-1","name":"Bash","input":{"command":"cargo test"}}]}}"#,
        r#"{"type":"system","subtype":"thinking_tokens","estimated_tokens":80}"#,
        r#"{"type":"user","parent_tool_use_id":null,"message":{"content":[
            {"type":"tool_result","tool_use_id":"t-1","content":"ok"}]}}"#,
        &mcp,
        r#"{"type":"user","parent_tool_use_id":null,"message":{"content":[
            {"type":"tool_result","tool_use_id":"t-2","content":"T-12"}]}}"#,
        r#"{"type":"system","subtype":"status","status":"compacting"}"#,
        r#"{"type":"system","subtype":"compact_boundary"}"#,
    ]);
    let thinking = Some(crate::services::live_steps::THINKING.to_owned());
    assert_eq!(
        shown,
        [
            thinking.clone(),
            thinking.clone(),
            Some("Running: cargo test".to_owned()),
            // Thinking counted while a call runs doesn't hide the call.
            Some("Running: cargo test".to_owned()),
            thinking.clone(),
            Some("Reading T-12".to_owned()),
            thinking.clone(),
            Some(crate::services::live_steps::COMPACTING.to_owned()),
            thinking,
        ]
    );
}

#[test]
fn a_helper_agent_s_calls_show_under_the_call_that_started_it() {
    let shown = lines_shown(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a-1",
            "name":"Agent","input":{"description":"Find the loader"}}]}}"#,
        r#"{"type":"assistant","parent_tool_use_id":"a-1","message":{"content":[
            {"type":"tool_use","id":"h-1","name":"Read","input":{"file_path":"/x/chat.rs"}}]}}"#,
        r#"{"type":"system","subtype":"thinking_tokens","estimated_tokens":10}"#,
        r#"{"type":"user","parent_tool_use_id":"a-1","message":{"content":[
            {"type":"tool_result","tool_use_id":"h-1","content":"..."}]}}"#,
        r#"{"type":"user","message":{"content":[
            {"type":"tool_result","tool_use_id":"a-1","content":"found"}]}}"#,
    ]);
    assert_eq!(
        shown,
        [
            Some("Helper agent: Find the loader".to_owned()),
            Some("Reading chat.rs".to_owned()),
            Some("Reading chat.rs".to_owned()),
            Some("Reading chat.rs".to_owned()),
            Some(crate::services::live_steps::THINKING.to_owned()),
        ]
    );
}

#[test]
fn a_note_before_a_call_is_its_status_line() {
    let shown = lines_shown(&[r#"{"type":"assistant","message":{"content":[
            {"type":"text","text":"Let me check the build. Then more."},
            {"type":"tool_use","id":"t-1","name":"Bash","input":{"command":"make"}}]}}"#]);
    assert_eq!(shown, [Some("Let me check the build.".to_owned())]);
}

#[test]
fn a_note_s_first_sentence_is_the_status_line() {
    assert_eq!(first_sentence("Let me check.  Then more."), "Let me check.");
    assert_eq!(first_sentence("v1.2 is out"), "v1.2 is out");
    let long = "word ".repeat(40);
    assert_eq!(first_sentence(&long).chars().count(), 89);
    assert_eq!(first_sentence(""), "");
}
