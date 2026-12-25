//! History pages and joining them into a held chat.

use opensecond_api::chat::{ChatPage, FileKind, join};
use opensecond_api::ids::{MessageId, RoomId, TaskId};

use crate::support::{assert_round_trip, fixture, from_value, read, with_unknown_fields};

#[test]
fn a_history_page_round_trips() {
    let page: ChatPage = assert_round_trip("history.json");
    assert_eq!(page.chat.len(), 2);
    assert!(!page.is_full());
    let report = &page.chat[1];
    assert!(report.files[0].is_html());
    assert_eq!(report.files[0].kind, FileKind::File);
    assert_eq!(report.refs[0].task, Some(TaskId::new(12)));
    assert_eq!(report.refs[0].name.as_deref(), Some("report.html"));
}

#[test]
fn a_history_page_tolerates_unknown_fields() {
    let mut body = fixture("history.json");
    with_unknown_fields(&mut body);
    assert_eq!(
        from_value::<ChatPage>(body),
        read::<ChatPage>("history.json")
    );
}

#[test]
fn an_earlier_page_joins_before_what_is_held() {
    let held = read::<opensecond_api::state::State>("state.json").chat;
    let page: ChatPage = read("history.json");
    let joined = join(&held, &page.chat);
    let ids: Vec<MessageId> = joined.iter().map(|m| m.id).collect();
    assert_eq!(ids, [38, 39, 40, 41, 42].map(MessageId::new));
}

#[test]
fn chat_message_pinned_field_and_pin_reply_round_trip() {
    use opensecond_api::chat::{ChatFile, ChatMessage, PinMessageReply, PinnedMessage};
    use opensecond_api::ids::RoomId;
    use opensecond_api::paths;
    use opensecond_api::time::Timestamp;
    use serde_json::json;

    assert_eq!(
        paths::message_pin(MessageId::new(42)),
        "/api/messages/42/pin"
    );

    let msg_default: ChatMessage = from_value(json!({
        "id": 10,
        "mine": true,
        "text": "hello",
        "time": "1m",
        "at": "2026-11-24T21:57:53.000Z"
    }));
    assert!(!msg_default.pinned);
    let encoded_default = serde_json::to_value(&msg_default).unwrap();
    assert!(encoded_default.get("pinned").is_none());

    let msg_pinned = ChatMessage {
        pinned: true,
        ..msg_default
    };
    let encoded_pinned = serde_json::to_value(&msg_pinned).unwrap();
    assert_eq!(encoded_pinned["pinned"], json!(true));
    assert_eq!(from_value::<ChatMessage>(encoded_pinned), msg_pinned);

    let reply = PinMessageReply {
        ok: true,
        room: RoomId::new(2),
        pinned: vec![PinnedMessage {
            id: MessageId::new(10),
            mine: true,
            at: Timestamp::new("2026-11-24T21:57:53.000Z"),
            pinned_at: Timestamp::new("2026-11-24T21:58:10.000Z"),
            text: "hello".to_owned(),
            file: Some(ChatFile {
                name: "diagram.png".to_owned(),
                url: "/uploads/diagram.png".to_owned(),
                kind: FileKind::Image,
                path: None,
                width: None,
                height: None,
                thumbhash: None,
            }),
        }],
    };
    let reply_json = serde_json::to_value(&reply).unwrap();
    assert!(reply_json["pinned"][0].get("pinnedAt").is_some());
    assert_eq!(from_value::<PinMessageReply>(reply_json), reply);
}

#[test]
fn chat_message_quotes_round_trip_and_omit_when_empty() {
    use opensecond_api::chat::{ChatMessage, Quote};
    use serde_json::json;

    let msg_no_quotes: ChatMessage = from_value(json!({
        "id": 20,
        "mine": true,
        "text": "plain",
        "time": "now",
        "at": "2026-11-24T21:57:53.000Z"
    }));
    assert_eq!(msg_no_quotes.quotes, Vec::<Quote>::new());
    assert!(
        serde_json::to_value(&msg_no_quotes)
            .unwrap()
            .get("quotes")
            .is_none()
    );

    let q1: Quote = from_value(json!({
        "id": 10,
        "mine": false,
        "at": "2026-11-24T21:55:00.000Z",
        "text": "first excerpt",
        "file": null,
        "quoted": true
    }));
    let q2: Quote = from_value(json!({
        "id": 11,
        "mine": true,
        "at": null,
        "text": "second preview",
        "file": null
    }));
    let msg_multi = ChatMessage {
        reply: Some(q1.clone()),
        quotes: vec![q1, q2],
        ..msg_no_quotes
    };
    let encoded = serde_json::to_value(&msg_multi).unwrap();
    assert_eq!(encoded["quotes"].as_array().unwrap().len(), 2);
    assert_eq!(from_value::<ChatMessage>(encoded), msg_multi);
}

fn sample_account_picker_block() -> opensecond_api::connections::AccountPickerBlock {
    opensecond_api::connections::AccountPickerBlock {
        request_id: "pick-1".to_owned(),
        connector: "gmail".to_owned(),
        connector_label: "Gmail".to_owned(),
        question: "Send from which account?".to_owned(),
        summary: Some("To: Marco Costa · \"Can you start on the 12th?\"".to_owned()),
        action_verb: Some("Send from".to_owned()),
        preview_label: Some("Show the email".to_owned()),
        preview_body: Some("Hi Marco, can you start on the 12th instead?".to_owned()),
        project_key: Some("kitchen".to_owned()),
        project_label: Some("Kitchen".to_owned()),
        approval_id: None,
        approval_payload_hash: None,
        task_id: None,
        options: vec![opensecond_api::connections::AccountPickerOption {
            connection_id: "gmail:personal".to_owned(),
            label: "Personal".to_owned(),
            account: Some("personal@example.com".to_owned()),
            reason: Some("The quote came here".to_owned()),
            recommended: true,
        }],
        resolved_connection_id: None,
    }
}

fn sample_decision_block() -> opensecond_api::chat::DecisionCardBlock {
    use opensecond_api::chat::DecisionCardState;
    use opensecond_api::choices::{Choice, ChoiceField};
    use opensecond_api::time::Timestamp;

    opensecond_api::chat::DecisionCardBlock {
        ask_id: Some(MessageId::new(99)),
        task_id: Some(TaskId::new(12)),
        thread_id: Some(RoomId::new(34)),
        session_id: Some("r-1a2b3c4d".to_owned()),
        action: Some("Approve migration".to_owned()),
        question: "Should we proceed with rollout?".to_owned(),
        options: vec!["Proceed".to_owned(), "Hold".to_owned()],
        choices: Some(vec![
            Choice {
                label: "Proceed".to_owned(),
                title: Some("Option A · Proceed".to_owned()),
                summary: Some("Zero downtime".to_owned()),
                why: Some("Keeps schedule on track".to_owned()),
                fields: Some(vec![ChoiceField {
                    key: "Risk".to_owned(),
                    value: "Low".to_owned(),
                }]),
                ..Choice::default()
            },
            Choice {
                label: "Hold".to_owned(),
                title: Some("Option B · Hold".to_owned()),
                summary: Some("Wait for next window".to_owned()),
                ..Choice::default()
            },
        ]),
        notes: Some(vec![
            "Starts rollout immediately".to_owned(),
            "Keeps current release".to_owned(),
        ]),
        context: Some("Window opens today".to_owned()),
        brief: Some(vec!["Zero schema breakage".to_owned()]),
        recommend: Some(0),
        draft: None,
        chat: None,
        kind: Some(opensecond_api::tasks::AskKind::Approve),
        multi_select: false,
        urgency: None,
        asked: Some(Timestamp::new("2026-12-17T09:00:00.000Z")),
        checked: Some(Timestamp::new("2026-12-17T10:00:00.000Z")),
        state: Some(DecisionCardState::Open),
        answered_choice: None,
        answered_at: None,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "declarative fixture listing every MessageBlock variant"
)]
fn sample_message_blocks() -> Vec<opensecond_api::chat::MessageBlock> {
    use opensecond_api::chat::MessageBlock;
    use opensecond_api::ids::TaskId;
    use opensecond_api::onboarding::{
        AgentsIntroBlock, ConnectAppsBlock, FirstStepsBlock, HostingChoiceOption,
        HostingChoicesBlock, HostingMode, HowTasksWorkBlock, MemoryIntroBlock,
        OnboardingAgentExample, OnboardingConnectorCard, OnboardingMemoryLayer, OnboardingStage,
        OnboardingStepId, OnboardingStepState, OnboardingStepStatus, OnboardingTaskPillar,
        PhonePairQrBlock,
    };
    use opensecond_api::time::Timestamp;
    use serde_json::json;

    vec![
        MessageBlock::FirstSteps(FirstStepsBlock {
            stage: OnboardingStage::New,
            done_count: 1,
            total_count: 9,
            required_done_count: 1,
            required_total_count: 7,
            next_step_id: Some(OnboardingStepId::ConnectApps),
            dismissed: false,
            completed: false,
            steps: vec![OnboardingStepState {
                id: OnboardingStepId::ConnectAi,
                title: "Connect AI".to_owned(),
                summary: "Choose a provider".to_owned(),
                optional: false,
                status: OnboardingStepStatus::Done,
                live_done: true,
                detail: "Ready".to_owned(),
                can_ack: false,
            }],
        }),
        MessageBlock::ConnectApps(ConnectAppsBlock {
            connected_count: 1,
            catalog_total_count: 18,
            featured: vec![OnboardingConnectorCard {
                id: "gmail".to_owned(),
                title: "Gmail".to_owned(),
                description: "Read and search mail".to_owned(),
                connected: true,
                connection_ids: vec!["gmail:work".to_owned()],
            }],
            browse_route: "/connections".to_owned(),
        }),
        MessageBlock::AgentsIntro(AgentsIntroBlock {
            custom_agents_count: 0,
            acknowledged: false,
            highlights: vec!["Scoped tools".to_owned()],
            examples: vec![OnboardingAgentExample {
                name: "Inbox".to_owned(),
                role: "Triage".to_owned(),
                summary: "Sort incoming mail".to_owned(),
            }],
        }),
        MessageBlock::MemoryIntro(MemoryIntroBlock {
            facts_count: 2,
            rules_count: 1,
            acknowledged: false,
            layers: vec![OnboardingMemoryLayer {
                title: "Facts".to_owned(),
                summary: "Markdown cards".to_owned(),
            }],
        }),
        MessageBlock::HostingChoices(HostingChoicesBlock {
            current_mode: HostingMode::Local,
            workspace_role: "primary".to_owned(),
            paired_devices_count: 1,
            paired_machines_count: 0,
            remote_reachable: false,
            options: vec![HostingChoiceOption {
                mode: HostingMode::Local,
                title: "Local".to_owned(),
                summary: "Runs on this computer".to_owned(),
                current: true,
                available: true,
                url: None,
            }],
        }),
        MessageBlock::PhonePairQr(PhonePairQrBlock {
            mobile_paired: false,
            code: Some("ABCD-EFGH".to_owned()),
            link: Some("https://opensecond.ai/pair#id=1&code=ABCD-EFGH".to_owned()),
            expires_at: Some(Timestamp::new("2026-12-17T10:10:00.000Z")),
            note: None,
        }),
        MessageBlock::HowTasksWork(HowTasksWorkBlock {
            task_id: Some(TaskId::new(1)),
            task_title: Some("First task".to_owned()),
            pillars: vec![OnboardingTaskPillar {
                title: "Threads".to_owned(),
                summary: "Each task has its own thread".to_owned(),
            }],
        }),
        MessageBlock::AccountPicker(Box::new(sample_account_picker_block())),
        MessageBlock::Decision(Box::new(sample_decision_block())),
        MessageBlock::DelegationGroup(Box::new(opensecond_api::delegation::DelegationGroupBlock {
            group_id: "grp-1".to_owned(),
            parent_thread_id: RoomId::new(10),
            summary_title: Some("Parallel batch".to_owned()),
            rollup_policy: opensecond_api::delegation::RollupPolicy::OnAllSiblingsTerminal,
            completed: 1,
            failed: 0,
            canceled: 0,
            total: 1,
            children: vec![opensecond_api::delegation::DelegationGroupBlockChild {
                thread_id: RoomId::new(11),
                title: "Child A".to_owned(),
                assignee_agent_id: Some(opensecond_api::ids::ConfiguredAgentId::new("coder")),
                state: opensecond_api::delegation::DelegationState::Completed,
                depth: 1,
                fence_token: 1,
                budget_allocated_cents: Some(250),
                budget_spent_cents: 120,
            }],
        })),
        MessageBlock::Unknown {
            kind: "future_card".to_owned(),
            payload: json!({ "version": 2, "items": [1, 2] }),
        },
    ]
}

#[test]
fn chat_message_blocks_round_trip_all_variants_and_unknown_fallback() {
    use opensecond_api::chat::{ChatMessage, MessageBlock};
    use serde_json::json;

    let msg_empty: ChatMessage = from_value(json!({
        "id": 30,
        "mine": false,
        "text": "hello",
        "time": "now",
        "at": "2026-12-17T10:00:00.000Z"
    }));
    assert_eq!(msg_empty.blocks, Vec::<MessageBlock>::new());
    assert!(
        serde_json::to_value(&msg_empty)
            .unwrap()
            .get("blocks")
            .is_none()
    );

    let blocks = sample_message_blocks();
    for block in &blocks {
        let payload_json = block.payload_json().unwrap();
        let restored = MessageBlock::from_stored(block.kind(), &payload_json).unwrap();
        assert_eq!(&restored, block);
    }

    let msg_with_blocks = ChatMessage {
        blocks,
        ..msg_empty
    };
    let encoded = serde_json::to_value(&msg_with_blocks).unwrap();
    assert_eq!(encoded["blocks"].as_array().unwrap().len(), 11);
    assert_eq!(from_value::<ChatMessage>(encoded), msg_with_blocks);
}

#[test]
fn decision_card_block_round_trips_ask_link_fields_and_accepts_legacy_payload() {
    use opensecond_api::chat::{DecisionCardBlock, DecisionCardState};
    use opensecond_api::time::Timestamp;
    use serde_json::json;

    let mut full = sample_decision_block();
    full.state = Some(DecisionCardState::Answered);
    full.answered_choice = Some("Proceed".to_owned());
    full.answered_at = Some(Timestamp::new("2026-12-17T10:30:00.000Z"));
    let encoded = serde_json::to_value(&full).unwrap();
    assert_eq!(encoded["askId"], 99);
    assert_eq!(encoded["choices"].as_array().unwrap().len(), 2);
    assert_eq!(encoded["notes"].as_array().unwrap().len(), 2);
    assert_eq!(encoded["context"], "Window opens today");
    assert_eq!(encoded["asked"], "2026-12-17T09:00:00.000Z");
    assert_eq!(encoded["checked"], "2026-12-17T10:00:00.000Z");
    assert_eq!(encoded["state"], "answered");
    assert_eq!(encoded["answeredChoice"], "Proceed");
    assert_eq!(encoded["answeredAt"], "2026-12-17T10:30:00.000Z");
    assert_eq!(from_value::<DecisionCardBlock>(encoded), full);

    let legacy: DecisionCardBlock = from_value(json!({
        "taskId": 12,
        "threadId": 34,
        "question": "Continue?",
        "options": ["Yes", "No"]
    }));
    assert_eq!(legacy.ask_id, None);
    assert_eq!(legacy.choices, None);
    assert_eq!(legacy.notes, None);
    assert_eq!(legacy.context, None);
    assert_eq!(legacy.asked, None);
    assert_eq!(legacy.checked, None);
    assert_eq!(legacy.state, None);
    assert_eq!(legacy.answered_choice, None);
    assert_eq!(legacy.answered_at, None);
}

#[test]
fn issue_message_blocks_round_trip() {
    use opensecond_api::chat::{ChatMessage, MessageBlock};
    use opensecond_api::issues::{
        IssueCardBlock, IssueDuplicateBlock, IssueListBlock, IssueListItem,
    };
    use opensecond_api::tasks::TaskStatus;
    use serde_json::json;

    let blocks = vec![
        MessageBlock::IssueCard(Box::new(IssueCardBlock {
            task_id: TaskId::new(19),
            key: "T-19".to_owned(),
            title: "Push tokens expire overnight on iOS".to_owned(),
            body: Some("Fixed and ready for TestFlight.".to_owned()),
            status: TaskStatus::Waiting,
            assignee_agent_id: Some("theo".to_owned()),
            agent_name: Some("Theo".to_owned()),
            thread_room: Some(RoomId::new(9)),
            channel_id: Some(RoomId::new(4)),
            is_running: None,
            decision: None,
        })),
        MessageBlock::IssueList(Box::new(IssueListBlock {
            title: Some("Open issues".to_owned()),
            items: vec![IssueListItem {
                task_id: TaskId::new(19),
                key: "T-19".to_owned(),
                title: "Push tokens expire overnight on iOS".to_owned(),
                status: TaskStatus::Working,
                assignee_agent_id: Some("main".to_owned()),
                agent_name: Some("Juniper".to_owned()),
                thread_room: None,
                channel_id: Some(RoomId::new(4)),
                is_running: Some(true),
            }],
        })),
        MessageBlock::IssueDuplicate(Box::new(IssueDuplicateBlock {
            candidate_text: "iOS push notifications keep expiring".to_owned(),
            existing_task_id: TaskId::new(19),
            existing_key: "T-19".to_owned(),
            existing_title: "Push tokens expire overnight on iOS".to_owned(),
            existing_status: TaskStatus::Waiting,
            existing_assignee_agent_id: Some("theo".to_owned()),
            existing_agent_name: Some("Theo".to_owned()),
            existing_thread_room: Some(RoomId::new(9)),
            source_room_id: Some(RoomId::new(4)),
            source_message_id: Some(MessageId::new(101)),
            resolved_action: None,
            created_task_id: None,
            created_key: None,
        })),
    ];

    let msg: ChatMessage = from_value(json!({
        "id": 200,
        "mine": false,
        "text": "2 open",
        "time": "now",
        "at": "2026-12-24T19:00:00.000Z"
    }));
    let with_blocks = ChatMessage { blocks, ..msg };
    let encoded = serde_json::to_value(&with_blocks).unwrap();
    assert_eq!(encoded["blocks"][0]["kind"], "issue_card");
    assert_eq!(encoded["blocks"][1]["kind"], "issue_list");
    assert_eq!(encoded["blocks"][2]["kind"], "issue_duplicate");
    assert_eq!(from_value::<ChatMessage>(encoded), with_blocks);
}
