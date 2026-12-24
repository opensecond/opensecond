//! Scopes (ADR 0045): rooms as Scopes, rosters, cursors, hops, stars, external connections and
//! every task's bounded Scope, against a real SQLite database.

use opensecond_core::agents::AgentId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::scope::{
    AgentMode, LanePolicy, RosterEntry, ScopeLifetime, ScopeRefusal, ScopeRole, Visibility,
};
use opensecond_core::task::{ProjectId, Who};
use opensecond_core::{MessageId, RoomId, SpaceId};
use opensecond_db::{Database, NewChannel, NewExternal, NewSpace, NewTask, ScopeStoreError};

use crate::common::{at, database};

#[expect(clippy::unwrap_used, reason = "a test's fixed ids")]
fn agent(id: &str) -> AgentId {
    AgentId::parse(id).unwrap()
}

fn task(title: &str) -> NewTask {
    NewTask {
        title: title.to_owned(),
        ..NewTask::default()
    }
}

#[tokio::test]
async fn existing_rooms_are_personal_public_channels_and_main_is_private() {
    let (_dir, db) = database().await;
    let scopes = db.scopes();
    let main = scopes.meta(RoomId::MAIN).await.unwrap().unwrap();
    assert_eq!(main.space, SpaceId::PERSONAL);
    assert_eq!(main.visibility, Visibility::Private);
    assert_eq!(main.lifetime, ScopeLifetime::Direct);
    let room = db.rooms().create("api", at(1)).await.unwrap();
    let meta = scopes.meta(room.id).await.unwrap().unwrap();
    assert_eq!(meta.visibility, Visibility::Public);
    assert_eq!(meta.lifetime, ScopeLifetime::Ongoing);
}

#[tokio::test]
async fn a_channel_is_made_with_its_agents_and_its_visibility() {
    let (_dir, db) = database().await;
    let scopes = db.scopes();
    let made = scopes
        .create_channel(
            NewChannel {
                name: "launch".to_owned(),
                space: SpaceId::PERSONAL,
                visibility: Visibility::Private,
                agents: vec![
                    (AgentId::MAIN, AgentMode::Active),
                    (agent("scribe"), AgentMode::Mention),
                ],
                by: Some("owner".to_owned()),
            },
            at(1),
        )
        .await
        .unwrap();
    let meta = scopes.meta(made.id).await.unwrap().unwrap();
    assert_eq!(meta.visibility, Visibility::Private);
    let roster = scopes.roster(made.id).await.unwrap();
    assert_eq!(roster.len(), 2);
    assert_eq!(roster[0].agent, AgentId::MAIN);
    assert_eq!(roster[1].mode, AgentMode::Mention);
    // A second Channel with the same name is refused.
    assert!(matches!(
        scopes
            .create_channel(
                NewChannel {
                    name: "Launch".to_owned(),
                    space: SpaceId::PERSONAL,
                    visibility: Visibility::Public,
                    agents: vec![],
                    by: None,
                },
                at(2),
            )
            .await,
        Err(ScopeStoreError::Room(_))
    ));
    scopes
        .set_visibility(made.id, Visibility::Public)
        .await
        .unwrap();
    assert_eq!(
        scopes.meta(made.id).await.unwrap().unwrap().visibility,
        Visibility::Public
    );
}

#[tokio::test]
async fn the_roster_changes_and_refuses_a_guest_in_a_channel() {
    let (_dir, db) = database().await;
    let scopes = db.scopes();
    let room = db.rooms().create("api", at(1)).await.unwrap();
    let entry = |role| RosterEntry {
        agent: agent("scribe"),
        mode: AgentMode::Listen,
        lane_policy: LanePolicy::PerChannel,
        role,
        added_by: None,
        added_at: at(2),
        share_past_messages: true,
        history_cutoff_message_id: None,
    };
    assert!(matches!(
        scopes
            .put_agent(room.id, &entry(ScopeRole::ThreadGuest))
            .await,
        Err(ScopeStoreError::Refused(ScopeRefusal::GuestInChannel))
    ));
    scopes
        .put_agent(room.id, &entry(ScopeRole::Member))
        .await
        .unwrap();
    let changed = RosterEntry {
        mode: AgentMode::Active,
        ..entry(ScopeRole::Member)
    };
    scopes.put_agent(room.id, &changed).await.unwrap();
    assert_eq!(scopes.roster(room.id).await.unwrap(), [changed]);
    // Main DM also has its backfilled 'main' roster entry.
    assert!(scopes.rosters().await.unwrap().contains_key(&room.id));
    assert!(scopes.rosters().await.unwrap().contains_key(&RoomId::MAIN));
    assert!(
        scopes
            .remove_agent(room.id, &agent("scribe"))
            .await
            .unwrap()
    );
    assert!(
        !scopes
            .remove_agent(room.id, &agent("scribe"))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_cursor_only_moves_forward_and_hops_are_kept() {
    let (_dir, db) = database().await;
    let scopes = db.scopes();
    let scribe = agent("scribe");
    let said = db
        .messages()
        .append_attributed(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::Assistant,
                text: "done".to_owned(),
                reply_to: None,
            },
            Some(&AgentId::MAIN),
            0,
            None,
            at(1),
        )
        .await
        .unwrap();
    assert!(
        scopes
            .advance_cursor(RoomId::MAIN, &scribe, MessageId::new(5), at(1))
            .await
            .unwrap()
    );
    assert!(
        !scopes
            .advance_cursor(RoomId::MAIN, &scribe, MessageId::new(3), at(2))
            .await
            .unwrap()
    );
    assert_eq!(
        scopes.cursor(RoomId::MAIN, &scribe).await.unwrap(),
        Some(MessageId::new(5))
    );
    assert_eq!(scopes.cursors().await.unwrap().len(), 1);
    scopes.record_hop(said.id, &scribe, 2).await.unwrap();
    let hops = scopes.hops(&[said.id, MessageId::new(999)]).await.unwrap();
    assert_eq!(hops.get(&said.id), Some(&(scribe, 2)));
    assert_eq!(hops.len(), 1);
}

#[tokio::test]
async fn stars_list_in_the_order_they_were_made() {
    let (_dir, db) = database().await;
    let scopes = db.scopes();
    let room = db.rooms().create("api", at(1)).await.unwrap();
    assert!(scopes.star("owner", room.id, at(2)).await.unwrap());
    assert!(scopes.star("owner", RoomId::MAIN, at(3)).await.unwrap());
    assert!(!scopes.star("owner", room.id, at(4)).await.unwrap());
    let stars: Vec<RoomId> = scopes
        .stars("owner")
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(stars, [room.id, RoomId::MAIN]);
    assert_eq!(scopes.stars("someone").await.unwrap(), []);
    assert!(scopes.unstar("owner", room.id).await.unwrap());
    assert!(matches!(
        scopes.star("owner", RoomId::new(999), at(5)).await,
        Err(ScopeStoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_guest_goes_into_a_task_scope_only_and_can_be_revoked() {
    let (_dir, db) = database().await;
    let scopes = db.scopes();
    let made = db
        .tasks()
        .create(task("Ship it"), Who::Person, at(1))
        .await
        .unwrap();
    let thread = db.rooms().of_task(made.id).await.unwrap().unwrap();
    let guest = NewExternal {
        scope: thread.id,
        address: "dana@example.com".to_owned(),
        name: Some("Dana".to_owned()),
        role: ScopeRole::ThreadGuest,
        invited_by: Some("owner".to_owned()),
    };
    let invited = scopes.invite(guest.clone(), at(2)).await.unwrap();
    assert_eq!(invited.space, SpaceId::PERSONAL);
    assert!(matches!(
        scopes
            .invite(
                NewExternal {
                    scope: RoomId::MAIN,
                    ..guest
                },
                at(3),
            )
            .await,
        Err(ScopeStoreError::Refused(ScopeRefusal::GuestInChannel))
    ));
    assert_eq!(scopes.external().await.unwrap().len(), 1);
    assert!(scopes.revoke(invited.id, at(4)).await.unwrap());
    assert!(!scopes.revoke(invited.id, at(5)).await.unwrap());
    assert_eq!(scopes.external().await.unwrap(), []);
}

#[tokio::test]
async fn every_task_owns_a_bounded_scope_under_its_home() {
    let (_dir, db) = database().await;
    let rooms = db.rooms();
    let tasks = db.tasks();
    let scopes = db.scopes();

    // No project and no room: under Main.
    let plain = tasks
        .create(task("Plain"), Who::Person, at(1))
        .await
        .unwrap();
    let plain_room = rooms.of_task(plain.id).await.unwrap().unwrap();
    assert_eq!(plain_room.parent, Some(RoomId::MAIN));
    let meta = scopes.meta(plain_room.id).await.unwrap().unwrap();
    assert_eq!(meta.lifetime, ScopeLifetime::Bounded);
    assert_eq!(meta.task, Some(plain.id));
    assert_eq!(meta.visibility, Visibility::Private, "Main's audience");

    // Made in a room: under it.
    let api = rooms.create("api", at(2)).await.unwrap();
    let made_in = tasks
        .create(
            NewTask {
                room: Some(api.id),
                ..task("In api")
            },
            Who::Person,
            at(3),
        )
        .await
        .unwrap();
    assert_eq!(
        rooms.of_task(made_in.id).await.unwrap().unwrap().parent,
        Some(api.id)
    );

    // A subtask: under its parent's thread.
    let sub = tasks
        .create(
            NewTask {
                parent: Some(made_in.id),
                ..task("Sub")
            },
            Who::Person,
            at(4),
        )
        .await
        .unwrap();
    let parent_thread = rooms.of_task(made_in.id).await.unwrap().unwrap();
    assert_eq!(
        rooms.of_task(sub.id).await.unwrap().unwrap().parent,
        Some(parent_thread.id)
    );

    // Its project's room.
    let project = ProjectId::new(7);
    let web = rooms.create("web", at(5)).await.unwrap();
    rooms.set_project(web.id, Some(project)).await.unwrap();
    let in_project = tasks
        .create(
            NewTask {
                pid: Some(project),
                ..task("In web")
            },
            Who::Person,
            at(6),
        )
        .await
        .unwrap();
    assert_eq!(
        rooms.of_task(in_project.id).await.unwrap().unwrap().parent,
        Some(web.id)
    );
}

#[tokio::test]
async fn a_legacy_task_gets_its_scope_on_demand() {
    let (dir, db) = database().await;
    let tasks = db.tasks();
    let made = tasks.create(task("Old"), Who::Person, at(1)).await.unwrap();
    let room = db.rooms().of_task(made.id).await.unwrap().unwrap();
    // Phase 4: every task is 1:1 keyed on its thread room (`ON DELETE CASCADE`), so no orphan
    // task can exist without a Scope, and deleting the room cascades the task.
    assert_eq!(tasks.ensure_all_threads(at(2)).await.unwrap(), 0);
    assert_eq!(
        tasks.ensure_thread(made.id, at(3)).await.unwrap(),
        Some(room.id)
    );
    assert!(
        tasks
            .ensure_thread(opensecond_core::task::TaskId::new(999), at(4))
            .await
            .unwrap()
            .is_none()
    );
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let conn = sea_orm::Database::connect(url.as_str()).await.unwrap();
    sea_orm::ConnectionTrait::execute_unprepared(
        &conn,
        &format!("DELETE FROM rooms WHERE id = {}", room.id.get()),
    )
    .await
    .unwrap();
    conn.close().await.unwrap();
    assert!(db.rooms().of_task(made.id).await.unwrap().is_none());
    assert!(tasks.get(made.id).await.unwrap().is_none());
}

#[tokio::test]
async fn session_scope_defaults_to_per_channel() {
    let (_dir, db) = database().await;
    let scopes = db.scopes();
    assert_eq!(
        scopes.session_scope(&AgentId::MAIN).await.unwrap(),
        LanePolicy::PerChannel
    );
    assert!(
        !scopes
            .set_session_scope(&agent("nobody"), LanePolicy::PerAgent)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn create_thread_and_guest_agents_in_space_track_active_thread_guests() {
    let (_dir, db) = database().await;
    let scopes = db.scopes();
    let spaces = db.spaces();
    let eng = spaces
        .create(
            &NewSpace {
                name: "Engineering".to_owned(),
                ..NewSpace::default()
            },
            at(1),
        )
        .await
        .unwrap();
    let eng_channel = scopes
        .create_channel(
            NewChannel {
                name: "eng-general".to_owned(),
                space: eng.id,
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            at(2),
        )
        .await
        .unwrap();
    let thread = scopes
        .create_thread(eng_channel.id, "Partner Sync", at(3))
        .await
        .unwrap();
    let meta = scopes.meta(thread.id).await.unwrap().unwrap();
    assert_eq!(meta.space, eng.id);
    assert_eq!(meta.lifetime, ScopeLifetime::Bounded);
    assert_eq!(meta.parent, Some(eng_channel.id));
    assert_eq!(meta.task, None);
    // Bounded non-task Threads do not show up in top-level owner rooms.
    assert!(
        !db.rooms()
            .owners()
            .await
            .unwrap()
            .iter()
            .any(|r| r.id == thread.id)
    );

    let guest_agent = agent("northwind-liaison");
    scopes
        .put_agent(
            thread.id,
            &RosterEntry {
                agent: guest_agent.clone(),
                mode: AgentMode::Mention,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::ThreadGuest,
                added_by: Some("owner".to_owned()),
                added_at: at(4),
                share_past_messages: false,
                history_cutoff_message_id: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(
        scopes.guest_agents_in_space(eng.id).await.unwrap(),
        vec![guest_agent]
    );
    assert_eq!(
        scopes
            .guest_agents_in_space(SpaceId::PERSONAL)
            .await
            .unwrap(),
        Vec::<AgentId>::new()
    );

    // Archiving the thread removes the guest from active guests in that Space.
    db.rooms()
        .set_archived(thread.id, Some(at(5)))
        .await
        .unwrap();
    assert_eq!(
        scopes.guest_agents_in_space(eng.id).await.unwrap(),
        Vec::<AgentId>::new()
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end store test covering group brief, guest cutoff, and cursor reset"
)]
async fn group_brief_channel_guest_cutoff_and_clear_cursor_persist() {
    let (_dir, db) = database().await;
    let space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Product".to_owned(),
                ..NewSpace::default()
            },
            at(1),
        )
        .await
        .unwrap();
    let channel = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "Product Launch".to_owned(),
                space: space.id,
                visibility: Visibility::Private,
                agents: vec![(AgentId::MAIN, AgentMode::Active)],
                by: Some("owner".to_owned()),
            },
            at(2),
        )
        .await
        .unwrap();
    let updated = db
        .rooms()
        .set_group_brief(channel.id, Some("Ship Q2 launch assets"), Some("owner"))
        .await
        .unwrap();
    assert_eq!(
        updated.group_brief.as_deref(),
        Some("Ship Q2 launch assets")
    );
    assert_eq!(updated.group_brief_version, 1);
    assert_eq!(updated.group_brief_updated_by.as_deref(), Some("owner"));
    assert_eq!(
        db.scopes()
            .meta(channel.id)
            .await
            .unwrap()
            .unwrap()
            .group_brief
            .as_deref(),
        Some("Ship Q2 launch assets")
    );

    let msg1 = db
        .messages()
        .append(
            NewMessage {
                room: channel.id,
                author: Author::User,
                text: "Pre-join secret".to_owned(),
                reply_to: None,
            },
            at(3),
        )
        .await
        .unwrap();
    let eli = agent("eli");
    let entry = RosterEntry {
        agent: eli.clone(),
        mode: AgentMode::Listen,
        lane_policy: LanePolicy::PerChannel,
        role: ScopeRole::ChannelGuest,
        added_by: Some("owner".to_owned()),
        added_at: at(4),
        share_past_messages: false,
        history_cutoff_message_id: Some(msg1.id),
    };
    db.scopes().put_agent(channel.id, &entry).await.unwrap();
    assert_eq!(
        db.scopes().guest_agents_in_space(space.id).await.unwrap(),
        vec![eli.clone()]
    );
    let stored = db.scopes().scopes_of_agent(&eli).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].0, channel.id);
    assert!(!stored[0].1.share_past_messages);
    assert_eq!(stored[0].1.history_cutoff_message_id, Some(msg1.id));

    // Toggle share_past_messages ON while preserving history_cutoff_message_id.
    db.scopes()
        .put_agent(
            channel.id,
            &RosterEntry {
                share_past_messages: true,
                ..entry.clone()
            },
        )
        .await
        .unwrap();
    let after = db.scopes().scopes_of_agent(&eli).await.unwrap();
    assert!(after[0].1.share_past_messages);
    assert_eq!(after[0].1.history_cutoff_message_id, Some(msg1.id));

    db.scopes()
        .advance_cursor(channel.id, &eli, msg1.id, at(5))
        .await
        .unwrap();
    assert!(db.scopes().clear_cursor(channel.id, &eli).await.unwrap());
    assert_eq!(db.scopes().cursor(channel.id, &eli).await.unwrap(), None);

    assert_lead_and_brief_clear(&db, channel.id, &eli).await;
}

#[expect(clippy::unwrap_used, reason = "test assertion helper")]
async fn assert_lead_and_brief_clear(db: &Database, channel_id: RoomId, eli: &AgentId) {
    let with_lead = db
        .rooms()
        .set_lead_agent(channel_id, Some(eli))
        .await
        .unwrap();
    assert_eq!(with_lead.lead_agent_id.as_ref(), Some(eli));
    let meta = db.scopes().meta(channel_id).await.unwrap().unwrap();
    assert_eq!(meta.lead_agent_id.as_ref(), Some(eli));
    let no_lead = db.rooms().set_lead_agent(channel_id, None).await.unwrap();
    assert_eq!(no_lead.lead_agent_id, None);
    let cleared = db
        .rooms()
        .set_group_brief(channel_id, None, Some("owner"))
        .await
        .unwrap();
    assert_eq!(cleared.group_brief, None);
    assert_eq!(cleared.group_brief_version, 2);
}
