//! What the assistant remembers: the `notes`, the `corrections`, and recall's index (`docs`
//! with its `docs_fts` full-text index, `vecs`, `marks` and `transcript_offsets`).

use std::collections::HashSet;

use opensecond_core::RoomId;
use opensecond_core::memory::learning::{
    CorrectionSource, NewCorrection, TrialJudge, trial_window,
};
use opensecond_core::memory::notes::NoteAuthor;
use opensecond_core::memory::recall::NewDoc;
use opensecond_core::message::{Author, NewMessage};
use opensecond_db::{IndexBatch, OwnerNote, TranscriptOffset, TrialEnd};

use crate::common::{at, database};

#[tokio::test]
async fn notes_are_saved_edited_resent_and_deleted() {
    let (_dir, db) = database().await;
    let notes = db.notes();
    let first = OwnerNote {
        uid: "note-0001",
        text: "Slept well",
        at: at(0),
        day: "2027-01-15",
    };
    let saved = notes.save_owners(&first, at(1)).await.unwrap();
    assert_eq!(saved.who, NoteAuthor::Owner);
    assert_eq!((saved.created, saved.updated), (at(1), at(1)));

    let resent = notes.save_owners(&first, at(5)).await.unwrap();
    assert_eq!(resent.updated, at(1), "the same text again changes nothing");

    let edit = OwnerNote {
        text: "Slept badly",
        at: at(9),
        day: "2027-01-16",
        ..first.clone()
    };
    let edited = notes.save_owners(&edit, at(10)).await.unwrap();
    assert_eq!(edited.text, "Slept badly");
    assert_eq!(
        (edited.at, edited.day.as_str()),
        (at(0), "2027-01-15"),
        "an edit keeps its time"
    );
    assert_eq!(edited.updated, at(10));

    let entry = notes
        .write_assistants("2027-01-15", "A calm day.", at(20))
        .await
        .unwrap();
    assert_eq!(entry.who, NoteAuthor::Assistant);
    let rewritten = notes
        .write_assistants("2027-01-15", "A good day.", at(30))
        .await
        .unwrap();
    assert_eq!(
        (rewritten.uid, rewritten.created),
        (entry.uid.clone(), at(20))
    );

    let listed = notes
        .list(Some("2027-01-15"), Some("2027-01-15"))
        .await
        .unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].who, NoteAuthor::Assistant, "newest first");
    assert_eq!(
        notes.list(Some("2027-01-16"), None).await.unwrap(),
        [] as [opensecond_core::memory::notes::Note; 0]
    );

    let taken_over = OwnerNote {
        uid: &entry.uid,
        ..first.clone()
    };
    assert_eq!(
        notes.save_owners(&taken_over, at(40)).await.unwrap().text,
        "A good day.",
        "the app can't overwrite the assistant's entry"
    );
    assert_eq!(
        notes.owners_changed_after(Some(at(5))).await.unwrap().len(),
        1
    );
    assert_eq!(
        notes.owners_changed_after(Some(at(10))).await.unwrap(),
        [] as [opensecond_core::memory::notes::Note; 0]
    );

    assert!(!notes.delete_owners(&entry.uid).await.unwrap());
    assert!(notes.delete_owners("note-0001").await.unwrap());
    assert_eq!(notes.get("note-0001").await.unwrap(), None);
}

fn correction(minutes: i64, lesson: Option<&str>) -> NewCorrection {
    NewCorrection {
        said: "you didn't check".to_owned(),
        wrong: "I guessed".to_owned(),
        lesson: lesson.map(str::to_owned),
        lesson_to_owner: lesson.map(|_| "I check first now.".to_owned()),
        source: CorrectionSource::Assistant,
        at: at(minutes),
    }
}

#[tokio::test]
async fn corrections_and_their_trials() {
    let (_dir, db) = database().await;
    let corrections = db.corrections();
    let with_lesson = corrections
        .log(correction(10, Some("Check first.")))
        .await
        .unwrap();
    let without = corrections.log(correction(20, None)).await.unwrap();
    let kept = corrections
        .log(correction(30, Some("Say when unsure.")))
        .await
        .unwrap();

    assert_eq!(corrections.since(at(0)).await.unwrap().len(), 3);
    assert_eq!(corrections.since(at(15)).await.unwrap()[0].id, without);
    let open: Vec<i64> = corrections
        .open_trials(at(0))
        .await
        .unwrap()
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(open, vec![with_lesson, kept]);
    assert_eq!(
        corrections.since(at(0)).await.unwrap()[0]
            .lesson_to_owner
            .as_deref(),
        Some("I check first now."),
        "the owner's line is kept with the lesson"
    );

    assert!(
        corrections
            .keep_trial(kept, 4, TrialJudge::Owner, at(40))
            .await
            .unwrap()
    );
    assert_eq!(
        corrections.trial_end(kept).await.unwrap(),
        Some(TrialEnd::Kept(Some(4)))
    );
    assert!(
        !corrections
            .drop_trial(without, TrialJudge::Owner, at(40), at(0))
            .await
            .unwrap(),
        "no lesson, no trial"
    );
    assert!(
        !corrections
            .drop_trial(with_lesson, TrialJudge::Owner, at(40), at(10))
            .await
            .unwrap(),
        "past its days"
    );
    assert!(
        corrections
            .drop_trial(with_lesson, TrialJudge::Owner, at(40), trial_window(at(40)))
            .await
            .unwrap()
    );
    assert_eq!(
        corrections.trial_end(with_lesson).await.unwrap(),
        Some(TrialEnd::Dropped(Some("owner".to_owned())))
    );
    assert_eq!(
        corrections.open_trials(at(0)).await.unwrap(),
        [] as [opensecond_core::memory::learning::Correction; 0]
    );
    assert_eq!(corrections.trial_end(99).await.unwrap(), None);
}

fn doc(source: &str, reference: &str, text: &str) -> NewDoc {
    NewDoc {
        source: source.to_owned(),
        reference: reference.to_owned(),
        at: Some(at(1)),
        title: format!("{source} {reference}"),
        text: text.to_owned(),
        place: reference.to_owned(),
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "exercises FTS indexing, piece trimming, and sidecar vector invalidation in sequence"
)]
async fn the_index_finds_words_and_keeps_its_pieces_in_step() {
    let (_dir, db) = database().await;
    db.messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "The roof tiles arrive on Monday".to_owned(),
                reply_to: None,
            },
            at(1),
        )
        .await
        .unwrap();
    let recall = db.recall();
    let scope = opensecond_core::memory::recall::ReadableScope::Space {
        space: opensecond_core::SpaceId::PERSONAL,
        room_cutoff: None,
    };
    let batch = IndexBatch {
        docs: vec![
            doc("chat", "chat:1", "The roof tiles arrive on Monday"),
            doc("fact", "home/roof", "The roofer is called Grace"),
        ],
        only: Vec::new(),
        marks: vec![("chat".to_owned(), "1".to_owned())],
    };
    assert!(recall.index(&batch).await.unwrap());
    assert!(
        !recall.index(&batch).await.unwrap(),
        "nothing changed the second time"
    );
    assert_eq!(recall.mark("chat").await.unwrap().as_deref(), Some("1"));
    assert_eq!(recall.count().await.unwrap(), 2);

    // docs_fts: the words, stemmed ("tile" finds "tiles").
    let found = recall
        .search_words("\"tile\" OR \"nothing\"", 10, &scope)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].reference, "chat:1");

    // A long text is in pieces; when it gets shorter, its later pieces go.
    let long = format!("{}\n\n{}", "alpha ".repeat(200), "omega ".repeat(200));
    let pieces = IndexBatch {
        docs: vec![doc("note", "note:a", &long)],
        ..IndexBatch::default()
    };
    recall.index(&pieces).await.unwrap();
    assert_eq!(recall.count_of("note").await.unwrap(), 2);
    assert_eq!(
        recall.search_words("\"omega\"", 10, &scope).await.unwrap()[0].reference,
        "note:a#1"
    );
    let shorter = IndexBatch {
        docs: vec![doc("note", "note:a", "alpha only")],
        ..IndexBatch::default()
    };
    recall.index(&shorter).await.unwrap();
    assert_eq!(recall.count_of("note").await.unwrap(), 1);
    assert_eq!(
        recall.search_words("\"omega\"", 10, &scope).await.unwrap(),
        [] as [opensecond_core::memory::recall::Doc; 0]
    );

    // vecs: a changed piece loses its vector; a dropped one too.
    let ids: Vec<i64> = recall
        .unembedded(32)
        .await
        .unwrap()
        .iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(ids.len(), 3);
    let fact = recall.search_words("\"roofer\"", 1, &scope).await.unwrap()[0].id;
    assert_eq!(ids[0], fact, "the facts first");
    recall
        .store_vectors(
            &ids.iter()
                .map(|id| (*id, vec![0.5, -0.25]))
                .collect::<Vec<_>>(),
        )
        .await
        .unwrap();
    assert_eq!(
        recall.unembedded(32).await.unwrap(),
        [] as [opensecond_core::memory::recall::Doc; 0]
    );
    let stored = recall.vectors().await.unwrap();
    assert_eq!(stored[0].1, vec![0.5, -0.25]);
    let vecs_path = recall.vecs_path().unwrap();
    assert!(vecs_path.is_file(), "sidecar vecs.db created on write");
    let changed = IndexBatch {
        docs: vec![doc("chat", "chat:1", "The roof tiles arrive on Tuesday")],
        ..IndexBatch::default()
    };
    recall.index(&changed).await.unwrap();
    assert_eq!(recall.vector_ids().await.unwrap().len(), 2);
    assert_eq!(
        recall
            .search_words("\"tuesday\"", 10, &scope)
            .await
            .unwrap()[0]
            .reference,
        "chat:1",
        "the update trigger indexed the new words"
    );
    assert_eq!(
        recall.search_words("\"monday\"", 10, &scope).await.unwrap(),
        [] as [opensecond_core::memory::recall::Doc; 0],
        "and dropped the old ones"
    );
    let only = IndexBatch {
        only: vec![("fact".to_owned(), HashSet::new())],
        ..IndexBatch::default()
    };
    assert!(
        recall.index(&only).await.unwrap(),
        "a fact no longer kept is dropped"
    );
    assert_eq!(recall.vector_ids().await.unwrap().len(), 1);
    assert_eq!(
        recall.search_words("\"roofer\"", 1, &scope).await.unwrap(),
        [] as [opensecond_core::memory::recall::Doc; 0]
    );
    let known = recall.docs(&[ids[0], ids[1], ids[2]]).await.unwrap();
    assert_eq!(known.len(), 2);
}

#[tokio::test]
async fn transcript_offsets_are_kept_and_forgotten() {
    let (_dir, db) = database().await;
    let recall = db.recall();
    let path = "/data/transcripts/a.jsonl";
    let read = TranscriptOffset {
        offset: 120,
        line: 2,
    };
    let docs = [doc(
        "session",
        &format!("{path}:2"),
        "we chose the blue door",
    )];
    assert!(recall.read_transcript(path, read, &docs).await.unwrap());
    assert_eq!(recall.transcript_offset(path).await.unwrap(), Some(read));
    assert_eq!(
        recall.transcript_offsets().await.unwrap().get(path),
        Some(&read)
    );
    recall.forget_transcript(path).await.unwrap();
    assert_eq!(recall.transcript_offset(path).await.unwrap(), None);
    assert_eq!(recall.count().await.unwrap(), 0);
}

#[tokio::test]
async fn the_conversation_reads_back_without_events() {
    let (_dir, db) = database().await;
    let messages = db.messages();
    for (author, text, minutes) in [
        (Author::User, "Hello", 1),
        (Author::Event, "a program said something", 2),
        (Author::Assistant, "Hi there", 3),
        (Author::Assistant, "", 4),
    ] {
        let new = NewMessage {
            room: RoomId::MAIN,
            author,
            text: text.to_owned(),
            reply_to: None,
        };
        if author == Author::Assistant {
            messages
                .append_attributed(
                    new,
                    Some(&opensecond_core::agents::AgentId::MAIN),
                    0,
                    None,
                    at(minutes),
                )
                .await
                .unwrap();
        } else {
            messages.append(new, at(minutes)).await.unwrap();
        }
    }
    let conversation = db.conversation();
    let said = conversation.said_since(at(0)).await.unwrap();
    assert_eq!(
        said.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
        ["Hello", "Hi there"]
    );
    assert!(said[0].mine && !said[1].mine);
    assert_eq!(said[0].room_name, "Main");
    let after = conversation.said_after(Some(said[0].id), 10).await.unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(
        conversation.said_after(None, 1).await.unwrap()[0].text,
        "Hello"
    );
    let rooms = conversation
        .rooms_of(&[
            said[0].id,
            said[1].id,
            opensecond_core::MessageId::new(9_999),
        ])
        .await
        .unwrap();
    assert_eq!(rooms.len(), 2, "a message that isn't there has no room");
    assert_eq!(rooms[&said[1].id], (RoomId::MAIN, "Main".to_owned()));
    assert!(conversation.rooms_of(&[]).await.unwrap().is_empty());
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies mixed F32/F16/Int8 decoding, block ranking, pragmas, and reopen in one flow"
)]
async fn sidecar_reads_mixed_f32_f16_int8_and_sets_pragmas() {
    use opensecond_core::memory::recall::{VectorEncoding, encode_vector_blob, normalised};
    use sea_orm::{ConnectionTrait, DbBackend, Statement};

    let (dir, db) = database().await;
    let recall = db.recall();
    let batch = IndexBatch {
        docs: vec![
            doc("chat", "chat:1", "first"),
            doc("chat", "chat:2", "second"),
            doc("chat", "chat:3", "third"),
        ],
        ..IndexBatch::default()
    };
    recall.index(&batch).await.unwrap();
    let ids: Vec<i64> = recall
        .unembedded(10)
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    let v1 = normalised(vec![1.0, 0.0, 0.0, 0.0]);
    let v2 = normalised(vec![0.0, 1.0, 0.0, 0.0]);
    let v3 = normalised(vec![0.0, 0.0, 1.0, 0.0]);

    recall
        .store_vectors_with_encoding(&[(ids[0], v1.clone())], VectorEncoding::F32)
        .await
        .unwrap();
    recall
        .store_vectors_with_encoding(&[(ids[1], v2.clone())], VectorEncoding::F16)
        .await
        .unwrap();
    recall
        .store_vectors_with_encoding(&[(ids[2], v3.clone())], VectorEncoding::Int8)
        .await
        .unwrap();

    // Verify decoded roundtrip across all three encodings transparently.
    let decoded: std::collections::HashMap<i64, Vec<f32>> =
        recall.vectors().await.unwrap().into_iter().collect();
    assert_eq!(decoded.len(), 3);
    assert_eq!(decoded[&ids[0]], v1);
    for (a, b) in decoded[&ids[1]].iter().zip(&v2) {
        assert!((a - b).abs() < 1e-3);
    }
    for (a, b) in decoded[&ids[2]].iter().zip(&v3) {
        assert!((a - b).abs() < 0.01);
    }

    // Verify flat quantized block load and nearest() ranking across mixed blobs.
    let scope = opensecond_core::memory::recall::ReadableScope::Space {
        space: opensecond_core::SpaceId::PERSONAL,
        room_cutoff: None,
    };
    let block = recall.load_vectors_block().await.unwrap();
    assert_eq!(block.len(), 3);
    assert_eq!(block.nearest(&v2, 1, &scope)[0].0, ids[1]);
    assert_eq!(block.nearest(&v3, 1, &scope)[0].0, ids[2]);

    // Verify main.vecs remains empty while vecs.db holds WAL, secure_delete, and idx_vecs_id.
    let main_url =
        opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let vecs_path = dir.path().join(opensecond_db::VECS_FILE);
    assert_eq!(recall.vecs_path(), Some(vecs_path.as_path()));
    assert!(vecs_path.is_file());
    db.close().await.unwrap();

    let raw_main = sea_orm::Database::connect(main_url.as_str()).await.unwrap();
    let main_count: i64 = raw_main
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT count(*) FROM vecs",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(main_count, 0);
    raw_main.close().await.unwrap();

    let vecs_url = opensecond_db::DatabaseUrl::from_path(&vecs_path).unwrap();
    let raw_vecs = sea_orm::Database::connect(vecs_url.as_str()).await.unwrap();
    let row = raw_vecs
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA journal_mode",
        ))
        .await
        .unwrap()
        .unwrap();
    let journal: String = row.try_get_by_index(0).unwrap();
    assert_eq!(journal, "wal", "journal_mode must persist as wal");
    let idx = raw_vecs
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_vecs_id'",
        ))
        .await
        .unwrap();
    assert!(idx.is_some(), "covering index idx_vecs_id must exist");

    // Mix in an untagged raw f32 blob written straight into vecs.db and confirm reopen reads it.
    let raw_blob = encode_vector_blob(&v1, VectorEncoding::F32);
    raw_vecs
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "UPDATE vecs SET v = ? WHERE id = ?",
            [raw_blob.into(), ids[0].into()],
        ))
        .await
        .unwrap();
    raw_vecs.close().await.unwrap();

    let reopened = opensecond_db::Database::open_existing(&main_url)
        .await
        .unwrap();
    assert_eq!(reopened.recall().vectors().await.unwrap().len(), 3);
    reopened.close().await.unwrap();
}

#[tokio::test]
async fn open_existing_never_creates_sidecar_and_reads_legacy_vecs() {
    use opensecond_core::memory::recall::{VectorEncoding, encode_vector_blob, normalised};
    use sea_orm::{ConnectionTrait, DbBackend, Statement};

    let dir = tempfile::tempdir().unwrap();
    let alien_path = dir.path().join("alien.db");
    std::fs::File::create(&alien_path).unwrap();
    let alien_url = opensecond_db::DatabaseUrl::from_path(&alien_path).unwrap();
    let alien_conn = sea_orm::Database::connect(alien_url.as_str())
        .await
        .unwrap();
    alien_conn
        .execute_unprepared("CREATE TABLE other (id INTEGER PRIMARY KEY);")
        .await
        .unwrap();
    alien_conn.close().await.unwrap();
    assert!(matches!(
        opensecond_db::Database::open_existing(&alien_url).await,
        Err(opensecond_db::DbError::NotOpenSecond(_))
    ));
    assert!(!opensecond_db::vecs_path_for(&alien_path).exists());

    // Legacy DB with rows in main.vecs and no vecs.db sidecar: open_existing stays read-only
    // with respect to migration and still serves vectors from main.vecs.
    let legacy_path = dir.path().join("opensecond.db");
    let legacy_url = opensecond_db::DatabaseUrl::from_path(&legacy_path).unwrap();
    let db = opensecond_db::Database::connect(&legacy_url).await.unwrap();
    db.recall()
        .index(&IndexBatch {
            docs: vec![doc("chat", "chat:1", "legacy row")],
            ..IndexBatch::default()
        })
        .await
        .unwrap();
    let doc_id = db.recall().unembedded(1).await.unwrap()[0].id;
    db.close().await.unwrap();

    let vec = normalised(vec![0.3, 0.4, 0.5, 0.6]);
    let raw_main = sea_orm::Database::connect(legacy_url.as_str())
        .await
        .unwrap();
    raw_main
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO vecs (id, v) VALUES (?, ?)",
            [
                doc_id.into(),
                encode_vector_blob(&vec, VectorEncoding::F32).into(),
            ],
        ))
        .await
        .unwrap();
    raw_main.close().await.unwrap();

    let sidecar_path = opensecond_db::vecs_path_for(&legacy_path);
    assert!(!sidecar_path.exists());
    let existing = opensecond_db::Database::open_existing(&legacy_url)
        .await
        .unwrap();
    let read = existing.recall().vectors().await.unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].1, vec);
    assert!(
        !sidecar_path.exists(),
        "open_existing must not create vecs.db on read"
    );
    existing.close().await.unwrap();
}

#[tokio::test]
async fn in_memory_recall_store_roundtrips_without_disk_files() {
    use opensecond_core::memory::recall::normalised;
    use sea_orm::{ConnectOptions, ConnectionTrait, DbBackend, Statement};

    let mut options = ConnectOptions::new("sqlite::memory:");
    options
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .sqlx_logging(false);
    let main_conn = sea_orm::Database::connect(options).await.unwrap();
    for sql in [
        "CREATE TABLE docs (id INTEGER PRIMARY KEY AUTOINCREMENT, source TEXT NOT NULL, reference TEXT NOT NULL, at INTEGER, title TEXT NOT NULL, text TEXT NOT NULL, place TEXT NOT NULL)",
        "CREATE UNIQUE INDEX docs_source_reference ON docs (source, reference)",
        "CREATE VIRTUAL TABLE docs_fts USING fts5(title, text, content='docs', content_rowid='id', tokenize='porter unicode61 remove_diacritics 2')",
        "CREATE TRIGGER docs_ai AFTER INSERT ON docs BEGIN INSERT INTO docs_fts(rowid, title, text) VALUES (new.id, new.title, new.text); END",
        "CREATE TRIGGER docs_ad AFTER DELETE ON docs BEGIN INSERT INTO docs_fts(docs_fts, rowid, title, text) VALUES ('delete', old.id, old.title, old.text); END",
        "CREATE TRIGGER docs_au AFTER UPDATE OF title, text ON docs BEGIN INSERT INTO docs_fts(docs_fts, rowid, title, text) VALUES ('delete', old.id, old.title, old.text); INSERT INTO docs_fts(rowid, title, text) VALUES (new.id, new.title, new.text); END",
        "CREATE TABLE vecs (id INTEGER PRIMARY KEY, v BLOB NOT NULL)",
        "CREATE TABLE marks (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        "CREATE TABLE transcript_offsets (path TEXT PRIMARY KEY, offset INTEGER NOT NULL, line INTEGER NOT NULL)",
    ] {
        main_conn
            .execute_raw(Statement::from_string(DbBackend::Sqlite, sql))
            .await
            .unwrap();
    }

    let store = opensecond_db::RecallStore::connect_in_memory(main_conn)
        .await
        .unwrap();
    assert!(store.vecs_path().is_none());
    store
        .index(&IndexBatch {
            docs: vec![
                doc("chat", "chat:1", "memory vector one"),
                doc("chat", "chat:2", "memory vector two"),
            ],
            ..IndexBatch::default()
        })
        .await
        .unwrap();
    let ids: Vec<i64> = store
        .unembedded(10)
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    let v1 = normalised(vec![1.0, 0.0, 0.0]);
    let v2 = normalised(vec![0.0, 1.0, 0.0]);
    store
        .store_vectors(&[(ids[0], v1.clone()), (ids[1], v2)])
        .await
        .unwrap();
    assert_eq!(store.vector_ids().await.unwrap().len(), 2);
    let scope = opensecond_core::memory::recall::ReadableScope::Space {
        space: opensecond_core::SpaceId::PERSONAL,
        room_cutoff: None,
    };
    assert_eq!(
        store
            .load_vectors_block()
            .await
            .unwrap()
            .nearest(&v1, 1, &scope)[0]
            .0,
        ids[0]
    );
    store.delete_pieces(&[ids[0]]).await.unwrap();
    assert_eq!(store.vector_ids().await.unwrap().len(), 1);
    assert_eq!(store.prune_orphaned_vectors().await.unwrap(), 0);
}

#[tokio::test]
async fn interrupted_migration_resumes_idempotently_and_verifies_parity() {
    use opensecond_core::memory::recall::{
        VectorEncoding, detect_vector_encoding, encode_vector_blob, normalised,
    };
    use sea_orm::{ConnectionTrait, DbBackend, Statement};

    let (dir, db) = database().await;
    let main_path = dir.path().join("opensecond.db");
    let vecs_path = opensecond_db::vecs_path_for(&main_path);
    let docs: Vec<NewDoc> = (1..=25)
        .map(|i| doc("chat", &format!("chat:{i}"), &format!("piece {i}")))
        .collect();
    db.recall()
        .index(&IndexBatch {
            docs,
            ..IndexBatch::default()
        })
        .await
        .unwrap();
    let ids: Vec<i64> = db
        .recall()
        .unembedded(50)
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(ids.len(), 25);
    db.close().await.unwrap();

    // Seed 25 legacy f32 vectors into main.vecs.
    let main_url = opensecond_db::DatabaseUrl::from_path(&main_path).unwrap();
    let raw_main = sea_orm::Database::connect(main_url.as_str()).await.unwrap();
    let mut legacy_rows = Vec::new();
    for (idx, id) in ids.iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "small synthetic test index")]
        let x = (idx + 1) as f32;
        let vec = normalised(vec![x, 1.0, -0.5, 0.25]);
        let blob = encode_vector_blob(&vec, VectorEncoding::F32);
        raw_main
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "INSERT INTO vecs (id, v) VALUES (?, ?)",
                [(*id).into(), blob.into()],
            ))
            .await
            .unwrap();
        legacy_rows.push((*id, encode_vector_blob(&vec, VectorEncoding::F16)));
    }
    raw_main.close().await.unwrap();

    // Simulate interruption mid-migration: first 10 rows already copied into vecs.db.
    let vecs_db = opensecond_db::VecDatabase::open(&vecs_path).await.unwrap();
    vecs_db
        .insert_missing_blobs(&legacy_rows[..10])
        .await
        .unwrap();
    assert_eq!(vecs_db.count().await.unwrap(), 10);
    vecs_db.close().await.unwrap();

    // Database::connect resumes and completes migration, verifying parity before clearing main.vecs.
    let reopened = opensecond_db::Database::connect(&main_url).await.unwrap();
    assert_eq!(reopened.recall().vector_ids().await.unwrap().len(), 25);
    // Re-running migration is a 0-row no-op.
    let second_run = reopened.recall().migrate_legacy_vecs().await.unwrap();
    assert_eq!(second_run.legacy_rows, 0);
    assert_eq!(second_run.copied_rows, 0);
    assert_eq!(second_run.cleared_legacy_rows, 0);
    reopened.close().await.unwrap();

    // Confirm main.vecs is empty (schema intact) and vecs.db stores F16 blobs.
    let raw_main = sea_orm::Database::connect(main_url.as_str()).await.unwrap();
    let remaining: i64 = raw_main
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT count(*) FROM vecs",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(remaining, 0);
    raw_main.close().await.unwrap();

    let vecs_url = opensecond_db::DatabaseUrl::from_path(&vecs_path).unwrap();
    let raw_vecs = sea_orm::Database::connect(vecs_url.as_str()).await.unwrap();
    let sample_blob: Vec<u8> = raw_vecs
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT v FROM vecs LIMIT 1",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(
        detect_vector_encoding(&sample_blob),
        Ok(VectorEncoding::F16)
    );
    raw_vecs.close().await.unwrap();
}

#[tokio::test]
async fn migration_parity_guard_refuses_to_clear_on_missing_or_mismatched_ids() {
    use opensecond_core::memory::recall::{VectorEncoding, encode_vector_blob, normalised};
    use sea_orm::{ConnectionTrait, DbBackend, Statement};

    let (dir, db) = database().await;
    let main_path = dir.path().join("opensecond.db");
    let vecs_path = opensecond_db::vecs_path_for(&main_path);
    db.close().await.unwrap();

    let main_url = opensecond_db::DatabaseUrl::from_path(&main_path).unwrap();
    let main_conn = sea_orm::Database::connect(main_url.as_str()).await.unwrap();
    let vecs_db = opensecond_db::VecDatabase::open(&vecs_path).await.unwrap();
    let blob = encode_vector_blob(&normalised(vec![1.0, 2.0, 3.0]), VectorEncoding::Int8);
    let mut expected_ids = HashSet::new();
    let mut partial = Vec::new();
    for id in 1_i64..=10 {
        expected_ids.insert(id);
        main_conn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "INSERT INTO vecs (id, v) VALUES (?, ?)",
                [id.into(), blob.clone().into()],
            ))
            .await
            .unwrap();
        if id <= 9 {
            partial.push((id, blob.clone()));
        }
    }
    vecs_db.insert_missing_blobs(&partial).await.unwrap();

    // Case 1: 9 of 10 ids present -> rejected, all 10 legacy rows untouched.
    assert!(matches!(
        opensecond_db::verify_and_clear_legacy_vecs(&main_conn, &vecs_db, &expected_ids).await,
        Err(opensecond_db::DbError::CopyMismatch {
            table: "vecs",
            expected: 10,
            found: 9,
        })
    ));

    // Case 2: 10 rows in sidecar, but id 10 is missing and id 999 is extra -> still rejected!
    vecs_db
        .insert_missing_blobs(&[(999, blob.clone())])
        .await
        .unwrap();
    assert_eq!(vecs_db.count().await.unwrap(), 10);
    assert!(matches!(
        opensecond_db::verify_and_clear_legacy_vecs(&main_conn, &vecs_db, &expected_ids).await,
        Err(opensecond_db::DbError::CopyMismatch {
            table: "vecs",
            expected: 10,
            found: 9,
        })
    ));

    let still_there: i64 = main_conn
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT count(*) FROM vecs",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(still_there, 10, "main.vecs must stay intact on mismatch");
    vecs_db.close().await.unwrap();
    main_conn.close().await.unwrap();
}

#[tokio::test]
async fn orphan_cleanup_and_task_chunk_dedup_preserve_live_vectors() {
    use opensecond_core::memory::recall::{VectorEncoding, encode_vector_blob, normalised};

    let (_dir, db) = database().await;
    let recall = db.recall();

    // Task summary no-op on whitespace / status-only title updates preserves vector.
    let task_doc = NewDoc {
        source: "task".to_owned(),
        reference: "T-1".to_owned(),
        at: Some(at(1)),
        title: "T-1 Fix parser (todo)".to_owned(),
        text: "Fix edge case in parser".to_owned(),
        place: "task T-1".to_owned(),
    };
    assert!(
        recall
            .index(&IndexBatch {
                docs: vec![task_doc.clone()],
                ..IndexBatch::default()
            })
            .await
            .unwrap()
    );
    let task_id = recall.unembedded(5).await.unwrap()[0].id;
    let vec = normalised(vec![0.8, 0.2, 0.4]);
    recall
        .store_vectors(&[(task_id, vec.clone())])
        .await
        .unwrap();

    let status_only = NewDoc {
        title: "T-1 Fix parser (working)".to_owned(),
        text: "Fix  edge\ncase in parser".to_owned(),
        ..task_doc
    };
    assert!(
        !recall
            .index(&IndexBatch {
                docs: vec![status_only],
                ..IndexBatch::default()
            })
            .await
            .unwrap(),
        "status-only + whitespace-only task summary change should be a no-op"
    );
    assert_eq!(recall.vector_ids().await.unwrap().len(), 1);

    // Task history dedup skips duplicate normalized text on same task, keeps same text on another.
    let line_a = NewDoc {
        source: "task".to_owned(),
        reference: "T-1@1".to_owned(),
        at: Some(at(2)),
        title: "T-1 Fix parser · worker".to_owned(),
        text: "Build passed cleanly".to_owned(),
        place: "task T-1".to_owned(),
    };
    let line_dup = NewDoc {
        reference: "T-1@2".to_owned(),
        text: "  Build   passed\tcleanly ".to_owned(),
        ..line_a.clone()
    };
    let line_other_task = NewDoc {
        reference: "T-2@3".to_owned(),
        title: "T-2 Separate task · worker".to_owned(),
        place: "task T-2".to_owned(),
        ..line_a.clone()
    };
    assert!(
        recall
            .index(&IndexBatch {
                docs: vec![line_a, line_dup, line_other_task],
                ..IndexBatch::default()
            })
            .await
            .unwrap()
    );
    assert_eq!(
        recall.count_of("task").await.unwrap(),
        3,
        "summary + T-1@1 + T-2@3 kept; duplicate T-1@2 skipped"
    );

    // Inject an orphan vector directly into vecs.db and confirm prune_orphaned_vectors cleans it.
    let vecs_db = opensecond_db::VecDatabase::open(recall.vecs_path().unwrap())
        .await
        .unwrap();
    vecs_db
        .upsert_blobs(&[(999_999, encode_vector_blob(&vec, VectorEncoding::Int8))])
        .await
        .unwrap();
    vecs_db.close().await.unwrap();
    assert_eq!(recall.prune_orphaned_vectors().await.unwrap(), 1);
    assert_eq!(recall.vector_ids().await.unwrap(), HashSet::from([task_id]));
}

/// Opt-in benchmark over an isolated clone of a real database.
/// Run with:
/// `OPENSECOND_VEC_BENCH_DB=/path/to/clone/opensecond.db cargo test --release -p opensecond-db --test stores live_clone_vecs_benchmark -- --ignored --nocapture`
#[tokio::test]
#[ignore = "opt-in benchmark against an isolated database clone via OPENSECOND_VEC_BENCH_DB"]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end opt-in benchmark measuring recall, migration, vacuum, load, and query latency"
)]
async fn live_clone_vecs_benchmark() {
    use std::time::Instant;

    use opensecond_core::memory::recall::{
        VectorEncoding, Vectors, closeness, decode_vector_to_f32, encode_vector_blob,
    };

    let Ok(db_path_str) = std::env::var("OPENSECOND_VEC_BENCH_DB") else {
        return;
    };
    let main_path = std::path::PathBuf::from(db_path_str);
    let sidecar_path = opensecond_db::vecs_path_for(&main_path);
    let main_url = opensecond_db::DatabaseUrl::from_path(&main_path).unwrap();

    let size_before = std::fs::metadata(&main_path).unwrap().len();
    let existing = opensecond_db::Database::open_existing(&main_url)
        .await
        .unwrap();
    let t_cold_before = Instant::now();
    let raw_f32 = existing.recall().vectors().await.unwrap();
    let block_before = Vectors::from_pairs(raw_f32.clone());
    let cold_before = t_cold_before.elapsed();
    let row_count = raw_f32.len();
    let dim = raw_f32.first().map_or(0, |(_, v)| v.len());

    // Measure 50 evenly spaced queries: exact f32 vs Int8 vs F16 recall@10.
    let queries = 50_usize.min(row_count);
    let step = (row_count / queries.max(1)).max(1);
    let f16_vecs: Vec<(i64, Vec<f32>)> = raw_f32
        .iter()
        .map(|(id, v)| {
            let b = encode_vector_blob(v, VectorEncoding::F16);
            (*id, decode_vector_to_f32(&b).unwrap())
        })
        .collect();

    let mut before_nearest_hits = 0_usize;
    let mut f16_hits_strict = 0_usize;
    let mut f16_hits_tied = 0_usize;
    let mut gold_tied_sets = Vec::with_capacity(queries);
    let mut query_before_total = std::time::Duration::ZERO;
    for q in 0..queries {
        let (q_id, ref q_vec) = raw_f32[q * step];
        let mut exact: Vec<(i64, f64)> = raw_f32
            .iter()
            .filter(|(id, _)| *id != q_id)
            .map(|(id, v)| (*id, closeness(q_vec, v)))
            .collect();
        exact.sort_by(|a, b| b.1.total_cmp(&a.1));
        let gold_strict: HashSet<i64> = exact.iter().take(10).map(|(id, _)| *id).collect();
        let gold_cutoff = exact.get(9).map_or(f64::NEG_INFINITY, |(_, s)| *s);
        let gold_tied: HashSet<i64> = exact
            .iter()
            .take_while(|(_, s)| *s >= gold_cutoff - 1e-6)
            .map(|(id, _)| *id)
            .collect();

        let t_q = Instant::now();
        let i8_top_all = block_before.nearest(
            q_vec,
            200,
            &opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
        );
        query_before_total += t_q.elapsed();
        let i8_top: HashSet<i64> = i8_top_all
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| *id != q_id)
            .take(10)
            .collect();

        let mut f16_scores: Vec<(i64, f64)> = f16_vecs
            .iter()
            .filter(|(id, _)| *id != q_id)
            .map(|(id, v)| (*id, closeness(q_vec, v)))
            .collect();
        f16_scores.sort_by(|a, b| b.1.total_cmp(&a.1));
        let f16_top: HashSet<i64> = f16_scores.iter().take(10).map(|(id, _)| *id).collect();

        before_nearest_hits += i8_top.iter().filter(|id| gold_tied.contains(id)).count();
        f16_hits_strict += gold_strict.intersection(&f16_top).count();
        f16_hits_tied += f16_top.iter().filter(|id| gold_tied.contains(id)).count();
        gold_tied_sets.push(gold_tied);
    }
    #[expect(clippy::cast_precision_loss, reason = "benchmark summary math")]
    let before_nearest_vs_f32 = (before_nearest_hits as f64) / ((queries * 10).max(1) as f64);
    #[expect(clippy::cast_precision_loss, reason = "benchmark summary math")]
    let f16_recall_strict = (f16_hits_strict as f64) / ((queries * 10).max(1) as f64);
    #[expect(clippy::cast_precision_loss, reason = "benchmark summary math")]
    let f16_recall_tied = (f16_hits_tied as f64) / ((queries * 10).max(1) as f64);
    #[expect(clippy::cast_precision_loss, reason = "benchmark summary math")]
    let q_before_ms = query_before_total.as_secs_f64() * 1000.0 / (queries.max(1) as f64);
    existing.close().await.unwrap();

    // Run real Database::connect auto-migration into sidecar vecs.db.
    let t_migrate = Instant::now();
    let migrated = opensecond_db::Database::connect(&main_url).await.unwrap();
    let migrate_elapsed = t_migrate.elapsed();
    let sidecar_count = migrated.recall().vector_ids().await.unwrap().len();
    assert_eq!(sidecar_count, row_count, "migration row parity mismatch");

    let t_vac = Instant::now();
    migrated.vacuum().await.unwrap();
    let vac_elapsed = t_vac.elapsed();
    migrated.close().await.unwrap();

    // Verify main.vecs is completely empty after migration (schema intact).
    let raw_main = sea_orm::Database::connect(main_url.as_str()).await.unwrap();
    let main_vecs_after: i64 = sea_orm::ConnectionTrait::query_one_raw(
        &raw_main,
        sea_orm::Statement::from_string(sea_orm::DbBackend::Sqlite, "SELECT count(*) FROM vecs"),
    )
    .await
    .unwrap()
    .unwrap()
    .try_get_by_index(0)
    .unwrap();
    assert_eq!(
        main_vecs_after, 0,
        "main.vecs must be empty after migration"
    );
    raw_main.close().await.unwrap();

    // Reopen cleanly and measure cold + warm load and query latency from sidecar vecs.db.
    let after = opensecond_db::Database::open_existing(&main_url)
        .await
        .unwrap();
    let t_cold_after = Instant::now();
    let block_after = after.recall().load_vectors_block().await.unwrap();
    let cold_after = t_cold_after.elapsed();
    assert_eq!(block_after.len(), row_count);
    let t_warm_after = Instant::now();
    let _warm_block = after.recall().load_vectors_block().await.unwrap();
    let warm_after = t_warm_after.elapsed();

    let mut after_nearest_hits = 0_usize;
    let mut query_after_total = std::time::Duration::ZERO;
    for (q, gold_tied) in gold_tied_sets.iter().enumerate() {
        let (q_id, ref q_vec) = raw_f32[q * step];
        let t_q = Instant::now();
        let after_all = block_after.nearest(
            q_vec,
            200,
            &opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
        );
        query_after_total += t_q.elapsed();
        let after_top: HashSet<i64> = after_all
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| *id != q_id)
            .take(10)
            .collect();
        after_nearest_hits += after_top.iter().filter(|id| gold_tied.contains(id)).count();
    }
    #[expect(clippy::cast_precision_loss, reason = "benchmark summary math")]
    let after_nearest_vs_f32 = (after_nearest_hits as f64) / ((queries * 10).max(1) as f64);
    let nearest_delta = before_nearest_vs_f32 - after_nearest_vs_f32;
    #[expect(clippy::cast_precision_loss, reason = "benchmark summary math")]
    let q_after_ms = query_after_total.as_secs_f64() * 1000.0 / (queries.max(1) as f64);
    after.close().await.unwrap();

    let size_after_main = std::fs::metadata(&main_path).unwrap().len();
    let size_after_vecs = std::fs::metadata(&sidecar_path).unwrap().len();
    println!(
        "BENCH row_count={row_count} dim={dim}\n\
         BENCH recall@10 f16_vs_f32_strict={f16_recall_strict:.4} f16_vs_f32_tied={f16_recall_tied:.4} before_nearest_vs_f32={before_nearest_vs_f32:.4} after_nearest_vs_f32={after_nearest_vs_f32:.4} nearest_delta={nearest_delta:+.4} (queries={queries})\n\
         BENCH load_ms before={:.2} after_cold={:.2} after_warm={:.2}\n\
         BENCH nearest_200_avg_ms before={q_before_ms:.2} after={q_after_ms:.2}\n\
         BENCH migrate_s={:.2} vacuum_s={:.2}\n\
         BENCH main_vecs_after={main_vecs_after}\n\
         BENCH size_bytes main_before={size_before} main_after={size_after_main} vecs_after={size_after_vecs} total_after={}",
        cold_before.as_secs_f64() * 1000.0,
        cold_after.as_secs_f64() * 1000.0,
        warm_after.as_secs_f64() * 1000.0,
        migrate_elapsed.as_secs_f64(),
        vac_elapsed.as_secs_f64(),
        size_after_main + size_after_vecs
    );
    assert!(
        f16_recall_strict >= 0.99,
        "f16 strict recall@10 regression >= 1%: {f16_recall_strict:.4}"
    );
    assert!(
        f16_recall_tied >= 0.99,
        "f16 tie-aware recall@10 regression >= 1%: {f16_recall_tied:.4}"
    );
    assert!(
        nearest_delta < 0.01,
        "end-to-end Vectors::nearest recall@10 regression >= 1%: {nearest_delta:+.4}"
    );
}
