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

#[derive(Debug)]
struct NoopSpawner;

impl super::cli::CliSpawner for NoopSpawner {
    fn spawn(
        &self,
        launch: &super::cli::Launch,
    ) -> Result<super::cli::CliPipes, super::cli::SpawnError> {
        Err(super::cli::SpawnError {
            program: launch.program.display().to_string(),
            source: std::io::Error::other("unused in prompt test"),
        })
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "single prompt matrix verifying main, specialist, external, and disabled agents"
)]
async fn inline_prompt_for_handles_main_specialist_external_and_disabled() {
    use std::path::PathBuf;
    use std::sync::Arc;

    use opensecond_core::SpaceId;
    use opensecond_core::agents::{Agent, AgentId, AgentPrincipalKind};
    use opensecond_core::scope::{AgentMode, Visibility};
    use opensecond_db::{Database, DatabaseUrl, NewChannel, NewSpace};

    use super::{AgentRooms, ClaudeAssistant, ClaudeConfig, FIXED_CORE, SPECIALIST_CORE};
    use crate::services::talk::Assistant;

    let dir = tempfile::tempdir().unwrap();
    let url = DatabaseUrl::from_path(&dir.path().join("prompts.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = jiff::Timestamp::from_second(1_770_000_000).unwrap();
    let ext_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "External Space".to_owned(),
                slug: None,
                description: None,
                accent: None,
                default_model: None,
            },
            now,
        )
        .await
        .unwrap();
    let channel = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "Release Room".to_owned(),
                space: SpaceId::PERSONAL,
                visibility: Visibility::Public,
                agents: vec![(AgentId::MAIN, AgentMode::Active)],
                by: None,
            },
            now,
        )
        .await
        .unwrap();
    let specialist = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("lead").unwrap(),
                name: "Lead Analyst".to_owned(),
                principal: "owner".to_owned(),
                principal_kind: AgentPrincipalKind::InternalSpecialist,
                persona: Some("Coordinates release checks.".to_owned()),
                max_concurrent_threads: 7,
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();
    let external = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("partner").unwrap(),
                name: "Partner Helper".to_owned(),
                principal: "Partner Co".to_owned(),
                principal_kind: AgentPrincipalKind::ExternalPrincipal,
                home_space: ext_space.id,
                persona: Some("Supports partner inquiries.".to_owned()),
                max_concurrent_threads: 5,
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();
    let disabled = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("offline").unwrap(),
                name: "Offline Agent".to_owned(),
                principal: "owner".to_owned(),
                principal_kind: AgentPrincipalKind::InternalSpecialist,
                enabled: false,
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();

    let assistant = ClaudeAssistant::new(
        ClaudeConfig {
            command: PathBuf::from("agent-cli"),
            args: Vec::new(),
            model: None,
            workdir: None,
            permission_mode: None,
            accounts: Vec::new(),
            mcp_url: format!("http://127.0.0.1:18990{}", opensecond_api::paths::MCP_ROOM),
            prompt: Some("Owner prompt.".to_owned()),
            max_sessions: 4,
            task_plans: false,
        },
        Arc::new(NoopSpawner),
        db.settings(),
        db.rooms(),
        Arc::new(opensecond_core::SystemClock),
    )
    .with_agents(AgentRooms::new(
        db.agents(),
        dir.path().join("secrets"),
        dir.path().to_path_buf(),
    ));

    let main_inline = assistant.inline_prompt(channel.id).await.unwrap();
    let main_for = assistant
        .room_prompt_for(channel.id, &AgentId::MAIN, false)
        .await
        .unwrap();
    assert_eq!(main_for, main_inline);

    let spec_prompt = assistant
        .room_prompt_for(channel.id, &specialist.id, false)
        .await
        .unwrap()
        .expect("specialist prompt");
    assert!(
        spec_prompt.starts_with(
            "You are Lead Analyst, working for owner.\n\nCoordinates release checks.\n\n"
        ),
        "{spec_prompt}"
    );
    assert!(spec_prompt.contains(SPECIALIST_CORE), "{spec_prompt}");
    assert!(
        spec_prompt.contains("Lead Agent = Fast Dispatcher"),
        "{spec_prompt}"
    );
    assert!(
        spec_prompt.contains("up to 7 concurrent threads"),
        "{spec_prompt}"
    );
    assert!(spec_prompt.contains("Release Room"), "{spec_prompt}");
    assert!(
        !spec_prompt.contains("Your final text after a turn is shown to no one"),
        "{spec_prompt}"
    );
    assert!(!spec_prompt.contains("Owner prompt."), "{spec_prompt}");

    let guest_inline = assistant
        .inline_prompt_for(channel.id, &specialist.id, true)
        .await
        .unwrap()
        .expect("guest isolation prompt");
    assert_eq!(guest_inline, super::agent_room::guest_prompt(&specialist));
    assert!(guest_inline.contains("cross-Space guest"), "{guest_inline}");
    assert!(
        !guest_inline.contains("Lead Agent = Fast Dispatcher"),
        "{guest_inline}"
    );
    assert!(!guest_inline.contains(SPECIALIST_CORE), "{guest_inline}");
    assert!(!guest_inline.contains("Release Room"), "{guest_inline}");
    assert_eq!(
        assistant
            .room_prompt_for(channel.id, &specialist.id, true)
            .await
            .unwrap()
            .as_deref(),
        Some(guest_inline.as_str())
    );

    let ext_prompt = assistant
        .room_prompt_for(channel.id, &external.id, false)
        .await
        .unwrap()
        .expect("external prompt");
    assert_eq!(ext_prompt, super::agent_room::prompt(&external));
    assert!(
        ext_prompt.contains("Lead Agent = Fast Dispatcher"),
        "{ext_prompt}"
    );
    assert!(
        ext_prompt.contains("up to 5 concurrent threads"),
        "{ext_prompt}"
    );
    assert!(ext_prompt.ends_with(FIXED_CORE), "{ext_prompt}");
    assert!(!ext_prompt.contains("Release Room"), "{ext_prompt}");

    assert_eq!(
        assistant
            .room_prompt_for(channel.id, &disabled.id, false)
            .await
            .unwrap(),
        None
    );

    // Fingerprint covers the static base prompt and ignores dynamic room context.
    assert_eq!(
        assistant
            .prompt_fingerprint_for(&AgentId::MAIN, false)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        assistant
            .prompt_fingerprint_for(&disabled.id, false)
            .await
            .unwrap(),
        None
    );
    let fp_before = assistant
        .prompt_fingerprint_for(&specialist.id, false)
        .await
        .unwrap()
        .expect("specialist fingerprint");
    let fp_ext = assistant
        .prompt_fingerprint_for(&external.id, false)
        .await
        .unwrap()
        .expect("external fingerprint");
    let fp_guest = assistant
        .prompt_fingerprint_for(&specialist.id, true)
        .await
        .unwrap()
        .expect("guest fingerprint");
    assert_ne!(fp_before, fp_ext);
    assert_ne!(fp_before, fp_guest);

    db.scopes()
        .create_channel(
            NewChannel {
                name: "Unrelated Extra Room".to_owned(),
                space: SpaceId::PERSONAL,
                visibility: Visibility::Public,
                agents: vec![(AgentId::MAIN, AgentMode::Active)],
                by: None,
            },
            now,
        )
        .await
        .unwrap();
    assert_eq!(
        assistant
            .prompt_fingerprint_for(&specialist.id, false)
            .await
            .unwrap()
            .as_deref(),
        Some(fp_before.as_str()),
        "dynamic room context must not churn specialist prompt fingerprints"
    );

    let mut updated = specialist.clone();
    updated.max_concurrent_threads = 9;
    db.agents().update(&updated, now).await.unwrap();
    let fp_after_cap = assistant
        .prompt_fingerprint_for(&specialist.id, false)
        .await
        .unwrap()
        .expect("updated specialist fingerprint");
    assert_ne!(fp_before, fp_after_cap);

    updated.persona = Some("Coordinates release checks and rollbacks.".to_owned());
    db.agents().update(&updated, now).await.unwrap();
    let fp_after_persona = assistant
        .prompt_fingerprint_for(&specialist.id, false)
        .await
        .unwrap()
        .expect("updated persona fingerprint");
    assert_ne!(fp_after_cap, fp_after_persona);

    db.close().await.unwrap();
}
