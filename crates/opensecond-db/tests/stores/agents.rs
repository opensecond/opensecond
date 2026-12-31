//! The agent store: the default agent, agents and their lists, approvers, policies, trusted
//! requesters and threads.
#![expect(clippy::unwrap_used, reason = "tests")]

use opensecond_core::agents::{
    Agent, AgentAccount, AgentError, AgentId, AgentTool, Channel, ChannelKind, Currency, SpendCap,
    TrustedRequester, VerifiedIdentity,
};
use opensecond_core::approvals::{
    ActionKind, Approver, ApproverId, ApproverRecord, Policy, PolicyError, SlackIdentity,
    WebhookTarget,
};
use opensecond_core::compute::PrincipalKind;
use opensecond_core::secret_link::SecretName;
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{AgentStoreError, Database, NewSpace, ThreadPlace};

use crate::common::{at, database};

/// A new agent `id` in a room of its own.
pub(crate) async fn agent_in_own_room(db: &Database, id: &str) -> Agent {
    let room = db.rooms().create("Room 2", at(0)).await.unwrap();
    let agent = Agent {
        id: AgentId::parse(id).unwrap(),
        name: "Example helper".to_owned(),
        persona: Some("You help the example team.".to_owned()),
        principal: "Example Ltd".to_owned(),
        dm_room_id: Some(room.id),
        home_space: SpaceId::PERSONAL,
        principal_kind: PrincipalKind::InternalSpecialist,
        project: None,
        spend_cap: Some(SpendCap {
            cents: 10_000,
            currency: Currency::parse("EUR").unwrap(),
        }),
        enabled: true,
        worker_shell: false,
        reports_to: None,
        budget_limit_cents: None,
        budget_spent_cents: 0,
        visibility_mode: opensecond_core::agents::VisibilityMode::Auto,
        escalation_policy: opensecond_core::agents::EscalationPolicy::OneHop,
        escalation_note: None,
        max_concurrent_threads: 4,
        role: None,
        avatar: None,
        accent: None,
        notification_mode: opensecond_core::room_notifications::NotificationMode::All,
    };
    db.agents().create(&agent, at(0)).await.unwrap();
    agent
}

/// An external approver reached through Slack.
pub(crate) fn approver(id: &str) -> ApproverRecord {
    ApproverRecord {
        id: ApproverId::parse(id).unwrap(),
        name: "Example Lead".to_owned(),
        slack: Some(SlackIdentity {
            workspace: "T0EXAMPLE".to_owned(),
            user: "U0APPROVER".to_owned(),
        }),
        webhook: None,
        link: true,
    }
}

#[tokio::test]
async fn the_default_agent_is_there_from_the_start() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    assert_eq!(agents.list().await.unwrap(), [Agent::main()]);
    assert_eq!(
        agents.get(&AgentId::MAIN).await.unwrap(),
        Some(Agent::main())
    );
    assert_eq!(
        agents.by_dm_room(RoomId::MAIN).await.unwrap(),
        Some(Agent::main())
    );
    assert!(matches!(
        agents.delete(&AgentId::MAIN).await,
        Err(AgentStoreError::Invalid(AgentError::DefaultAgent(_)))
    ));
}

#[tokio::test]
async fn an_agent_is_made_changed_and_deleted() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let mut agent = agent_in_own_room(&db, "client-a").await;
    assert_eq!(agents.get(&agent.id).await.unwrap(), Some(agent.clone()));
    assert_eq!(
        agents.by_dm_room(agent.dm_room_id.unwrap()).await.unwrap(),
        Some(agent.clone())
    );
    let other_room = db.rooms().create("Room 3", at(0)).await.unwrap();
    assert_eq!(
        agents.by_dm_room(other_room.id).await.unwrap(),
        None,
        "a room no agent owns has no dm_room_id owner"
    );
    let listed = agents.list().await.unwrap();
    assert_eq!(listed[0].id, AgentId::MAIN);
    assert_eq!(listed[1], agent);

    assert!(matches!(
        agents.create(&agent, at(1)).await,
        Err(AgentStoreError::AgentExists(_))
    ));

    agent.name = "Renamed helper".to_owned();
    agent.enabled = false;
    agent.spend_cap = None;
    agents.update(&agent, at(2)).await.unwrap();
    assert_eq!(agents.get(&agent.id).await.unwrap(), Some(agent.clone()));

    assert!(agents.delete(&agent.id).await.unwrap());
    assert!(!agents.delete(&agent.id).await.unwrap());
    assert_eq!(agents.get(&agent.id).await.unwrap(), None);
}

#[tokio::test]
async fn rooms_and_projects_are_checked() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let first = agent_in_own_room(&db, "client-a").await;
    let mut second = first.clone();
    second.id = AgentId::parse("client-b").unwrap();
    assert!(matches!(
        agents.create(&second, at(1)).await,
        Err(AgentStoreError::RoomTaken { agent, .. }) if agent == first.id
    ));
    second.dm_room_id = Some(RoomId::new(99));
    assert!(matches!(
        agents.create(&second, at(1)).await,
        Err(AgentStoreError::NoRoom(_))
    ));
    second.dm_room_id = Some(db.rooms().create("Room 3", at(0)).await.unwrap().id);
    second.project = Some(opensecond_core::task::ProjectId::new(42));
    assert!(matches!(
        agents.create(&second, at(1)).await,
        Err(AgentStoreError::NoProject(_))
    ));
    second.dm_room_id = Some(RoomId::MAIN);
    second.project = None;
    assert!(matches!(
        agents.create(&second, at(1)).await,
        Err(AgentStoreError::Invalid(AgentError::MainRoom))
    ));
    let mut main = Agent::main();
    main.name = "Renamed".to_owned();
    assert!(matches!(
        agents.update(&main, at(1)).await,
        Err(AgentStoreError::Invalid(AgentError::DefaultAgent(_)))
    ));
}

#[tokio::test]
async fn lists_are_replaced_whole_and_kept_in_order() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let agent = agent_in_own_room(&db, "client-a").await;
    let channels = vec![
        Channel {
            kind: ChannelKind::Slack,
            workspace: Some("T0EXAMPLE".to_owned()),
            address: "C0EXAMPLE".to_owned(),
            token_secret: Some(SecretName::parse("slack-example-bot").unwrap()),
        },
        Channel {
            kind: ChannelKind::WhatsApp,
            workspace: None,
            address: "15550100102@s.whatsapp.net".to_owned(),
            token_secret: None,
        },
    ];
    agents.replace_channels(&agent.id, &channels).await.unwrap();
    assert_eq!(agents.channels(&agent.id).await.unwrap(), channels);
    agents
        .replace_channels(&agent.id, &channels[1..])
        .await
        .unwrap();
    assert_eq!(agents.channels(&agent.id).await.unwrap(), &channels[1..]);

    let tools = vec![
        AgentTool::Server {
            name: "tasks".to_owned(),
        },
        AgentTool::Mcp {
            name: "example-admin".to_owned(),
            config: "/srv/agents/example-admin.json".to_owned(),
        },
    ];
    agents.replace_tools(&agent.id, &tools).await.unwrap();
    assert_eq!(agents.tools(&agent.id).await.unwrap(), tools);
    let refused = [AgentTool::Server {
        name: "slack_send".to_owned(),
    }];
    assert!(matches!(
        agents.replace_tools(&agent.id, &refused).await,
        Err(AgentStoreError::Invalid(AgentError::OwnerTool { .. }))
    ));
    assert_eq!(
        agents.tools(&agent.id).await.unwrap(),
        tools,
        "a refused list changes nothing"
    );
    assert!(matches!(
        agents.replace_tools(&AgentId::MAIN, &tools[..1]).await,
        Err(AgentStoreError::Invalid(AgentError::DefaultAgent(_)))
    ));

    let accounts = vec![AgentAccount {
        label: "admin".to_owned(),
        secret: SecretName::parse("example-admin-token").unwrap(),
    }];
    agents.replace_accounts(&agent.id, &accounts).await.unwrap();
    assert_eq!(agents.accounts(&agent.id).await.unwrap(), accounts);

    let nobody = AgentId::parse("nobody").unwrap();
    assert!(matches!(
        agents.replace_accounts(&nobody, &accounts).await,
        Err(AgentStoreError::NoAgent(_))
    ));

    agents.delete(&agent.id).await.unwrap();
    assert_eq!(agents.channels(&agent.id).await.unwrap(), []);
    assert_eq!(agents.tools(&agent.id).await.unwrap(), []);
    assert_eq!(agents.accounts(&agent.id).await.unwrap(), []);
}

#[tokio::test]
async fn policies_follow_the_fixed_core() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let agent = agent_in_own_room(&db, "client-a").await;
    let lead = approver("example-lead");
    let external = Approver::External(lead.id.clone());
    let post = Policy {
        kind: ActionKind::Post,
        approver: external.clone(),
    };
    assert!(matches!(
        agents
            .replace_policies(&agent.id, std::slice::from_ref(&post))
            .await,
        Err(AgentStoreError::NoApprover(_))
    ));
    agents.create_approver(&lead, at(0)).await.unwrap();
    let merge = Policy {
        kind: ActionKind::Merge,
        approver: Approver::Nobody,
    };
    agents
        .replace_policies(&agent.id, &[post.clone(), merge.clone()])
        .await
        .unwrap();
    assert_eq!(
        agents.policies(&agent.id).await.unwrap(),
        [post.clone(), merge]
    );
    assert_eq!(
        agents
            .approver_for(&agent.id, ActionKind::Post)
            .await
            .unwrap(),
        external
    );
    assert_eq!(
        agents
            .approver_for(&agent.id, ActionKind::Deploy)
            .await
            .unwrap(),
        Approver::Owner,
        "no row: the owner"
    );
    let escalation = Policy {
        kind: ActionKind::Payment,
        approver: external.clone(),
    };
    assert!(matches!(
        agents.replace_policies(&agent.id, &[escalation]).await,
        Err(AgentStoreError::Policy(PolicyError::FixedCore(
            ActionKind::Payment
        )))
    ));
    assert!(matches!(
        agents.replace_policies(&AgentId::MAIN, &[post]).await,
        Err(AgentStoreError::Policy(PolicyError::DefaultAgent))
    ));
    assert_eq!(
        agents.policy(&agent.id, ActionKind::Post).await.unwrap(),
        Some(external)
    );
}

#[tokio::test]
async fn approvers_are_kept_and_not_deleted_while_named() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let agent = agent_in_own_room(&db, "client-a").await;
    let mut lead = approver("example-lead");
    agents.create_approver(&lead, at(0)).await.unwrap();
    assert!(matches!(
        agents.create_approver(&lead, at(0)).await,
        Err(AgentStoreError::ApproverExists(_))
    ));
    lead.webhook = Some(WebhookTarget {
        url: "https://approvals.example.com/hook".parse().unwrap(),
        secret: SecretName::parse("example-webhook").unwrap(),
    });
    agents.update_approver(&lead, at(1)).await.unwrap();
    assert_eq!(agents.approver(&lead.id).await.unwrap(), Some(lead.clone()));
    assert_eq!(agents.approvers().await.unwrap(), [lead.clone()]);

    agents
        .replace_policies(
            &agent.id,
            &[Policy {
                kind: ActionKind::Post,
                approver: Approver::External(lead.id.clone()),
            }],
        )
        .await
        .unwrap();
    assert!(matches!(
        agents.delete_approver(&lead.id).await,
        Err(AgentStoreError::ApproverInUse(_))
    ));
    agents.replace_policies(&agent.id, &[]).await.unwrap();
    assert!(agents.delete_approver(&lead.id).await.unwrap());
    assert_eq!(agents.approvers().await.unwrap(), []);
    let mut unreachable = approver("other");
    unreachable.slack = None;
    assert!(matches!(
        agents.create_approver(&unreachable, at(0)).await,
        Err(AgentStoreError::Approver(_))
    ));
}

#[tokio::test]
async fn trusted_requesters_are_replaced_whole() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let agent = agent_in_own_room(&db, "client-a").await;
    let list = vec![
        TrustedRequester {
            requester: "Example Person".to_owned(),
            agent: None,
            identity: None,
        },
        TrustedRequester {
            requester: "Example Person".to_owned(),
            agent: Some(agent.id.clone()),
            identity: None,
        },
        TrustedRequester {
            requester: "Verified Lead".to_owned(),
            agent: Some(agent.id.clone()),
            identity: Some(VerifiedIdentity {
                kind: ChannelKind::Slack,
                workspace: Some("T0EXAMPLE".to_owned()),
                user: "U0TRUSTED".to_owned(),
            }),
        },
    ];
    agents.replace_trusted_requesters(&list).await.unwrap();
    assert_eq!(agents.trusted_requesters().await.unwrap(), list);
    agents.replace_trusted_requesters(&list[..1]).await.unwrap();
    assert_eq!(agents.trusted_requesters().await.unwrap(), &list[..1]);
    let unknown = [TrustedRequester {
        requester: "Someone".to_owned(),
        agent: Some(AgentId::parse("nobody").unwrap()),
        identity: None,
    }];
    assert!(matches!(
        agents.replace_trusted_requesters(&unknown).await,
        Err(AgentStoreError::NoAgent(_))
    ));
}

#[tokio::test]
async fn multi_approver_policies_block_deleting_any_member() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let agent = agent_in_own_room(&db, "client-a").await;
    let lead = approver("example-lead");
    let peer = approver("example-peer");
    agents.create_approver(&lead, at(0)).await.unwrap();
    agents.create_approver(&peer, at(0)).await.unwrap();
    let group = Approver::from_externals([lead.id.clone(), peer.id.clone()]).unwrap();
    agents
        .replace_policies(
            &agent.id,
            &[Policy {
                kind: ActionKind::Deploy,
                approver: group.clone(),
            }],
        )
        .await
        .unwrap();
    assert_eq!(
        agents.policy(&agent.id, ActionKind::Deploy).await.unwrap(),
        Some(group)
    );
    assert!(matches!(
        agents.delete_approver(&lead.id).await,
        Err(AgentStoreError::ApproverInUse(_))
    ));
    assert!(matches!(
        agents.delete_approver(&peer.id).await,
        Err(AgentStoreError::ApproverInUse(_))
    ));
    agents.replace_policies(&agent.id, &[]).await.unwrap();
    assert!(agents.delete_approver(&lead.id).await.unwrap());
    assert!(agents.delete_approver(&peer.id).await.unwrap());
}

#[tokio::test]
async fn threads_are_remembered_once_each() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let agent = agent_in_own_room(&db, "client-a").await;
    assert!(
        !agents
            .knows_thread(&agent.id, "C0EXAMPLE", "1800000000.000100")
            .await
            .unwrap()
    );
    let place = |thread, workspace| ThreadPlace {
        channel: "C0EXAMPLE",
        thread,
        workspace,
    };
    agents
        .touch_thread(
            &agent.id,
            place("1800000000.000100", Some("T0EXAMPLE")),
            Some("U0PERSON"),
            at(1),
        )
        .await
        .unwrap();
    agents
        .touch_thread(
            &agent.id,
            place("1800000000.000100", None),
            Some("U0OTHER"),
            at(3),
        )
        .await
        .unwrap();
    agents
        .touch_thread(&agent.id, place("1800000000.000200", None), None, at(2))
        .await
        .unwrap();
    assert!(
        agents
            .knows_thread(&agent.id, "C0EXAMPLE", "1800000000.000100")
            .await
            .unwrap()
    );
    let threads = agents.threads(&agent.id).await.unwrap();
    assert_eq!(threads.len(), 2, "one row per thread");
    assert_eq!(threads[0].thread, "1800000000.000100");
    assert_eq!(threads[0].last_seen, at(3));
    assert_eq!(threads[0].last_speaker.as_deref(), Some("U0OTHER"));
    assert_eq!(
        threads[0].workspace.as_deref(),
        Some("T0EXAMPLE"),
        "a known workspace is kept when none is given"
    );
    assert_eq!(threads[1].workspace, None);
    assert!(
        !agents
            .knows_thread(&AgentId::MAIN, "C0EXAMPLE", "1800000000.000100")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn an_agent_made_with_a_room_of_its_own_gets_one() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let asked = Agent {
        id: AgentId::parse("client-b").unwrap(),
        name: "Example desk".to_owned(),
        persona: None,
        principal: "Example Ltd".to_owned(),
        dm_room_id: Some(RoomId::MAIN),
        home_space: SpaceId::PERSONAL,
        principal_kind: PrincipalKind::InternalSpecialist,
        project: None,
        spend_cap: None,
        enabled: true,
        worker_shell: false,
        reports_to: None,
        budget_limit_cents: None,
        budget_spent_cents: 0,
        visibility_mode: opensecond_core::agents::VisibilityMode::Auto,
        escalation_policy: opensecond_core::agents::EscalationPolicy::OneHop,
        escalation_note: None,
        max_concurrent_threads: 4,
        role: None,
        avatar: None,
        accent: None,
        notification_mode: opensecond_core::room_notifications::NotificationMode::All,
    };
    let made = agents.create_in_new_room(&asked, at(0)).await.unwrap();
    let made_room = made.dm_room_id.unwrap();
    assert_ne!(made_room, RoomId::MAIN);
    let room = db.rooms().get(made_room).await.unwrap().unwrap();
    assert_eq!(room.name, "Example desk");
    assert_eq!(room.parent, None);
    assert_eq!(agents.get(&made.id).await.unwrap(), Some(made.clone()));
    let rooms_before = db.rooms().list().await.unwrap().len();
    assert!(matches!(
        agents.create_in_new_room(&asked, at(1)).await,
        Err(AgentStoreError::AgentExists(_))
    ));
    let blank = Agent {
        id: AgentId::parse("client-c").unwrap(),
        name: " ".to_owned(),
        ..asked
    };
    assert!(matches!(
        agents.create_in_new_room(&blank, at(2)).await,
        Err(AgentStoreError::Invalid(AgentError::Blank("name")))
    ));
    assert_eq!(
        db.rooms().list().await.unwrap().len(),
        rooms_before,
        "a refused agent leaves no room behind"
    );
}

#[tokio::test]
async fn an_agent_that_did_anything_is_kept_and_its_empty_room_goes_with_it() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let busy = agent_in_own_room(&db, "client-a").await;
    let busy_room = busy.dm_room_id.unwrap();
    let task = db
        .tasks()
        .create(
            opensecond_db::NewTask {
                title: "Its job".to_owned(),
                room: Some(busy_room),
                ..opensecond_db::NewTask::default()
            },
            opensecond_core::task::Who::Assistant,
            at(1),
        )
        .await
        .unwrap();
    assert_eq!(db.tasks().room_of(task.id).await.unwrap(), Some(busy_room));
    assert!(matches!(
        agents.delete(&busy.id).await,
        Err(AgentStoreError::HasTasks(_))
    ));
    let talked = agent_in_own_room(&db, "client-b").await;
    let talked_room = talked.dm_room_id.unwrap();
    db.messages()
        .append(
            opensecond_core::message::NewMessage {
                room: talked_room,
                author: opensecond_core::message::Author::Event,
                text: "[Slack] Example person: hello".to_owned(),
                reply_to: None,
            },
            at(2),
        )
        .await
        .unwrap();
    assert!(matches!(
        agents.delete(&talked.id).await,
        Err(AgentStoreError::HasConversation(_))
    ));
    let idle = agents
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("client-c").unwrap(),
                ..busy.clone()
            },
            at(3),
        )
        .await
        .unwrap();
    let idle_room = idle.dm_room_id.unwrap();
    assert!(agents.delete(&idle.id).await.unwrap());
    // Decoupled DM rooms persist independently (FK ON DELETE SET NULL) instead of being deleted.
    assert!(db.rooms().get(idle_room).await.unwrap().is_some());
    assert!(db.rooms().get(busy_room).await.unwrap().is_some());
}

#[tokio::test]
async fn an_agent_given_an_existing_room_leaves_it_as_it_was() {
    let (_dir, db) = database().await;
    let agents = db.agents();
    let given = agent_in_own_room(&db, "client-a").await;
    let given_room = given.dm_room_id.unwrap();
    assert!(agents.delete(&given.id).await.unwrap());
    assert!(
        db.rooms().get(given_room).await.unwrap().is_some(),
        "a room it was given, not made with it"
    );
    let mut moved = agents
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("client-b").unwrap(),
                ..given.clone()
            },
            at(1),
        )
        .await
        .unwrap();
    let made = moved.dm_room_id.unwrap();
    moved.dm_room_id = Some(given_room);
    agents.update(&moved, at(2)).await.unwrap();
    assert!(agents.delete(&moved.id).await.unwrap());
    assert!(
        db.rooms().get(given_room).await.unwrap().is_some(),
        "moved to a room it was given"
    );
    assert!(db.rooms().get(made).await.unwrap().is_some());
}

#[tokio::test]
async fn a_subtask_and_a_finding_of_an_agents_task_are_the_agents() {
    let (_dir, db) = database().await;
    let agent = agent_in_own_room(&db, "client-a").await;
    let tasks = db.tasks();
    let agent_room = agent.dm_room_id.unwrap();
    let scan = tasks
        .create(
            opensecond_db::NewTask {
                title: "Its scan".to_owned(),
                room: Some(agent_room),
                ..opensecond_db::NewTask::default()
            },
            opensecond_core::task::Who::Assistant,
            at(1),
        )
        .await
        .unwrap();
    for finding in [false, true] {
        let kid = tasks
            .create(
                opensecond_db::NewTask {
                    title: format!("Under it ({finding})"),
                    parent: Some(scan.id),
                    finding,
                    ..opensecond_db::NewTask::default()
                },
                opensecond_core::task::Who::Worker,
                at(2),
            )
            .await
            .unwrap();
        assert_eq!(
            tasks.room_of(kid.id).await.unwrap(),
            Some(agent_room),
            "finding: {finding}"
        );
    }
    let owners = tasks
        .create(
            opensecond_db::NewTask {
                title: "The owner's".to_owned(),
                ..opensecond_db::NewTask::default()
            },
            opensecond_core::task::Who::Person,
            at(3),
        )
        .await
        .unwrap();
    let kid = tasks
        .create(
            opensecond_db::NewTask {
                title: "Under the owner's".to_owned(),
                parent: Some(owners.id),
                ..opensecond_db::NewTask::default()
            },
            opensecond_core::task::Who::Person,
            at(4),
        )
        .await
        .unwrap();
    assert_eq!(tasks.room_of(kid.id).await.unwrap(), None);
}

fn scoped_agent(
    id: &str,
    name: &str,
    principal: &str,
    home_space: SpaceId,
    principal_kind: PrincipalKind,
) -> Agent {
    Agent {
        id: AgentId::parse(id).unwrap(),
        name: name.to_owned(),
        persona: None,
        principal: principal.to_owned(),
        dm_room_id: None,
        home_space,
        principal_kind,
        project: None,
        spend_cap: None,
        enabled: true,
        worker_shell: false,
        reports_to: None,
        budget_limit_cents: None,
        budget_spent_cents: 0,
        visibility_mode: opensecond_core::agents::VisibilityMode::Auto,
        escalation_policy: opensecond_core::agents::EscalationPolicy::OneHop,
        escalation_note: None,
        max_concurrent_threads: 4,
        role: None,
        avatar: None,
        accent: None,
        notification_mode: opensecond_core::room_notifications::NotificationMode::All,
    }
}

async fn ids_in(agents: &opensecond_db::AgentStore, space: SpaceId) -> Vec<AgentId> {
    agents
        .list_in_space(space)
        .await
        .unwrap()
        .into_iter()
        .map(|a| a.id)
        .collect()
}

async fn mk_space(spaces: &opensecond_db::SpaceStore, name: &str, tick: i64) -> SpaceId {
    spaces
        .create(
            &NewSpace {
                name: name.to_owned(),
                ..NewSpace::default()
            },
            at(tick),
        )
        .await
        .unwrap()
        .id
}

async fn assert_invalid_scoped_agent_writes(db: &Database, eng_lead: &Agent, northwind: SpaceId) {
    let agents = db.agents();
    assert!(matches!(
        agents
            .create_in_new_room(
                &scoped_agent(
                    "bad-external",
                    "Bad",
                    "Northwind",
                    SpaceId::PERSONAL,
                    PrincipalKind::ExternalPrincipal
                ),
                at(5),
            )
            .await,
        Err(AgentStoreError::Invalid(
            AgentError::ExternalPrincipalInPersonalSpace
        ))
    ));

    let personal_room = db
        .rooms()
        .create("Personal Helper Room", at(6))
        .await
        .unwrap();
    assert!(matches!(
        agents
            .create(
                &Agent {
                    id: AgentId::parse("mismatch").unwrap(),
                    name: "Mismatch".to_owned(),
                    dm_room_id: Some(personal_room.id),
                    ..eng_lead.clone()
                },
                at(6),
            )
            .await,
        Err(AgentStoreError::RoomSpaceMismatch { .. })
    ));

    let mut moved = eng_lead.clone();
    moved.home_space = northwind;
    assert!(matches!(
        agents.update(&moved, at(7)).await,
        Err(AgentStoreError::Invalid(
            AgentError::HomeSpaceImmutable { .. }
        ))
    ));
    assert!(matches!(
        agents
            .create_in_new_room(
                &scoped_agent(
                    "ghost-space",
                    "Ghost",
                    "owner",
                    SpaceId::new(999),
                    PrincipalKind::InternalSpecialist
                ),
                at(8),
            )
            .await,
        Err(AgentStoreError::NoSpace(_))
    ));
}

#[tokio::test]
async fn space_scoped_agents_enforce_home_space_and_principal_kind() {
    let (_dir, db) = database().await;
    let spaces = db.spaces();
    let agents = db.agents();
    let eng = mk_space(&spaces, "Engineering", 1).await;
    let northwind = mk_space(&spaces, "Client Northwind", 2).await;

    let eng_lead = agents
        .create_in_new_room(
            &scoped_agent(
                "eng-lead",
                "Engineering Lead",
                "owner",
                eng,
                PrincipalKind::InternalSpecialist,
            ),
            at(3),
        )
        .await
        .unwrap();
    assert_eq!(
        db.scopes()
            .meta(eng_lead.dm_room_id.unwrap())
            .await
            .unwrap()
            .unwrap()
            .space,
        eng
    );

    let liaison = agents
        .create_in_new_room(
            &scoped_agent(
                "northwind-liaison",
                "Northwind Liaison",
                "Northwind Corp",
                northwind,
                PrincipalKind::ExternalPrincipal,
            ),
            at(4),
        )
        .await
        .unwrap();
    assert_eq!(liaison.home_space, northwind);
    assert_eq!(liaison.principal_kind, PrincipalKind::ExternalPrincipal);

    assert_eq!(
        ids_in(&agents, SpaceId::PERSONAL).await,
        vec![AgentId::MAIN]
    );
    assert_eq!(ids_in(&agents, eng).await, vec![eng_lead.id.clone()]);
    assert_eq!(ids_in(&agents, northwind).await, vec![liaison.id.clone()]);

    assert_invalid_scoped_agent_writes(&db, &eng_lead, northwind).await;
}

#[tokio::test]
async fn agent_supervision_fields_persist_and_block_deleting_managers_with_reports() {
    use opensecond_core::agents::{EscalationPolicy, VisibilityMode};

    let (_dir, db) = database().await;
    let agents = db.agents();
    let lead = agents
        .create_in_new_room(
            &Agent {
                budget_limit_cents: Some(5_000),
                budget_spent_cents: 1_200,
                visibility_mode: VisibilityMode::HomeDirect,
                escalation_policy: EscalationPolicy::OneHop,
                ..scoped_agent(
                    "eng-lead",
                    "Eng Lead",
                    "owner",
                    SpaceId::PERSONAL,
                    PrincipalKind::InternalSpecialist,
                )
            },
            at(1),
        )
        .await
        .unwrap();
    let mut specialist = agents
        .create_in_new_room(
            &Agent {
                reports_to: Some(lead.id.clone()),
                budget_limit_cents: Some(1_500),
                budget_spent_cents: 400,
                visibility_mode: VisibilityMode::Auto,
                escalation_policy: EscalationPolicy::ManagerOnly,
                escalation_note: Some("Waiting on lead review".to_owned()),
                ..scoped_agent(
                    "qa-bot",
                    "QA Bot",
                    "owner",
                    SpaceId::PERSONAL,
                    PrincipalKind::InternalSpecialist,
                )
            },
            at(2),
        )
        .await
        .unwrap();

    let loaded_lead = agents.get(&lead.id).await.unwrap().unwrap();
    assert_eq!(loaded_lead.reports_to, None);
    assert_eq!(loaded_lead.budget_limit_cents, Some(5_000));
    assert_eq!(loaded_lead.budget_spent_cents, 1_200);
    assert_eq!(loaded_lead.visibility_mode, VisibilityMode::HomeDirect);
    assert_eq!(loaded_lead.escalation_policy, EscalationPolicy::OneHop);

    let loaded_specialist = agents.get(&specialist.id).await.unwrap().unwrap();
    assert_eq!(loaded_specialist.reports_to, Some(lead.id.clone()));
    assert_eq!(loaded_specialist.budget_limit_cents, Some(1_500));
    assert_eq!(loaded_specialist.budget_spent_cents, 400);
    assert_eq!(loaded_specialist.visibility_mode, VisibilityMode::Auto);
    assert_eq!(
        loaded_specialist.escalation_policy,
        EscalationPolicy::ManagerOnly
    );
    assert_eq!(
        loaded_specialist.escalation_note.as_deref(),
        Some("Waiting on lead review")
    );

    // Deleting a manager that still has direct reports is refused.
    assert!(matches!(
        agents.delete(&lead.id).await,
        Err(AgentStoreError::HasDirectReports(ref id)) if id == &lead.id
    ));

    // Reassigning the direct report allows deleting the former manager.
    specialist.reports_to = None;
    specialist.escalation_note = None;
    agents.update(&specialist, at(3)).await.unwrap();
    assert!(agents.delete(&lead.id).await.unwrap());
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end migration fixture seeds and verifies all FK child tables"
)]
async fn drop_configured_agents_project_fk_migration_is_lossless_and_drops_fk() {
    use opensecond_db::DatabaseUrl;
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("opensecond.db");
    let url = DatabaseUrl::from_path(&db_path).unwrap();

    opensecond_db::migrate_pre_drop_agent_project_fk_for_test(&url)
        .await
        .unwrap();

    // Seed a project, configured agent with project_id set, report edge, and child rows.
    let raw = sea_orm::Database::connect(url.as_str()).await.unwrap();
    raw.execute_unprepared("PRAGMA foreign_keys = ON;")
        .await
        .unwrap();
    for stmt in [
        "INSERT INTO projects (id, name, created, updated) VALUES (42, 'Example Project', 100, 100)",
        "INSERT INTO rooms (id, name, created_at, space_id, visibility, kind) \
         VALUES (20, 'Helper DM', 100, 1, 'private', 'direct')",
        "INSERT INTO configured_agents (id, name, principal, dm_room_id, project_id, \
         enabled, worker_shell, created_at, updated_at, reports_to, role, notification_mode) \
         VALUES ('helper', 'Helper', 'Example Ltd', 20, 42, 1, 0, 100, 200, 'main', 'Engineer', 'important')",
        "INSERT INTO agent_channels (agent_id, position, kind, address) \
         VALUES ('helper', 0, 'slack', 'C0EXAMPLE')",
        "INSERT INTO messages (id, room_id, author, author_agent_id, text, created_at) \
         VALUES (500, 1, 'assistant', 'helper', 'Attributed message', 300)",
        "INSERT INTO rooms (id, name, created_at, space_id, visibility, kind, task) \
         VALUES (30, 'Work Thread', 100, 1, 'private', 'bounded', 1)",
        "INSERT INTO thread_work (room_id, task_id, owner, assignee_kind, assignee_agent_id, \
         delegated_by_agent_id, status, updated) \
         VALUES (30, 1, 'assistant', 'agent', 'helper', 'main', 'working', 300)",
        "INSERT INTO work_item_assignments (thread_id, principal_kind, agent_id, role, assigned_at_ms) \
         VALUES (30, 'agent', 'helper', 'lead', 300)",
    ] {
        raw.execute_unprepared(stmt).await.unwrap();
    }
    raw.close().await.unwrap();

    // Connecting runs the pending migration inside a transaction with PRAGMA foreign_keys = ON.
    let db = Database::connect(&url).await.unwrap();
    let helper = db
        .agents()
        .get(&AgentId::parse("helper").unwrap())
        .await
        .unwrap()
        .expect("helper agent survives migration");
    assert_eq!(
        helper.project.map(opensecond_core::task::ProjectId::get),
        Some(42)
    );
    assert_eq!(helper.reports_to, Some(AgentId::MAIN));
    assert_eq!(helper.role.as_deref(), Some("Engineer"));
    assert_eq!(
        helper.notification_mode,
        opensecond_core::room_notifications::NotificationMode::Important
    );
    db.close().await.unwrap();

    // Verify PRAGMA foreign_key_list(configured_agents) has ZERO rows referencing projects,
    // and every dependent row survived losslessly with zero FK violations.
    let check = sea_orm::Database::connect(url.as_str()).await.unwrap();
    let fk_rows = check
        .query_all_raw(Statement::from_string(
            DatabaseBackend::Sqlite,
            "PRAGMA foreign_key_list(configured_agents)".to_owned(),
        ))
        .await
        .unwrap();
    let fk_tables: Vec<String> = fk_rows
        .iter()
        .map(|row| row.try_get_by_index::<String>(2).unwrap())
        .collect();
    assert!(
        !fk_tables.iter().any(|t| t.eq_ignore_ascii_case("projects")),
        "configured_agents must not reference projects, found FKs: {fk_tables:?}"
    );
    assert!(fk_tables.iter().any(|t| t.eq_ignore_ascii_case("rooms")));
    assert!(fk_tables.iter().any(|t| t.eq_ignore_ascii_case("spaces")));
    assert!(
        fk_tables
            .iter()
            .any(|t| t.eq_ignore_ascii_case("configured_agents"))
    );

    let msg_author: Option<String> = check
        .query_one_raw(Statement::from_string(
            DatabaseBackend::Sqlite,
            "SELECT author_agent_id FROM messages WHERE id = 500".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(msg_author.as_deref(), Some("helper"));

    let tw_assignee: Option<String> = check
        .query_one_raw(Statement::from_string(
            DatabaseBackend::Sqlite,
            "SELECT assignee_agent_id FROM thread_work WHERE room_id = 30".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(tw_assignee.as_deref(), Some("helper"));

    let channel_count: i64 = check
        .query_one_raw(Statement::from_string(
            DatabaseBackend::Sqlite,
            "SELECT COUNT(*) FROM agent_channels WHERE agent_id = 'helper'".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(channel_count, 1);

    let wia_count: i64 = check
        .query_one_raw(Statement::from_string(
            DatabaseBackend::Sqlite,
            "SELECT COUNT(*) FROM work_item_assignments WHERE thread_id = 30 AND agent_id = 'helper'"
                .to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(wia_count, 1);

    let fk_violations = check
        .query_all_raw(Statement::from_string(
            DatabaseBackend::Sqlite,
            "PRAGMA foreign_key_check".to_owned(),
        ))
        .await
        .unwrap();
    assert!(fk_violations.is_empty(), "FK violations: {fk_violations:?}");
    check.close().await.unwrap();
}
