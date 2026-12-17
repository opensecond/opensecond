//! Deterministic builders for structured `MessageBlock` cards and guided `SuggestedReply` turns.

use opensecond_api::chat::{MessageBlock, SuggestedReply};
use opensecond_api::ids::TaskId as ApiTaskId;
use opensecond_api::onboarding::{
    AgentsIntroBlock, ConnectAppsBlock, FirstStepsBlock, HostingChoiceOption, HostingChoicesBlock,
    HostingMode, HowTasksWorkBlock, MemoryIntroBlock, OnboardingAgentExample,
    OnboardingConnectorCard, OnboardingMemoryLayer, OnboardingStateResponse, OnboardingStepId,
    OnboardingStepOpenMode, OnboardingTaskPillar, PhonePairQrBlock,
};
use opensecond_plugin_sdk::{MintedPairingLink, WorkspaceReadinessSnapshot};

pub(crate) struct BuiltStepTurn {
    pub mode: OnboardingStepOpenMode,
    pub user_text: String,
    pub assistant_text: String,
    pub blocks: Vec<MessageBlock>,
    pub suggested_replies: Vec<SuggestedReply>,
}

pub(crate) fn initial_greeting_text() -> String {
    "Welcome to OpenSecond. Your First Steps checklist tracks live workspace readiness as you \
     connect AI, apps, tasks, and devices."
        .to_owned()
}

pub(crate) fn initial_suggested_replies() -> Vec<SuggestedReply> {
    vec![
        chip(
            "Connect AI",
            "Help me connect my AI provider or subscription",
        ),
        chip(
            "Connect apps",
            "Show me which apps and MCP servers I can connect",
        ),
        chip("Run first task", "Let's create my first task"),
    ]
}

pub(crate) fn first_steps_block(state: &OnboardingStateResponse) -> MessageBlock {
    MessageBlock::FirstSteps(FirstStepsBlock {
        stage: state.stage,
        done_count: state.done_count,
        total_count: state.total_count,
        required_done_count: state.required_done_count,
        required_total_count: state.required_total_count,
        next_step_id: state.next_step_id,
        dismissed: state.dismissed,
        completed: state.completed,
        steps: state.steps.clone(),
    })
}

pub(crate) fn connect_apps_block(snap: &WorkspaceReadinessSnapshot) -> MessageBlock {
    let featured = if snap.featured_connectors.is_empty() {
        default_featured_connectors()
    } else {
        snap.featured_connectors
            .iter()
            .map(|c| OnboardingConnectorCard {
                id: c.id.clone(),
                title: c.title.clone(),
                description: c.description.clone(),
                connected: c.connected,
                connection_ids: c.connection_ids.clone(),
            })
            .collect()
    };
    let catalog_total_count = snap
        .catalog_total_count
        .max(u32::try_from(featured.len()).unwrap_or(u32::MAX));
    MessageBlock::ConnectApps(ConnectAppsBlock {
        connected_count: snap.non_ai_connections_count,
        catalog_total_count,
        featured,
        browse_route: opensecond_api::connection_catalog::CATALOG.to_owned(),
    })
}

pub(crate) fn agents_intro_block(
    snap: &WorkspaceReadinessSnapshot,
    acknowledged: bool,
) -> MessageBlock {
    MessageBlock::AgentsIntro(AgentsIntroBlock {
        custom_agents_count: snap.custom_agents_count,
        acknowledged,
        highlights: vec![
            "Every agent gets an explicit tool and Space boundary instead of unrestricted access."
                .to_owned(),
            "Outbound writes and external actions pause behind the approval gate unless allowed."
                .to_owned(),
            "Agents collaborate in dedicated rooms and threads while sharing your core memory."
                .to_owned(),
        ],
        examples: vec![
            OnboardingAgentExample {
                name: "Inbox Triage".to_owned(),
                role: "Mail & calendar coordinator".to_owned(),
                summary: "Reads incoming threads, flags urgent follow-ups, and drafts replies."
                    .to_owned(),
            },
            OnboardingAgentExample {
                name: "Code Reviewer".to_owned(),
                role: "Engineering specialist".to_owned(),
                summary: "Inspects pull requests, runs checks, and summarizes architectural risk."
                    .to_owned(),
            },
            OnboardingAgentExample {
                name: "Research Briefs".to_owned(),
                role: "Background analyst".to_owned(),
                summary: "Synthesizes docs and notes into concise, source-linked briefings."
                    .to_owned(),
            },
        ],
    })
}

pub(crate) fn memory_intro_block(
    snap: &WorkspaceReadinessSnapshot,
    acknowledged: bool,
) -> MessageBlock {
    MessageBlock::MemoryIntro(MemoryIntroBlock {
        facts_count: snap.user_facts_count,
        rules_count: snap.user_rules_count,
        acknowledged,
        layers: vec![
            OnboardingMemoryLayer {
                title: "Facts & Preferences".to_owned(),
                summary: "Durable personal context about people, projects, and preferences that \
                          you can inspect, edit, or forget anytime."
                    .to_owned(),
            },
            OnboardingMemoryLayer {
                title: "Standing Rules".to_owned(),
                summary: "Explicit instructions and corrections learned from your feedback across \
                          turns."
                    .to_owned(),
            },
            OnboardingMemoryLayer {
                title: "Task & Episode Recall".to_owned(),
                summary: "Searchable work history scoped to Spaces so past decisions stay easy to \
                          find."
                    .to_owned(),
            },
        ],
    })
}

pub(crate) fn hosting_choices_block(snap: &WorkspaceReadinessSnapshot) -> MessageBlock {
    let mut options = vec![
        HostingChoiceOption {
            mode: HostingMode::Local,
            title: "Local (This Computer)".to_owned(),
            summary: "Run everything directly on your primary workstation with local storage and \
                      private device keys."
                .to_owned(),
            current: snap.hosting.current_mode == HostingMode::Local,
            available: true,
            url: None,
        },
        HostingChoiceOption {
            mode: HostingMode::SelfHosted,
            title: "Self-Hosted Server".to_owned(),
            summary: "Promote an always-on Linux or Mac server as your primary workspace host and \
                      connect multiple devices or runners."
                .to_owned(),
            current: snap.hosting.current_mode == HostingMode::SelfHosted,
            available: true,
            url: None,
        },
    ];
    if let Some(hosted) = &snap.hosting.hosted_provider {
        options.push(HostingChoiceOption {
            mode: HostingMode::Hosted,
            title: hosted.name.clone(),
            summary: hosted.summary.clone(),
            current: snap.hosting.current_mode == HostingMode::Hosted,
            available: true,
            url: hosted.url.clone(),
        });
    } else if snap.hosting.current_mode == HostingMode::Hosted {
        options.push(HostingChoiceOption {
            mode: HostingMode::Hosted,
            title: "Hosted Provider".to_owned(),
            summary: "This workspace is configured to run on an external hosted provider."
                .to_owned(),
            current: true,
            available: true,
            url: None,
        });
    }
    MessageBlock::HostingChoices(HostingChoicesBlock {
        current_mode: snap.hosting.current_mode,
        workspace_role: snap.hosting.workspace_role.clone(),
        paired_devices_count: snap.hosting.paired_devices_count,
        paired_machines_count: snap.hosting.paired_machines_count,
        remote_reachable: snap.hosting.remote_reachable,
        options,
    })
}

pub(crate) fn phone_pair_qr_block(
    snap: &WorkspaceReadinessSnapshot,
    minted: Result<MintedPairingLink, String>,
) -> MessageBlock {
    match minted {
        Ok(issued) => {
            let note = issued.note.or_else(|| {
                if snap.mobile_paired {
                    Some(
                        "A phone is already paired; scan or enter this code to pair another \
                         device."
                            .to_owned(),
                    )
                } else {
                    None
                }
            });
            MessageBlock::PhonePairQr(PhonePairQrBlock {
                mobile_paired: snap.mobile_paired,
                code: Some(issued.code),
                link: issued.link,
                expires_at: Some(issued.expires_at),
                note,
            })
        }
        Err(reason) => MessageBlock::PhonePairQr(PhonePairQrBlock {
            mobile_paired: snap.mobile_paired,
            code: None,
            link: None,
            expires_at: None,
            note: Some(reason),
        }),
    }
}

pub(crate) fn how_tasks_work_block(
    task_id: Option<ApiTaskId>,
    task_title: Option<String>,
) -> MessageBlock {
    MessageBlock::HowTasksWork(HowTasksWorkBlock {
        task_id,
        task_title,
        pillars: vec![
            OnboardingTaskPillar {
                title: "Dedicated Thread".to_owned(),
                summary: "Each task keeps its own workspace thread, plan checklist, and artifacts \
                          without cluttering # Main."
                    .to_owned(),
            },
            OnboardingTaskPillar {
                title: "Pause & Ask".to_owned(),
                summary: "When a task needs clarification or permission for an outward action, it \
                          waits cleanly under Needs You."
                    .to_owned(),
            },
            OnboardingTaskPillar {
                title: "Live Progress".to_owned(),
                summary: "Plans, file outputs, and completion stream in real time across desktop \
                          and mobile."
                    .to_owned(),
            },
        ],
    })
}

pub(crate) fn build_step_turn(
    step_id: OnboardingStepId,
    snap: &WorkspaceReadinessSnapshot,
    state: &OnboardingStateResponse,
    minted: Option<Result<MintedPairingLink, String>>,
) -> BuiltStepTurn {
    match step_id {
        OnboardingStepId::ConnectApps => turn_connect_apps(snap),
        OnboardingStepId::MeetAgents => turn_meet_agents(snap, state),
        OnboardingStepId::Memory => turn_memory(snap, state),
        OnboardingStepId::HostingDevices => turn_hosting_devices(snap),
        OnboardingStepId::PhoneApp => turn_phone_app(snap, minted),
        OnboardingStepId::ConnectAi => turn_connect_ai(snap),
        OnboardingStepId::FirstTask => turn_first_task(),
        OnboardingStepId::Spaces => turn_spaces(),
        OnboardingStepId::Goals => turn_goals(),
    }
}

fn turn_connect_apps(snap: &WorkspaceReadinessSnapshot) -> BuiltStepTurn {
    BuiltStepTurn {
        mode: OnboardingStepOpenMode::InstantBlock,
        user_text: "Show me which apps I can connect.".to_owned(),
        assistant_text: format!(
            "You currently have {} connected across {} catalog entries.",
            snap.non_ai_connections_count, snap.catalog_total_count
        ),
        blocks: vec![connect_apps_block(snap)],
        suggested_replies: vec![
            chip("Skip for now", "Skip connecting apps for now"),
            chip("Back to checklist", "Show my First Steps checklist"),
        ],
    }
}

fn turn_meet_agents(
    snap: &WorkspaceReadinessSnapshot,
    state: &OnboardingStateResponse,
) -> BuiltStepTurn {
    let acknowledged = is_done_or_ack(state, OnboardingStepId::MeetAgents);
    BuiltStepTurn {
        mode: OnboardingStepOpenMode::InstantBlock,
        user_text: "Tell me how agents work in OpenSecond.".to_owned(),
        assistant_text: "Agents split specialized workflows into scoped roles with \
                         explicit tool and approval boundaries."
            .to_owned(),
        blocks: vec![agents_intro_block(snap, acknowledged)],
        suggested_replies: vec![
            chip("Create a custom agent", "Help me create a custom agent"),
            chip("Back to checklist", "Show my First Steps checklist"),
        ],
    }
}

fn turn_memory(
    snap: &WorkspaceReadinessSnapshot,
    state: &OnboardingStateResponse,
) -> BuiltStepTurn {
    let acknowledged = is_done_or_ack(state, OnboardingStepId::Memory);
    BuiltStepTurn {
        mode: OnboardingStepOpenMode::InstantBlock,
        user_text: "How does memory work?".to_owned(),
        assistant_text: format!(
            "OpenSecond stores {} facts and {} standing rules under your direct control.",
            snap.user_facts_count, snap.user_rules_count
        ),
        blocks: vec![memory_intro_block(snap, acknowledged)],
        suggested_replies: vec![
            chip(
                "Save a rule",
                "Save a standing rule for how I like answers formatted",
            ),
            chip("Save a fact", "Remember a fact about my work preferences"),
        ],
    }
}

fn turn_hosting_devices(snap: &WorkspaceReadinessSnapshot) -> BuiltStepTurn {
    BuiltStepTurn {
        mode: OnboardingStepOpenMode::InstantBlock,
        user_text: "Show hosting options and connected devices.".to_owned(),
        assistant_text: format!(
            "Currently running in {} mode with {} paired device(s) and {} paired machine(s).",
            match snap.hosting.current_mode {
                HostingMode::Local => "local",
                HostingMode::SelfHosted => "self-hosted",
                HostingMode::Hosted => "hosted",
            },
            snap.hosting.paired_devices_count,
            snap.hosting.paired_machines_count,
        ),
        blocks: vec![hosting_choices_block(snap)],
        suggested_replies: vec![
            chip("Pair phone", "Show my phone pairing QR code"),
            chip("Back to checklist", "Show my First Steps checklist"),
        ],
    }
}

fn turn_phone_app(
    snap: &WorkspaceReadinessSnapshot,
    minted: Option<Result<MintedPairingLink, String>>,
) -> BuiltStepTurn {
    let block = phone_pair_qr_block(
        snap,
        minted.unwrap_or_else(|| Err("Pairing code not requested.".to_owned())),
    );
    BuiltStepTurn {
        mode: OnboardingStepOpenMode::InstantBlock,
        user_text: "Let's pair the phone app.".to_owned(),
        assistant_text: if snap.mobile_paired {
            "Your mobile device is paired. Here is a fresh code if you want to link \
             another phone."
                .to_owned()
        } else {
            "Scan this QR link or enter the one-time code in OpenSecond Mobile to pair.".to_owned()
        },
        blocks: vec![block],
        suggested_replies: vec![chip("Check status", "Check my First Steps progress")],
    }
}

fn turn_connect_ai(snap: &WorkspaceReadinessSnapshot) -> BuiltStepTurn {
    BuiltStepTurn {
        mode: OnboardingStepOpenMode::GuidedPrompt,
        user_text: "Help me connect my AI provider.".to_owned(),
        assistant_text: if snap.ai.ready {
            format!(
                "AI is already connected ({}). Would you like to switch providers or add a \
                 failover pool?",
                snap.ai.detail
            )
        } else {
            "Pick how you want OpenSecond to think: connect Claude Code CLI, Anthropic, \
             OpenAI, Google Gemini, or a local OpenAI-compatible model in Settings -> \
             Providers."
                .to_owned()
        },
        blocks: Vec::new(),
        suggested_replies: vec![
            chip("Use Claude", "Guide me through setting up Claude"),
            chip(
                "Use OpenAI or local model",
                "Set up an OpenAI or local compatible model",
            ),
        ],
    }
}

fn turn_first_task() -> BuiltStepTurn {
    BuiltStepTurn {
        mode: OnboardingStepOpenMode::GuidedPrompt,
        user_text: "Help me run my first task.".to_owned(),
        assistant_text: "Tell me one real thing on your plate right now—an inbox triage, a \
                         research brief, or a workspace cleanup—and I will spin it up as a \
                         tracked task."
            .to_owned(),
        blocks: Vec::new(),
        suggested_replies: vec![
            chip(
                "Summarize workspace status",
                "Create a task to summarize my open priorities",
            ),
            chip(
                "Draft weekly plan",
                "Create a task to draft my plan for this week",
            ),
            chip(
                "Draft an email checklist",
                "Create a task to build a reusable email triage checklist",
            ),
        ],
    }
}

fn turn_spaces() -> BuiltStepTurn {
    BuiltStepTurn {
        mode: OnboardingStepOpenMode::GuidedPrompt,
        user_text: "Help me set up Spaces.".to_owned(),
        assistant_text: "Spaces isolate connections, memories, and rooms between contexts \
                         such as Personal, Work, or a specific project. What Space should we \
                         add?"
            .to_owned(),
        blocks: Vec::new(),
        suggested_replies: vec![
            chip(
                "Create Work Space",
                "Create a Work space for my job projects",
            ),
            chip("Create Engineering Space", "Create an Engineering space"),
            chip("Skip optional step", "Skip creating extra Spaces for now"),
        ],
    }
}

fn turn_goals() -> BuiltStepTurn {
    BuiltStepTurn {
        mode: OnboardingStepOpenMode::GuidedPrompt,
        user_text: "Help me set a goal.".to_owned(),
        assistant_text: "Goals live on your Goals Compass so tasks and nudges stay aligned \
                         with your top priorities. What outcome are you aiming for over the \
                         next few weeks?"
            .to_owned(),
        blocks: Vec::new(),
        suggested_replies: vec![
            chip(
                "Ship project milestone",
                "Track a goal to ship our next milestone on schedule",
            ),
            chip(
                "Reclaim focus time",
                "Track a goal to protect deep focus hours every week",
            ),
            chip("Skip optional step", "Skip setting goals for now"),
        ],
    }
}

fn is_done_or_ack(state: &OnboardingStateResponse, step_id: OnboardingStepId) -> bool {
    state
        .steps
        .iter()
        .find(|s| s.id == step_id)
        .is_some_and(|s| s.status == opensecond_api::onboarding::OnboardingStepStatus::Done)
}

fn default_featured_connectors() -> Vec<OnboardingConnectorCard> {
    vec![
        OnboardingConnectorCard {
            id: "gmail".to_owned(),
            title: "Gmail".to_owned(),
            description: "Read, search, and draft email threads with approval checks.".to_owned(),
            connected: false,
            connection_ids: Vec::new(),
        },
        OnboardingConnectorCard {
            id: "google-calendar".to_owned(),
            title: "Google Calendar".to_owned(),
            description: "Track upcoming meetings and schedule blocks cleanly.".to_owned(),
            connected: false,
            connection_ids: Vec::new(),
        },
        OnboardingConnectorCard {
            id: "slack".to_owned(),
            title: "Slack".to_owned(),
            description: "Monitor channels, summarize threads, and prepare replies.".to_owned(),
            connected: false,
            connection_ids: Vec::new(),
        },
        OnboardingConnectorCard {
            id: "notion".to_owned(),
            title: "Notion".to_owned(),
            description: "Query notes, databases, and project documentation via MCP.".to_owned(),
            connected: false,
            connection_ids: Vec::new(),
        },
    ]
}

fn chip(label: &str, text: &str) -> SuggestedReply {
    SuggestedReply {
        label: label.to_owned(),
        message: Some(text.to_owned()),
    }
}
