//! Rooms and messages against a real SQLite database.

use crate::common::{at, database};
use opensecond_core::RoomId;
use opensecond_core::message::{Author, HistoryQuery, NewMessage, PAGE_SIZE};

fn said(text: &str) -> NewMessage {
    NewMessage {
        room: RoomId::MAIN,
        author: Author::User,
        text: text.to_owned(),
        reply_to: None,
    }
}

#[tokio::test]
async fn every_database_starts_with_main() {
    let (_dir, db) = database().await;
    let rooms = db.rooms().list().await.unwrap();
    assert_eq!(rooms.len(), 1);
    assert_eq!(rooms[0].id, RoomId::MAIN);
    assert_eq!(rooms[0].name, "Main");
    assert_eq!(rooms[0].seen_at, None);
    assert_eq!(rooms[0].seen_through, None);
}

#[tokio::test]
async fn marking_a_room_seen() {
    let (_dir, db) = database().await;
    let rooms = db.rooms();
    assert!(rooms.mark_seen(RoomId::MAIN, at(1)).await.unwrap());
    assert_eq!(
        rooms.get(RoomId::MAIN).await.unwrap().unwrap().seen_at,
        Some(at(1))
    );
    assert!(!rooms.mark_seen(RoomId::new(99), at(1)).await.unwrap());
    assert_eq!(rooms.get(RoomId::new(99)).await.unwrap(), None);
}

#[tokio::test]
async fn a_message_is_stored_as_said() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let first = messages.append(said("hello"), at(0)).await.unwrap();
    let reply = messages
        .append_attributed(
            NewMessage {
                author: Author::Assistant,
                reply_to: Some(first.id),
                ..said("hi")
            },
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(1),
        )
        .await
        .unwrap();
    assert_eq!(reply.room, RoomId::MAIN);
    assert_eq!(reply.author, Author::Assistant);
    assert_eq!(reply.reply_to, Some(first.id));
    assert_eq!(reply.created_at, at(1));
    assert!(reply.id > first.id);
}

#[tokio::test]
async fn a_message_needs_its_room() {
    let (_dir, db) = database().await;
    let nowhere = NewMessage {
        room: RoomId::new(99),
        ..said("hello")
    };
    assert!(db.messages().append(nowhere, at(0)).await.is_err());
}

#[tokio::test]
async fn history_pages_newest_first_and_reads_oldest_first() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let count = PAGE_SIZE + 5;
    let mut ids = Vec::new();
    for n in 0..count {
        let minute = i64::try_from(n).unwrap();
        ids.push(
            messages
                .append(said(&n.to_string()), at(minute))
                .await
                .unwrap()
                .id,
        );
    }

    let latest = messages
        .page(RoomId::MAIN, HistoryQuery::default())
        .await
        .unwrap();
    assert_eq!(latest.len(), 60);
    assert_eq!(latest.first().unwrap().id, ids[5]);
    assert_eq!(latest.last().unwrap().id, *ids.last().unwrap());
    assert!(messages.has_before(RoomId::MAIN, ids[5]).await.unwrap());
    assert!(!messages.has_before(RoomId::MAIN, ids[0]).await.unwrap());

    let earlier = messages
        .page(
            RoomId::MAIN,
            HistoryQuery {
                before: Some(ids[5]),
                after: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        earlier.iter().map(|m| m.id).collect::<Vec<_>>(),
        ids[..5].to_vec()
    );

    let since = messages
        .page(
            RoomId::MAIN,
            HistoryQuery {
                before: None,
                after: Some(ids[62]),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        since.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
        ["63", "64"]
    );
}

#[tokio::test]
async fn messages_are_read_back_by_id_and_the_last_said_skips_events() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let first = messages.append(said("hello"), at(0)).await.unwrap();
    let answer = messages
        .append_attributed(
            NewMessage {
                author: Author::Assistant,
                ..said("hi")
            },
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(1),
        )
        .await
        .unwrap();
    messages
        .append(
            NewMessage {
                author: Author::Event,
                ..said("a note")
            },
            at(2),
        )
        .await
        .unwrap();

    assert_eq!(messages.get(first.id).await.unwrap(), Some(first.clone()));
    assert_eq!(
        messages
            .get(opensecond_core::MessageId::new(99))
            .await
            .unwrap(),
        None
    );
    let both = messages
        .get_many(&[answer.id, opensecond_core::MessageId::new(99), first.id])
        .await
        .unwrap();
    assert_eq!(both, [first.clone(), answer.clone()]);
    assert_eq!(messages.get_many(&[]).await.unwrap(), []);
    assert_eq!(
        messages.last_said(RoomId::MAIN).await.unwrap(),
        Some(answer)
    );
}

fn answer(text: &str) -> NewMessage {
    NewMessage {
        author: Author::Assistant,
        ..said(text)
    }
}

#[tokio::test]
async fn unread_counts_the_assistant_s_messages_after_the_newest_one_seen() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    messages.append(said("hello"), at(0)).await.unwrap();
    let first = messages
        .append_attributed(
            answer("hi"),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(1),
        )
        .await
        .unwrap();
    messages
        .append_attributed(
            answer("and"),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(3),
        )
        .await
        .unwrap();
    assert_eq!(messages.count_unread(RoomId::MAIN, None).await.unwrap(), 2);
    assert_eq!(
        messages
            .count_unread(RoomId::MAIN, Some(first.id))
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn count_unread_many_batches_rooms_and_excludes_trace_rows() {
    let (dir, db) = database().await;
    let messages = db.messages();
    let rooms = db.rooms();

    assert!(messages.count_unread_many(&[]).await.unwrap().is_empty());

    let unseen = rooms.create("Unseen", at(0)).await.unwrap();
    let partial = rooms.create("Partial", at(0)).await.unwrap();
    let caught_up = rooms.create("CaughtUp", at(0)).await.unwrap();

    let add_bot = |room: RoomId, text: &str, secs: i64| {
        let messages = messages.clone();
        let text = text.to_owned();
        async move {
            messages
                .append_attributed(
                    NewMessage {
                        room,
                        ..answer(&text)
                    },
                    Some(&opensecond_core::agents::AgentId::MAIN),
                    0,
                    None,
                    at(secs),
                )
                .await
                .unwrap()
        }
    };

    // Unseen room (seen_through = NULL): 2 real assistant messages, 1 user, 1 trace.
    add_bot(unseen.id, "u1", 1).await;
    messages
        .append(
            NewMessage {
                room: unseen.id,
                ..said("me")
            },
            at(2),
        )
        .await
        .unwrap();
    let trace_msg = add_bot(unseen.id, "trace", 3).await;
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let conn = sea_orm::Database::connect(url.as_str()).await.unwrap();
    sea_orm::ConnectionTrait::execute_unprepared(
        &conn,
        &format!(
            "UPDATE messages SET event_kind = 'trace' WHERE id = {}",
            trace_msg.id.get()
        ),
    )
    .await
    .unwrap();
    conn.close().await.unwrap();
    add_bot(unseen.id, "u2", 4).await;

    // Partially seen room: 1 reply seen, 1 reply after seen_through.
    add_bot(partial.id, "p1", 5).await;
    rooms.mark_seen(partial.id, at(6)).await.unwrap();
    add_bot(partial.id, "p2", 7).await;

    // Caught-up room: reply marked seen (must be absent from map).
    add_bot(caught_up.id, "c1", 8).await;
    rooms.mark_seen(caught_up.id, at(9)).await.unwrap();

    let counts = messages
        .count_unread_many(&[RoomId::MAIN, unseen.id, partial.id, caught_up.id])
        .await
        .unwrap();
    assert_eq!(counts.get(&unseen.id), Some(&2));
    assert_eq!(counts.get(&partial.id), Some(&1));
    assert_eq!(counts.get(&caught_up.id), None);
    assert_eq!(counts.get(&RoomId::MAIN), None);
}

#[tokio::test]
async fn seeing_a_room_sees_every_message_in_it_so_far() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let rooms = db.rooms();
    messages
        .append_attributed(
            answer("hi"),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(0),
        )
        .await
        .unwrap();
    assert!(rooms.mark_seen(RoomId::MAIN, at(0)).await.unwrap());
    let main = rooms.get(RoomId::MAIN).await.unwrap().unwrap();
    assert_eq!(
        messages
            .count_unread(RoomId::MAIN, main.seen_through)
            .await
            .unwrap(),
        0
    );

    // A reply stored in the same millisecond as the `seen` is still unread: ids, not times.
    let same_moment = messages
        .append_attributed(
            answer("again"),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(0),
        )
        .await
        .unwrap();
    assert_eq!(
        messages
            .count_unread(RoomId::MAIN, main.seen_through)
            .await
            .unwrap(),
        1
    );
    assert!(main.seen_through < Some(same_moment.id));
}

#[tokio::test]
async fn a_snapshot_reads_every_part_of_the_state() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let first = messages.append(said("hello"), at(0)).await.unwrap();
    messages
        .append_attributed(
            NewMessage {
                reply_to: Some(first.id),
                ..answer("hi")
            },
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(1),
        )
        .await
        .unwrap();
    let snapshot = db.snapshots().read(RoomId::MAIN).await.unwrap();
    assert_eq!(snapshot.rooms.len(), 1);
    assert_eq!(snapshot.rooms[0].unread, 1);
    assert_eq!(snapshot.rooms[0].last.as_ref().unwrap().text, "hi");
    assert_eq!(snapshot.chat.len(), 2);
    assert!(!snapshot.earlier);
    assert_eq!(snapshot.quoted, [first]);
}

#[tokio::test]
async fn a_room_s_conversation_since_a_time_has_its_events_too() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    messages.append(said("before"), at(0)).await.unwrap();
    let event = NewMessage {
        author: Author::Event,
        ..said("[Slack] Example person: hello")
    };
    messages.append(event, at(2)).await.unwrap();
    let answer = NewMessage {
        author: Author::Assistant,
        ..said("hi")
    };
    messages
        .append_attributed(
            answer,
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(3),
        )
        .await
        .unwrap();
    messages.append(said(""), at(4)).await.unwrap();
    let texts = |found: Vec<opensecond_core::message::Message>| -> Vec<String> {
        found.into_iter().map(|message| message.text).collect()
    };
    assert_eq!(
        texts(
            messages
                .conversation_since(RoomId::MAIN, at(1), 10)
                .await
                .unwrap()
        ),
        ["[Slack] Example person: hello", "hi"]
    );
    assert_eq!(
        texts(
            messages
                .conversation_since(RoomId::MAIN, at(1), 1)
                .await
                .unwrap()
        ),
        ["hi"]
    );
    assert_eq!(
        texts(messages.said_since(RoomId::MAIN, at(1), 10).await.unwrap()),
        ["hi"],
        "said_since leaves the events out"
    );
}

#[tokio::test]
async fn reply_quotes_round_trip_through_store_and_snapshots() {
    use opensecond_core::message::HistoryQuery;

    let (_dir, db) = database().await;
    let messages = db.messages();
    let parent = messages
        .append(said("First paragraph.\nSecond exact sentence here."), at(0))
        .await
        .unwrap();

    // Excerpt without `reply_to` is ignored.
    let no_parent = messages
        .append_with_files_and_quote(said("orphan"), &[], Some("Second exact sentence"), at(1))
        .await
        .unwrap();
    assert_eq!(messages.reply_quote(no_parent.id).await.unwrap(), None);

    // Blank excerpt is ignored even when `reply_to` is set.
    let blank_quote = messages
        .append_with_files_and_quote(
            NewMessage {
                reply_to: Some(parent.id),
                ..said("plain reply")
            },
            &[],
            Some("   \n "),
            at(2),
        )
        .await
        .unwrap();
    assert_eq!(messages.reply_quote(blank_quote.id).await.unwrap(), None);

    // Non-blank excerpt is trimmed and returned by point lookup, batch lookup, Snapshot, and History.
    let excerpt_reply = messages
        .append_with_files_and_quote(
            NewMessage {
                reply_to: Some(parent.id),
                ..said("Addressing that exact sentence.")
            },
            &[],
            Some("  Second exact sentence here. "),
            at(3),
        )
        .await
        .unwrap();
    assert_eq!(
        messages
            .reply_quote(excerpt_reply.id)
            .await
            .unwrap()
            .as_deref(),
        Some("Second exact sentence here.")
    );
    let batch = messages
        .reply_quotes(&[no_parent.id, blank_quote.id, excerpt_reply.id])
        .await
        .unwrap();
    assert_eq!(batch.len(), 1);
    assert_eq!(
        batch.get(&excerpt_reply.id).map(String::as_str),
        Some("Second exact sentence here.")
    );

    let snapshot = db.snapshots().read(RoomId::MAIN).await.unwrap();
    assert_eq!(
        snapshot
            .reply_quotes
            .get(&excerpt_reply.id)
            .map(String::as_str),
        Some("Second exact sentence here.")
    );
    assert!(!snapshot.reply_quotes.contains_key(&blank_quote.id));

    let history = db
        .snapshots()
        .history(RoomId::MAIN, HistoryQuery::default())
        .await
        .unwrap();
    assert_eq!(
        history
            .reply_quotes
            .get(&excerpt_reply.id)
            .map(String::as_str),
        Some("Second exact sentence here.")
    );
}

#[tokio::test]
async fn multi_quotes_preserve_order_same_and_cross_message_and_load_all_targets_and_files() {
    use opensecond_core::upload::{FileKind, NewFile};

    let (_dir, db) = database().await;
    let messages = db.messages();
    let files = db.files();

    let first_img = files
        .add(
            NewFile {
                stored_name: "1-first.png".to_owned(),
                name: "first.png".to_owned(),
                kind: FileKind::Image,
                size: 10,
                width: None,
                height: None,
                thumbhash: None,
            },
            at(0),
        )
        .await
        .unwrap();
    let second_img = files
        .add(
            NewFile {
                stored_name: "2-second.png".to_owned(),
                name: "second.png".to_owned(),
                kind: FileKind::Image,
                size: 20,
                width: None,
                height: None,
                thumbhash: None,
            },
            at(0),
        )
        .await
        .unwrap();

    let first = messages
        .append_with_files(said("First alpha. Second beta."), &[first_img.id], at(1))
        .await
        .unwrap();
    let second = messages
        .append_attributed_with_files(
            answer("Third gamma response."),
            &[second_img.id],
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(2),
        )
        .await
        .unwrap();

    // Multiple excerpts from the same message + whole-message quote across another message.
    let multi = messages
        .append_with_files_and_quotes(
            said("Comparing all three"),
            &[],
            &[
                quote(first.id, Some("  First alpha.  ")),
                quote(first.id, Some("Second beta.")),
                quote(second.id, None),
            ],
            at(3),
        )
        .await
        .unwrap();
    assert_eq!(multi.reply_to, Some(first.id));
    assert_eq!(
        messages.reply_quote(multi.id).await.unwrap().as_deref(),
        Some("First alpha.")
    );

    let expected = vec![
        quote(first.id, Some("First alpha.")),
        quote(first.id, Some("Second beta.")),
        quote(second.id, None),
    ];
    let loaded = messages.quotes(&[multi.id]).await.unwrap();
    assert_eq!(loaded.get(&multi.id), Some(&expected));

    let snapshot = db.snapshots().read(RoomId::MAIN).await.unwrap();
    assert_eq!(snapshot.quotes.get(&multi.id), Some(&expected));
    assert!(snapshot.quoted.iter().any(|m| m.id == first.id));
    assert!(snapshot.quoted.iter().any(|m| m.id == second.id));
    assert!(snapshot.files.contains_key(&first.id));
    assert!(snapshot.files.contains_key(&second.id));

    let history = db
        .snapshots()
        .history(RoomId::MAIN, HistoryQuery::default())
        .await
        .unwrap();
    assert_eq!(history.quotes.get(&multi.id), Some(&expected));
    assert!(history.quoted.iter().any(|m| m.id == first.id));
    assert!(history.quoted.iter().any(|m| m.id == second.id));
    assert!(history.files.contains_key(&first.id));
    assert!(history.files.contains_key(&second.id));
}

/// A bare quote of `target`, or of an excerpt of it.
fn quote(
    target: opensecond_core::MessageId,
    excerpt: Option<&str>,
) -> opensecond_core::message::ReplyQuote {
    opensecond_core::message::ReplyQuote {
        target,
        excerpt: excerpt.map(str::to_owned),
        comment: None,
    }
}

#[tokio::test]
async fn quote_comments_are_kept_trimmed_per_quote_and_blank_ones_dropped() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    let answer = messages
        .append_attributed(
            answer("Ship on Friday. Then write the docs."),
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            at(1),
        )
        .await
        .unwrap();
    let commented = |excerpt: &str, comment: &str| opensecond_core::message::ReplyQuote {
        comment: Some(comment.to_owned()),
        ..quote(answer.id, Some(excerpt))
    };
    let reply = messages
        .append_with_files_and_quotes(
            said(""),
            &[],
            &[
                commented("Ship on Friday.", "  why not Thursday?  "),
                commented("Then write the docs.", "   "),
                quote(answer.id, None),
            ],
            at(2),
        )
        .await
        .unwrap();

    let expected = vec![
        commented("Ship on Friday.", "why not Thursday?"),
        quote(answer.id, Some("Then write the docs.")),
        quote(answer.id, None),
    ];
    let loaded = messages.quotes(&[reply.id]).await.unwrap();
    assert_eq!(loaded.get(&reply.id), Some(&expected));
    let history = db
        .snapshots()
        .history(RoomId::MAIN, HistoryQuery::default())
        .await
        .unwrap();
    assert_eq!(history.quotes.get(&reply.id), Some(&expected));
}

#[tokio::test]
async fn owner_room_crud_enforces_unique_names_project_links_and_archiving() {
    use opensecond_core::task::board::ProjectChange;
    use opensecond_db::RoomStoreError;

    let (_dir, db) = database().await;
    let rooms = db.rooms();

    let proj = db
        .projects()
        .set(
            None,
            ProjectChange {
                name: Some("WebApp".to_owned()),
                ..Default::default()
            },
            at(0),
        )
        .await
        .unwrap();

    // Create with trimmed name and optional project link.
    let frontend = rooms
        .create_owner("  Frontend  ", Some(proj), at(1))
        .await
        .unwrap();
    assert_eq!(frontend.name, "Frontend");
    assert_eq!(frontend.project, Some(proj));
    assert_eq!(frontend.archived_at, None);
    assert!(!frontend.is_archived());

    // Case-insensitive duplicate (including Main) is refused.
    let dup = rooms.create_owner("frontend", None, at(2)).await;
    assert!(matches!(
        dup,
        Err(RoomStoreError::DuplicateName {
            existing_id,
            archived: false,
            ..
        }) if existing_id == frontend.id
    ));
    let main_dup = rooms.create_owner(" main ", None, at(2)).await;
    assert!(matches!(
        main_dup,
        Err(RoomStoreError::DuplicateName {
            existing_id,
            archived: false,
            ..
        }) if existing_id == RoomId::MAIN
    ));

    // Create another room, verify self-rename case change works and collision is refused.
    let ops = rooms.create_owner("Ops", None, at(3)).await.unwrap();
    let ops_lower = rooms
        .update_owner(ops.id, Some("ops"), None, None)
        .await
        .unwrap();
    assert_eq!(ops_lower.name, "ops");
    let collide = rooms
        .update_owner(ops.id, Some("FRONTEND"), None, None)
        .await;
    assert!(matches!(
        collide,
        Err(RoomStoreError::DuplicateName { existing_id, .. }) if existing_id == frontend.id
    ));

    // Link, unlink, archive, and restore.
    let linked = rooms
        .update_owner(ops.id, None, Some(Some(proj)), None)
        .await
        .unwrap();
    assert_eq!(linked.project, Some(proj));
    let unlinked = rooms
        .update_owner(ops.id, None, Some(None), None)
        .await
        .unwrap();
    assert_eq!(unlinked.project, None);

    let archived = rooms.set_archived(frontend.id, Some(at(5))).await.unwrap();
    assert!(archived.is_archived());
    assert_eq!(archived.archived_at, Some(at(5)));

    let dup_archived = rooms.create_owner("Frontend", None, at(6)).await;
    assert!(matches!(
        dup_archived,
        Err(RoomStoreError::DuplicateName {
            existing_id,
            archived: true,
            ..
        }) if existing_id == frontend.id
    ));

    let restored = rooms.set_archived(frontend.id, None).await.unwrap();
    assert!(!restored.is_archived());
    assert_eq!(restored.archived_at, None);

    let missing = rooms.set_archived(RoomId::new(999), Some(at(7))).await;
    assert!(matches!(missing, Err(RoomStoreError::NotFound(id)) if id == RoomId::new(999)));
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end channel delete guard and cascade test"
)]
async fn delete_channel_cascades_cleanly_and_protects_special_rooms() {
    use opensecond_core::agents::{Agent, AgentId};
    use opensecond_core::scope::{AgentMode, LanePolicy, RosterEntry, ScopeRole};
    use opensecond_core::task::{TaskId, Who};
    use opensecond_db::{NewTask, NewThreadRoom, RoomStoreError, SettingKey};

    let (_dir, db) = database().await;
    let rooms = db.rooms();

    // Protected rooms are refused without mutation.
    assert!(matches!(
        rooms.delete_channel(RoomId::MAIN).await,
        Err(RoomStoreError::MainProtected)
    ));
    assert!(matches!(
        rooms.delete_channel(RoomId::new(9999)).await,
        Err(RoomStoreError::NotFound(id)) if id == RoomId::new(9999)
    ));

    let agent = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("helper").unwrap(),
                name: "Helper".to_owned(),
                dm_room_id: None,
                ..Agent::main()
            },
            at(1),
        )
        .await
        .unwrap();
    let agent_room = agent.dm_room_id.unwrap();
    assert!(matches!(
        rooms.check_deletable(agent_room).await,
        Err(RoomStoreError::AgentRoomProtected)
    ));
    assert!(matches!(
        rooms.delete_channel(agent_room).await,
        Err(RoomStoreError::AgentRoomProtected)
    ));

    let family = db.family().home_room("sam", at(2)).await.unwrap();
    assert!(matches!(
        rooms.delete_channel(family.id).await,
        Err(RoomStoreError::FamilyRoomProtected)
    ));

    // Create channel, sibling channel, messages, task, bounded thread, and metadata.
    let chan = rooms
        .create_owner("release-plan", None, at(3))
        .await
        .unwrap();
    let sibling = rooms.create_owner("general", None, at(4)).await.unwrap();
    let msg1 = db
        .messages()
        .append(
            NewMessage {
                room: chan.id,
                author: Author::User,
                text: "First note".to_owned(),
                reply_to: None,
            },
            at(5),
        )
        .await
        .unwrap();
    let msg2 = db
        .messages()
        .append_attributed(
            NewMessage {
                room: chan.id,
                author: Author::Assistant,
                text: "Reply".to_owned(),
                reply_to: Some(msg1.id),
            },
            Some(&AgentId::MAIN),
            0,
            None,
            at(6),
        )
        .await
        .unwrap();

    db.pinned_messages().pin(msg1.id, at(7)).await.unwrap();
    db.room_cards()
        .set(chan.id, "Release plan summary", "owner", at(8))
        .await
        .unwrap();
    db.room_links()
        .upsert(
            chan.id,
            sibling.id,
            "informs",
            Some("feeds"),
            "owner",
            at(9),
        )
        .await
        .unwrap();
    db.room_links()
        .upsert(sibling.id, chan.id, "relates_to", None, "owner", at(10))
        .await
        .unwrap();
    db.scopes()
        .put_agent(
            chan.id,
            &RosterEntry {
                agent: AgentId::MAIN,
                mode: AgentMode::Active,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::Member,
                added_by: None,
                added_at: at(11),
                share_past_messages: true,
                history_cutoff_message_id: None,
            },
        )
        .await
        .unwrap();
    db.scopes().star("owner", chan.id, at(12)).await.unwrap();
    db.scopes()
        .advance_cursor(chan.id, &AgentId::MAIN, msg2.id, at(13))
        .await
        .unwrap();

    let outside_task = db
        .tasks()
        .create(
            NewTask {
                title: "Kept outside channel".to_owned(),
                thread: Some(opensecond_db::NewTaskThread {
                    parent: sibling.id,
                    anchor: None,
                    name: Some("Kept outside channel".to_owned()),
                }),
                room: Some(chan.id),
                ..NewTask::default()
            },
            Who::Person,
            at(14),
        )
        .await
        .unwrap();
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Ship release".to_owned(),
                room: Some(chan.id),
                ..NewTask::default()
            },
            Who::Person,
            at(14),
        )
        .await
        .unwrap();
    let thread = rooms
        .create_thread(
            NewThreadRoom {
                parent: chan.id,
                task: TaskId::new(task.id.get()),
                anchor: Some(msg1.id),
                name: "Ship release".to_owned(),
                project: None,
            },
            at(15),
        )
        .await
        .unwrap();

    assert!(matches!(
        rooms.delete_channel(thread.id).await,
        Err(RoomStoreError::TaskThreadNotChannel)
    ));

    let target_key: SettingKey<String> = SettingKey::named(format!("roomTarget:{}", chan.id));
    let session_key: SettingKey<String> = SettingKey::named(format!("agentSession:{}", chan.id));
    let lane_key: SettingKey<String> =
        SettingKey::named(format!("agentSession:scope:{}/agent:helper", chan.id));
    let stopped_key: SettingKey<i64> = SettingKey::named(format!("stoppedThrough:{}", chan.id));
    db.settings()
        .set(&target_key, &"local".to_owned())
        .await
        .unwrap();
    db.settings()
        .set(&session_key, &"s1".to_owned())
        .await
        .unwrap();
    db.settings()
        .set(&lane_key, &"s2".to_owned())
        .await
        .unwrap();
    db.settings()
        .set(&stopped_key, &msg2.id.get())
        .await
        .unwrap();

    let to_stop = rooms.check_deletable(chan.id).await.unwrap();
    assert_eq!(to_stop, vec![chan.id, thread.id]);

    let deleted = rooms.delete_channel(chan.id).await.unwrap();
    assert_eq!(deleted.room.id, chan.id);
    assert_eq!(deleted.removed_room_ids, vec![chan.id, thread.id]);

    // Channel and its bounded child thread are gone; sibling and Main remain.
    assert!(rooms.get(chan.id).await.unwrap().is_none());
    assert!(rooms.get(thread.id).await.unwrap().is_none());
    assert!(rooms.get(RoomId::MAIN).await.unwrap().is_some());
    assert!(rooms.get(sibling.id).await.unwrap().is_some());

    // Messages, pins, cards, links, scopes, stars, cursors, and settings are cleaned up.
    assert_eq!(
        db.messages()
            .page(chan.id, HistoryQuery::default())
            .await
            .unwrap(),
        []
    );
    assert_eq!(
        db.pinned_messages().list_for_room(chan.id).await.unwrap().0,
        []
    );
    assert_eq!(db.room_cards().get(chan.id).await.unwrap(), None);
    assert_eq!(db.room_links().touching(sibling.id).await.unwrap(), []);
    assert_eq!(db.scopes().roster(chan.id).await.unwrap(), []);
    assert_eq!(db.scopes().stars("owner").await.unwrap(), []);
    assert_eq!(db.scopes().cursors().await.unwrap(), []);
    assert!(db.settings().get(&target_key).await.unwrap().is_none());
    assert!(db.settings().get(&session_key).await.unwrap().is_none());
    assert!(db.settings().get(&lane_key).await.unwrap().is_none());
    assert!(db.settings().get(&stopped_key).await.unwrap().is_none());

    // Bounded child thread and its thread_work cascade with the deleted channel; unrelated work
    // thread outside the channel survives with its origin_room pointer cleared.
    assert!(db.tasks().get(task.id).await.unwrap().is_none());
    let preserved = db.tasks().get(outside_task.id).await.unwrap().unwrap();
    assert_eq!(preserved.room, None);
}

#[tokio::test]
async fn assistant_messages_require_attribution_and_files_commit_atomically() {
    use opensecond_core::message::ReplyQuote;
    use opensecond_db::DbError;

    let (_dir, db) = database().await;
    let messages = db.messages();
    let user_msg = messages.append(said("seed"), at(0)).await.unwrap();
    let assistant_new = || NewMessage {
        room: RoomId::MAIN,
        author: Author::Assistant,
        text: "unattributed".to_owned(),
        reply_to: Some(user_msg.id),
    };

    assert!(matches!(
        messages.append(assistant_new(), at(1)).await,
        Err(DbError::MissingAssistantAttribution)
    ));
    assert!(matches!(
        messages
            .append_with_files(assistant_new(), &[], at(1))
            .await,
        Err(DbError::MissingAssistantAttribution)
    ));
    assert!(matches!(
        messages
            .append_with_files_and_quote(assistant_new(), &[], Some("seed"), at(1))
            .await,
        Err(DbError::MissingAssistantAttribution)
    ));
    assert!(matches!(
        messages
            .append_with_files_and_quotes(
                assistant_new(),
                &[],
                &[ReplyQuote {
                    target: user_msg.id,
                    excerpt: Some("seed".to_owned()),
                    comment: None,
                }],
                at(1),
            )
            .await,
        Err(DbError::MissingAssistantAttribution)
    ));
    assert!(matches!(
        messages
            .append_attributed(assistant_new(), None, 1, None, at(1))
            .await,
        Err(DbError::MissingAssistantAttribution)
    ));
    assert!(matches!(
        messages
            .append_attributed_with_files(assistant_new(), &[], None, 1, None, at(1))
            .await,
        Err(DbError::MissingAssistantAttribution)
    ));
    assert_eq!(messages.count_in_room(RoomId::MAIN).await.unwrap(), 1);
}

#[tokio::test]
async fn append_attributed_with_files_is_atomic_and_clears_non_assistant() {
    use opensecond_core::FileId;
    use opensecond_core::agents::AgentId;
    use opensecond_core::upload::{FileKind, NewFile};

    let (_dir, db) = database().await;
    let messages = db.messages();
    let user_msg = messages.append(said("seed"), at(0)).await.unwrap();
    let assistant_new = || NewMessage {
        room: RoomId::MAIN,
        author: Author::Assistant,
        text: "with file".to_owned(),
        reply_to: Some(user_msg.id),
    };

    // Invalid file rolls back the attributed message insert atomically.
    assert!(
        messages
            .append_attributed_with_files(
                assistant_new(),
                &[FileId::new(999)],
                Some(&AgentId::MAIN),
                2,
                None,
                at(2),
            )
            .await
            .is_err()
    );
    assert_eq!(messages.count_in_room(RoomId::MAIN).await.unwrap(), 1);

    // Valid atomic insert persists message, attribution, hop, and files together.
    let file = db
        .files()
        .add(
            NewFile {
                stored_name: "notes.txt".to_owned(),
                name: "notes.txt".to_owned(),
                kind: FileKind::File,
                size: 12,
                width: None,
                height: None,
                thumbhash: None,
            },
            at(3),
        )
        .await
        .unwrap();
    let stored = messages
        .append_attributed_with_files(
            assistant_new(),
            &[file.id],
            Some(&AgentId::MAIN),
            3,
            None,
            at(3),
        )
        .await
        .unwrap();
    assert_eq!(stored.author_agent_id, Some(AgentId::MAIN));
    assert_eq!(stored.hop, 3);
    let attached = db.files().of_messages(&[stored.id]).await.unwrap();
    assert_eq!(attached.get(&stored.id).unwrap().len(), 1);

    // User and Event messages always store author_agent_id = None, hop = 0, run_id = None.
    for author in [Author::User, Author::Event] {
        let row = messages
            .append_attributed_with_files(
                NewMessage {
                    room: RoomId::MAIN,
                    author,
                    text: "non-assistant".to_owned(),
                    reply_to: None,
                },
                &[],
                Some(&AgentId::MAIN),
                5,
                Some(42),
                at(4),
            )
            .await
            .unwrap();
        assert_eq!(row.author_agent_id, None);
        assert_eq!(row.hop, 0);
        assert_eq!(row.run_id, None);
    }
}

#[tokio::test]
async fn room_card_clear_and_update_owner_fields_space_cascade() {
    use opensecond_core::SpaceId;
    use opensecond_core::task::Who;
    use opensecond_db::{NewSpace, NewTask, RoomOwnerUpdate};

    let (_dir, db) = database().await;
    let rooms = db.rooms();

    let chan = rooms.create_owner("platform", None, at(1)).await.unwrap();
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Subtask".to_owned(),
                room: Some(chan.id),
                ..NewTask::default()
            },
            Who::Person,
            at(2),
        )
        .await
        .unwrap();
    let thread = rooms.of_task(task.id).await.unwrap().unwrap();
    let nested = db
        .scopes()
        .create_thread(thread.id, "Nested", at(3))
        .await
        .unwrap();

    // Room card set & clear.
    db.room_cards()
        .set(chan.id, "Platform channel summary", "person", at(4))
        .await
        .unwrap();
    assert_eq!(
        db.room_cards().get(chan.id).await.unwrap().unwrap().body,
        "Platform channel summary"
    );
    assert!(db.room_cards().clear(chan.id).await.unwrap());
    assert!(!db.room_cards().clear(chan.id).await.unwrap());
    assert!(db.room_cards().get(chan.id).await.unwrap().is_none());

    // Moving the channel to a new Space cascades to all bounded descendants.
    let space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Engineering".to_owned(),
                ..NewSpace::default()
            },
            at(5),
        )
        .await
        .unwrap();
    let moved = rooms
        .update_owner_fields(
            chan.id,
            RoomOwnerUpdate {
                name: Some("platform-core".to_owned()),
                space: Some(space.id),
                ..RoomOwnerUpdate::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(moved.name, "platform-core");
    assert_eq!(
        db.scopes().meta(chan.id).await.unwrap().unwrap().space,
        space.id
    );
    assert_eq!(
        db.scopes().meta(thread.id).await.unwrap().unwrap().space,
        space.id
    );
    assert_eq!(
        db.scopes().meta(nested.id).await.unwrap().unwrap().space,
        space.id
    );
    // Main remains in the Personal Space.
    assert_eq!(
        db.scopes().meta(RoomId::MAIN).await.unwrap().unwrap().space,
        SpaceId::PERSONAL
    );
}

#[tokio::test]
async fn open_thread_rooms_and_filter_active_thread_ids_newest_first() {
    use opensecond_core::task::{Status, TaskChange, Who};
    use opensecond_db::NewTask;

    let (_dir, db) = database().await;
    let rooms = db.rooms();
    let tasks = db.tasks();

    let make = |title: &str, status: Status, ts: i64| {
        let tasks = tasks.clone();
        let title = title.to_owned();
        async move {
            let (task, room) = tasks
                .create_with_thread(
                    NewTask {
                        title,
                        room: Some(RoomId::MAIN),
                        ..NewTask::default()
                    },
                    Who::Person,
                    at(ts),
                )
                .await
                .unwrap();
            if status != Status::Todo {
                tasks
                    .update(
                        task.id,
                        TaskChange {
                            status: Some(status),
                            action: (status == Status::Waiting)
                                .then(|| Some("Review update".to_owned())),
                            ..TaskChange::default()
                        },
                        Who::Person,
                        None,
                        at(ts),
                    )
                    .await
                    .unwrap();
            }
            room.unwrap().id
        }
    };

    let todo = make("Todo task", Status::Todo, 10).await;
    let done = make("Done task", Status::Done, 20).await;
    let canceled = make("Canceled task", Status::Canceled, 30).await;
    let working_old = make("Working old", Status::Working, 40).await;
    let waiting_mid = make("Waiting mid", Status::Waiting, 50).await;
    let archived_active = make("Archived working", Status::Working, 60).await;
    rooms
        .set_archived(archived_active, Some(at(65)))
        .await
        .unwrap();
    let working_new = make("Working new", Status::Working, 70).await;

    let open = rooms.open_thread_rooms().await.unwrap();
    let open_ids = rooms.open_thread_ids().await.unwrap();
    let expected_open = vec![working_new, waiting_mid, working_old, canceled, done, todo];
    assert_eq!(open_ids, expected_open);
    assert_eq!(
        open.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        expected_open
    );

    let active = tasks.filter_active_thread_ids(&open).await.unwrap();
    assert_eq!(active, vec![working_new, waiting_mid, working_old]);
}
