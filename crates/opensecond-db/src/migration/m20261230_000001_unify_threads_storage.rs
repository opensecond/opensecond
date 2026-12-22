//! Phase 4 storage unification: make `rooms` and `messages` the single primary record for every
//! conversation, task, and runner session.
//!
//! - Backfills a bounded `rooms` row (`kind = 'bounded'`) for every orphan `issues` row (parent
//!   before child) and every orphan runner session in `threads` (adding `threads.thread_id`).
//! - Merges every `issue_events` row into `messages` with exact timestamps and event metadata
//!   (`event_kind`, `event_who`, `event_answers`, `event_round`, `legacy_event_id`), deduplicating
//!   Phase-1 mirrored checkpoint notes without losing any attachment or block, then drops
//!   `issue_events`.
//! - Narrows `issues` into `thread_work` (1:1 keyed on `room_id`, with monotonic `task_id`
//!   allocation backed by `thread_work_seq`). Title, creation time, and `space_id` live solely
//!   on `rooms`.
//! - Re-keys `plan_steps`, `artifacts`, `links`, `runs`, `approval_requests` (preserving all four
//!   child tables across the table rebuild), `goal_links`, `dependency_links`, `chrome_tasks`, and
//!   `connection_outages` to `rooms(id)` and drops legacy `issues`.
//! - Verifies zero lost rows and zero `PRAGMA foreign_key_check` violations before returning.
//!
//! Re-running `up()` on an already-migrated database is a safe no-op that still heals any newly
//! inserted orphan `threads.thread_id` rows and verifies foreign-key integrity.

use std::collections::{BTreeMap, BTreeSet};

use sea_orm::{DbBackend, Statement, Value};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const MAX_BACKFILL_DEPTH: usize = 64;
const MAX_ROOM_DEPTH: usize = 5;
const CHECKPOINT_DEDUP_WINDOW_MS: i64 = 60_000;

fn sql(text: impl Into<String>) -> Statement {
    Statement::from_string(DbBackend::Sqlite, text.into())
}

fn sqlv(text: impl Into<String>, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Sqlite, text.into(), values)
}

async fn count_of(conn: &SchemaManagerConnection<'_>, query: &str) -> Result<i64, DbErr> {
    let row = conn.query_one_raw(sql(query)).await?;
    Ok(match row {
        Some(row) => row.try_get_by_index::<i64>(0)?,
        None => 0,
    })
}

async fn seq_of(conn: &SchemaManagerConnection<'_>, table: &str) -> Result<Option<i64>, DbErr> {
    let row = conn
        .query_one_raw(sqlv(
            "SELECT seq FROM sqlite_sequence WHERE name = ?",
            vec![table.into()],
        ))
        .await?;
    match row {
        Some(row) => Ok(Some(row.try_get_by_index::<i64>(0)?)),
        None => Ok(None),
    }
}

async fn restore_seq(
    conn: &SchemaManagerConnection<'_>,
    table: &str,
    saved: Option<i64>,
) -> Result<(), DbErr> {
    let Some(saved) = saved else {
        return Ok(());
    };
    let has_seq_table = count_of(
        conn,
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'sqlite_sequence'",
    )
    .await?
        > 0;
    if !has_seq_table {
        return Ok(());
    }
    let current = seq_of(conn, table).await?;
    match current {
        Some(cur) => {
            if saved > cur {
                conn.execute_raw(sqlv(
                    "UPDATE sqlite_sequence SET seq = ? WHERE name = ?",
                    vec![saved.into(), table.into()],
                ))
                .await?;
            }
        }
        None => {
            conn.execute_raw(sqlv(
                "INSERT INTO sqlite_sequence (name, seq) VALUES (?, ?)",
                vec![table.into(), saved.into()],
            ))
            .await?;
        }
    }
    Ok(())
}

async fn check_foreign_keys(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    let violations = conn.query_all_raw(sql("PRAGMA foreign_key_check")).await?;
    if !violations.is_empty() {
        let mut details = Vec::new();
        for row in violations.into_iter().take(10) {
            let table: String = row.try_get_by_index(0).unwrap_or_default();
            let rowid: Option<i64> = row.try_get_by_index(1).ok();
            let parent: String = row.try_get_by_index(2).unwrap_or_default();
            let fkid: i64 = row.try_get_by_index(3).unwrap_or(-1);
            details.push(format!("{table}(rowid={rowid:?}) -> {parent} [fk={fkid}]"));
        }
        return Err(DbErr::Custom(format!(
            "PRAGMA foreign_key_check failed after Phase 4 migration: {}",
            details.join(", ")
        )));
    }
    Ok(())
}

async fn ensure_main_room(conn: &SchemaManagerConnection<'_>) -> Result<i64, DbErr> {
    let existing = conn
        .query_one_raw(sql(
            "SELECT COALESCE((SELECT id FROM rooms WHERE id = 1), (SELECT MIN(id) FROM rooms))",
        ))
        .await?;
    if let Some(row) = existing
        && let Ok(Some(id)) = row.try_get_by_index::<Option<i64>>(0)
    {
        return Ok(id);
    }
    let now = jiff::Timestamp::now().as_millisecond();
    let space_id = count_of(
        conn,
        "SELECT COALESCE((SELECT MIN(id) FROM spaces WHERE kind = 'personal'), 1)",
    )
    .await?;
    conn.execute_raw(sqlv(
        "INSERT INTO rooms (id, name, created_at, space_id, visibility, kind) \
         VALUES (1, 'Main', ?, ?, 'public', 'ongoing')",
        vec![now.into(), space_id.into()],
    ))
    .await?;
    Ok(1)
}

fn room_depth(parent_id: i64, parents: &BTreeMap<i64, Option<i64>>) -> usize {
    let mut depth = 0_usize;
    let mut cur = Some(parent_id);
    let mut seen = BTreeSet::new();
    while let Some(id) = cur {
        if !seen.insert(id) {
            return MAX_ROOM_DEPTH + 1;
        }
        depth += 1;
        if depth > MAX_ROOM_DEPTH {
            return depth;
        }
        cur = parents.get(&id).copied().flatten();
    }
    depth
}

async fn load_room_meta(
    conn: &SchemaManagerConnection<'_>,
) -> Result<
    (
        BTreeMap<i64, Option<i64>>,
        BTreeMap<i64, (i64, String)>,
        BTreeSet<i64>,
    ),
    DbErr,
> {
    let mut parents = BTreeMap::new();
    let mut space_vis = BTreeMap::new();
    for row in conn
        .query_all_raw(sql("SELECT id, parent, space_id, visibility FROM rooms"))
        .await?
    {
        let id: i64 = row.try_get_by_index(0)?;
        let parent: Option<i64> = row.try_get_by_index(1)?;
        let space_id: i64 = row.try_get_by_index(2)?;
        let visibility: String = row.try_get_by_index(3)?;
        parents.insert(id, parent);
        space_vis.insert(id, (space_id, visibility));
    }
    let mut family = BTreeSet::new();
    if count_of(
        conn,
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'family_rooms'",
    )
    .await?
        > 0
    {
        for row in conn
            .query_all_raw(sql("SELECT room_id FROM family_rooms"))
            .await?
        {
            family.insert(row.try_get_by_index::<i64>(0)?);
        }
    }
    Ok((parents, space_vis, family))
}

#[expect(
    clippy::too_many_lines,
    reason = "topological room backfill preserving parent/project/space/visibility rules"
)]
async fn backfill_orphan_issue_rooms(
    manager: &SchemaManager<'_>,
    main_id: i64,
) -> Result<(), DbErr> {
    let conn = manager.get_connection();
    let personal_space = count_of(
        conn,
        "SELECT COALESCE((SELECT MIN(id) FROM spaces WHERE kind = 'personal'), 1)",
    )
    .await?;

    // Normalize existing task-linked rooms: kind = 'bounded', space_id synced, earliest created_at,
    // non-blank name.
    conn.execute_raw(sql(
        "UPDATE rooms SET kind = 'bounded' WHERE task IS NOT NULL AND kind != 'bounded'",
    ))
    .await?;
    conn.execute_raw(sql(
        "UPDATE rooms SET space_id = (SELECT i.space_id FROM issues i WHERE i.id = rooms.task) \
         WHERE task IS NOT NULL AND EXISTS ( \
             SELECT 1 FROM issues i JOIN spaces s ON s.id = i.space_id \
             WHERE i.id = rooms.task AND i.space_id IS NOT NULL \
         )",
    ))
    .await?;
    conn.execute_raw(sql(
        "UPDATE rooms SET created_at = (SELECT i.created FROM issues i WHERE i.id = rooms.task) \
         WHERE task IS NOT NULL AND EXISTS ( \
             SELECT 1 FROM issues i WHERE i.id = rooms.task \
         )",
    ))
    .await?;
    conn.execute_raw(sql(
        "UPDATE rooms SET name = COALESCE(NULLIF(TRIM((SELECT i.title FROM issues i WHERE i.id = rooms.task)), ''), 'Thread') \
         WHERE task IS NOT NULL AND TRIM(name) = ''",
    ))
    .await?;

    let (mut room_parents, mut room_space_vis, family_rooms) = load_room_meta(conn).await?;
    let mut task_to_room: BTreeMap<i64, i64> = BTreeMap::new();
    for row in conn
        .query_all_raw(sql("SELECT id, task FROM rooms WHERE task IS NOT NULL"))
        .await?
    {
        let rid: i64 = row.try_get_by_index(0)?;
        let tid: i64 = row.try_get_by_index(1)?;
        task_to_room.insert(tid, rid);
    }

    let mut agent_rooms = BTreeSet::new();
    if manager.has_table("configured_agents").await? {
        for row in conn
            .query_all_raw(sql("SELECT room_id FROM configured_agents"))
            .await?
        {
            agent_rooms.insert(row.try_get_by_index::<i64>(0)?);
        }
    }

    let mut project_rooms: BTreeMap<i64, i64> = BTreeMap::new();
    for row in conn
        .query_all_raw(sql(
            "SELECT id, project_id FROM rooms \
             WHERE task IS NULL AND kind = 'ongoing' AND archived_at IS NULL AND project_id IS NOT NULL \
             ORDER BY id ASC",
        ))
        .await?
    {
        let rid: i64 = row.try_get_by_index(0)?;
        let pid: i64 = row.try_get_by_index(1)?;
        if rid != main_id && !agent_rooms.contains(&rid) && !family_rooms.contains(&rid) {
            project_rooms.entry(pid).or_insert(rid);
        }
    }

    let mut valid_spaces = BTreeSet::new();
    for row in conn.query_all_raw(sql("SELECT id FROM spaces")).await? {
        valid_spaces.insert(row.try_get_by_index::<i64>(0)?);
    }

    let all_issue_ids: BTreeSet<i64> = conn
        .query_all_raw(sql("SELECT id FROM issues"))
        .await?
        .into_iter()
        .map(|row| row.try_get_by_index::<i64>(0))
        .collect::<Result<BTreeSet<_>, _>>()?;

    let mut orphans = Vec::new();
    for row in conn
        .query_all_raw(sql(
            "SELECT i.id, i.title, i.created, i.pid, i.parent, i.room, i.space_id \
             FROM issues i \
             WHERE NOT EXISTS (SELECT 1 FROM rooms r WHERE r.task = i.id) \
             ORDER BY i.id ASC",
        ))
        .await?
    {
        orphans.push((
            row.try_get_by_index::<i64>(0)?,
            row.try_get_by_index::<String>(1)?,
            row.try_get_by_index::<i64>(2)?,
            row.try_get_by_index::<Option<i64>>(3)?,
            row.try_get_by_index::<Option<i64>>(4)?,
            row.try_get_by_index::<Option<i64>>(5)?,
            row.try_get_by_index::<Option<i64>>(6)?,
        ));
    }

    // Topological waves so parents get their bounded room before subtasks.
    for wave in 0..=MAX_BACKFILL_DEPTH {
        let force = wave == MAX_BACKFILL_DEPTH;
        let mut remaining = Vec::new();
        let mut progressed = false;
        for item in orphans {
            let (id, title, created, pid, parent, made_in, space_id) = item;
            let parent_ready = force
                || match parent {
                    None => true,
                    Some(p) => task_to_room.contains_key(&p) || !all_issue_ids.contains(&p),
                };
            if !parent_ready {
                remaining.push((id, title, created, pid, parent, made_in, space_id));
                continue;
            }
            let mut chosen_parent = main_id;
            if let Some(p) = parent
                && let Some(&prid) = task_to_room.get(&p)
                && !family_rooms.contains(&prid)
                && room_depth(prid, &room_parents) < MAX_ROOM_DEPTH
            {
                chosen_parent = prid;
            } else if let Some(m) = made_in
                && room_space_vis.contains_key(&m)
                && !family_rooms.contains(&m)
                && room_depth(m, &room_parents) < MAX_ROOM_DEPTH
            {
                chosen_parent = m;
            } else if let Some(p) = pid
                && let Some(&prid) = project_rooms.get(&p)
            {
                chosen_parent = prid;
            }

            let (parent_space, parent_vis) = room_space_vis
                .get(&chosen_parent)
                .cloned()
                .unwrap_or((personal_space, "public".to_owned()));
            let resolved_space = space_id
                .filter(|s| valid_spaces.contains(s))
                .unwrap_or(parent_space);
            let name = {
                let trimmed = title.trim();
                if trimmed.is_empty() {
                    "Thread".to_owned()
                } else {
                    trimmed.to_owned()
                }
            };

            let inserted = conn
                .query_one_raw(sqlv(
                    "INSERT INTO rooms (name, created_at, project_id, parent, task, anchor, space_id, visibility, kind) \
                     VALUES (?, ?, ?, ?, ?, NULL, ?, ?, 'bounded') RETURNING id",
                    vec![
                        name.into(),
                        created.into(),
                        pid.into(),
                        chosen_parent.into(),
                        id.into(),
                        resolved_space.into(),
                        parent_vis.clone().into(),
                    ],
                ))
                .await?
                .ok_or_else(|| DbErr::Custom(format!("failed to insert room for issue {id}")))?;
            let new_room_id: i64 = inserted.try_get_by_index(0)?;
            task_to_room.insert(id, new_room_id);
            room_parents.insert(new_room_id, Some(chosen_parent));
            room_space_vis.insert(new_room_id, (resolved_space, parent_vis));
            progressed = true;
        }
        orphans = remaining;
        if orphans.is_empty() || !progressed {
            break;
        }
    }

    let still_missing = count_of(
        conn,
        "SELECT COUNT(*) FROM issues i WHERE NOT EXISTS (SELECT 1 FROM rooms r WHERE r.task = i.id)",
    )
    .await?;
    if still_missing != 0 {
        return Err(DbErr::Custom(format!(
            "backfill left {still_missing} orphan issues without a Thread room"
        )));
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "links runner sessions to existing rooms and backfills bounded rooms for orphans"
)]
async fn ensure_thread_links_and_backfill_sessions(
    manager: &SchemaManager<'_>,
    has_issues: bool,
    main_id: i64,
) -> Result<(), DbErr> {
    let conn = manager.get_connection();
    if !manager.has_column("threads", "thread_id").await? {
        conn.execute_raw(sql(
            "ALTER TABLE threads ADD COLUMN thread_id INTEGER NULL REFERENCES rooms (id) ON DELETE SET NULL",
        ))
        .await?;
    }
    conn.execute_raw(sql(
        "CREATE INDEX IF NOT EXISTS idx_threads_thread_id ON threads (thread_id)",
    ))
    .await?;

    // Link threads via existing task links (preferring matching machine).
    let link_issue_col = if has_issues { "l.issue" } else { "l.thread_id" };
    if has_issues {
        conn.execute_raw(sql("UPDATE threads SET thread_id = ( \
                 SELECT r.id FROM links l JOIN rooms r ON r.task = l.issue \
                 WHERE l.kind = 'thread' AND l.ref = threads.id \
                 ORDER BY CASE WHEN l.machine = threads.machine THEN 0 ELSE 1 END, r.id ASC \
                 LIMIT 1 \
             ) WHERE thread_id IS NULL AND EXISTS ( \
                 SELECT 1 FROM links l JOIN rooms r ON r.task = l.issue \
                 WHERE l.kind = 'thread' AND l.ref = threads.id \
             )"))
            .await?;
        conn.execute_raw(sql("UPDATE threads SET thread_id = ( \
                 SELECT r.id FROM issues i JOIN rooms r ON r.task = i.id \
                 WHERE i.made_for_session = threads.id \
                 ORDER BY r.id ASC LIMIT 1 \
             ) WHERE thread_id IS NULL AND EXISTS ( \
                 SELECT 1 FROM issues i JOIN rooms r ON r.task = i.id \
                 WHERE i.made_for_session = threads.id \
             )"))
            .await?;
        conn.execute_raw(sql("UPDATE threads SET thread_id = ( \
                 SELECT r.id FROM runs ru JOIN rooms r ON r.task = ru.task \
                 WHERE ru.thread = threads.id AND ru.task IS NOT NULL \
                 ORDER BY CASE WHEN ru.machine = threads.machine THEN 0 ELSE 1 END, ru.id DESC \
                 LIMIT 1 \
             ) WHERE thread_id IS NULL AND EXISTS ( \
                 SELECT 1 FROM runs ru JOIN rooms r ON r.task = ru.task \
                 WHERE ru.thread = threads.id AND ru.task IS NOT NULL \
             )"))
            .await?;
    } else {
        conn.execute_raw(sql(format!(
            "UPDATE threads SET thread_id = ( \
                 SELECT {link_issue_col} FROM links l \
                 WHERE l.kind = 'thread' AND l.ref = threads.id \
                 ORDER BY CASE WHEN l.machine = threads.machine THEN 0 ELSE 1 END, l.thread_id ASC \
                 LIMIT 1 \
             ) WHERE thread_id IS NULL AND EXISTS ( \
                 SELECT 1 FROM links l WHERE l.kind = 'thread' AND l.ref = threads.id \
             )"
        )))
        .await?;
        conn.execute_raw(sql("UPDATE threads SET thread_id = ( \
                 SELECT tw.room_id FROM thread_work tw \
                 WHERE tw.made_for_session = threads.id \
                 ORDER BY tw.room_id ASC LIMIT 1 \
             ) WHERE thread_id IS NULL AND EXISTS ( \
                 SELECT 1 FROM thread_work tw WHERE tw.made_for_session = threads.id \
             )"))
            .await?;
        conn.execute_raw(sql("UPDATE threads SET thread_id = ( \
                 SELECT ru.thread_id FROM runs ru \
                 WHERE ru.thread = threads.id AND ru.thread_id IS NOT NULL \
                 ORDER BY CASE WHEN ru.machine = threads.machine THEN 0 ELSE 1 END, ru.id DESC \
                 LIMIT 1 \
             ) WHERE thread_id IS NULL AND EXISTS ( \
                 SELECT 1 FROM runs ru WHERE ru.thread = threads.id AND ru.thread_id IS NOT NULL \
             )"))
            .await?;
    }

    let main_space = count_of(
        conn,
        &format!(
            "SELECT COALESCE((SELECT space_id FROM rooms WHERE id = {main_id}), \
             (SELECT MIN(id) FROM spaces WHERE kind = 'personal'), 1)"
        ),
    )
    .await?;

    // Top-level orphan runner sessions get their own bounded room under Main.
    let top_orphans = conn
        .query_all_raw(sql(
            "SELECT machine, id, title, since, updated_at FROM threads \
             WHERE thread_id IS NULL AND (parent IS NULL OR parent = '') \
             ORDER BY COALESCE(since, updated_at) ASC, machine ASC, id ASC",
        ))
        .await?;
    for row in top_orphans {
        let machine: String = row.try_get_by_index(0)?;
        let id: String = row.try_get_by_index(1)?;
        let title: String = row.try_get_by_index(2)?;
        let since: Option<i64> = row.try_get_by_index(3)?;
        let updated_at: i64 = row.try_get_by_index(4)?;
        let name = {
            let trimmed = title.trim();
            if trimmed.is_empty() {
                id.clone()
            } else {
                trimmed.to_owned()
            }
        };
        let created_at = since.unwrap_or(updated_at);
        let inserted = conn
            .query_one_raw(sqlv(
                "INSERT INTO rooms (name, created_at, project_id, parent, task, anchor, space_id, visibility, kind) \
                 VALUES (?, ?, NULL, ?, NULL, NULL, ?, 'public', 'bounded') RETURNING id",
                vec![
                    name.into(),
                    created_at.into(),
                    main_id.into(),
                    main_space.into(),
                ],
            ))
            .await?
            .ok_or_else(|| DbErr::Custom(format!("failed to create room for thread {id}")))?;
        let room_id: i64 = inserted.try_get_by_index(0)?;
        conn.execute_raw(sqlv(
            "UPDATE threads SET thread_id = ? WHERE machine = ? AND id = ?",
            vec![room_id.into(), machine.into(), id.into()],
        ))
        .await?;
    }

    // Child/sub-sessions inherit their parent session's thread_id.
    for _ in 0..16 {
        let updated = conn
            .execute_raw(sql("UPDATE threads SET thread_id = ( \
                     SELECT p.thread_id FROM threads p \
                     WHERE p.id = threads.parent AND p.thread_id IS NOT NULL \
                     ORDER BY CASE WHEN p.machine = threads.machine THEN 0 ELSE 1 END \
                     LIMIT 1 \
                 ) WHERE thread_id IS NULL AND parent IS NOT NULL AND parent != '' \
                   AND EXISTS ( \
                     SELECT 1 FROM threads p \
                     WHERE p.id = threads.parent AND p.thread_id IS NOT NULL \
                 )"))
            .await?
            .rows_affected();
        if updated == 0 {
            break;
        }
    }

    // Any remaining orphan sub-session (missing parent row) gets a bounded room under Main.
    let sub_orphans = conn
        .query_all_raw(sql(
            "SELECT machine, id, title, since, updated_at FROM threads \
             WHERE thread_id IS NULL \
             ORDER BY COALESCE(since, updated_at) ASC, machine ASC, id ASC",
        ))
        .await?;
    for row in sub_orphans {
        let machine: String = row.try_get_by_index(0)?;
        let id: String = row.try_get_by_index(1)?;
        let title: String = row.try_get_by_index(2)?;
        let since: Option<i64> = row.try_get_by_index(3)?;
        let updated_at: i64 = row.try_get_by_index(4)?;
        let name = {
            let trimmed = title.trim();
            if trimmed.is_empty() {
                id.clone()
            } else {
                trimmed.to_owned()
            }
        };
        let created_at = since.unwrap_or(updated_at);
        let inserted = conn
            .query_one_raw(sqlv(
                "INSERT INTO rooms (name, created_at, project_id, parent, task, anchor, space_id, visibility, kind) \
                 VALUES (?, ?, NULL, ?, NULL, NULL, ?, 'public', 'bounded') RETURNING id",
                vec![
                    name.into(),
                    created_at.into(),
                    main_id.into(),
                    main_space.into(),
                ],
            ))
            .await?
            .ok_or_else(|| DbErr::Custom(format!("failed to create room for sub-thread {id}")))?;
        let room_id: i64 = inserted.try_get_by_index(0)?;
        conn.execute_raw(sqlv(
            "UPDATE threads SET thread_id = ? WHERE machine = ? AND id = ?",
            vec![room_id.into(), machine.into(), id.into()],
        ))
        .await?;
    }

    let missing_threads =
        count_of(conn, "SELECT COUNT(*) FROM threads WHERE thread_id IS NULL").await?;
    if missing_threads != 0 {
        return Err(DbErr::Custom(format!(
            "backfill left {missing_threads} orphan threads without thread_id"
        )));
    }
    Ok(())
}

fn is_legacy_bookkeeping(text: &str) -> bool {
    text == "Created"
        || text == "Created by the assistant"
        || text.starts_with("Filed as a finding")
        || text == "All its subtasks are done"
        || text.starts_with("Status:")
        || text.starts_with("Plan ")
        || text.starts_with("Step ")
}

async fn ensure_message_event_columns(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    let conn = manager.get_connection();
    for (col, ddl) in [
        (
            "event_kind",
            "ALTER TABLE messages ADD COLUMN event_kind TEXT NULL",
        ),
        (
            "event_who",
            "ALTER TABLE messages ADD COLUMN event_who TEXT NULL",
        ),
        (
            "event_answers",
            "ALTER TABLE messages ADD COLUMN event_answers INTEGER NULL",
        ),
        (
            "event_round",
            "ALTER TABLE messages ADD COLUMN event_round INTEGER NULL",
        ),
        (
            "legacy_event_id",
            "ALTER TABLE messages ADD COLUMN legacy_event_id INTEGER NULL",
        ),
    ] {
        if !manager.has_column("messages", col).await? {
            conn.execute_raw(sql(ddl)).await?;
        }
    }
    for idx in [
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_legacy_event_id \
         ON messages (legacy_event_id) WHERE legacy_event_id IS NOT NULL",
        "CREATE INDEX IF NOT EXISTS idx_messages_room_event \
         ON messages (room_id, event_who, id) WHERE event_who IS NOT NULL",
        "CREATE INDEX IF NOT EXISTS idx_messages_event_answers \
         ON messages (room_id, event_answers) WHERE event_answers IS NOT NULL",
    ] {
        conn.execute_raw(sql(idx)).await?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "merges issue_events into messages with exact timestamps, dedup, and answer remapping"
)]
async fn merge_issue_events_into_messages(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    ensure_message_event_columns(manager).await?;
    if !manager.has_table("issue_events").await? {
        return Ok(());
    }
    let conn = manager.get_connection();
    let expected_events = count_of(conn, "SELECT COUNT(*) FROM issue_events").await?;
    let events = conn
        .query_all_raw(sql(
            "SELECT ie.id, ie.issue, ie.at, ie.who, ie.text, ie.answers, ie.kind, ie.round, r.id \
             FROM issue_events ie JOIN rooms r ON r.task = ie.issue \
             ORDER BY ie.at ASC, ie.id ASC",
        ))
        .await?;
    if TryFrom::try_from(events.len()).unwrap_or(i64::MAX) != expected_events {
        return Err(DbErr::Custom(format!(
            "issue_events join count mismatch: expected {expected_events}, got {}",
            events.len()
        )));
    }

    for row in events {
        let ie_id: i64 = row.try_get_by_index(0)?;
        let _ie_issue: i64 = row.try_get_by_index(1)?;
        let ie_at: i64 = row.try_get_by_index(2)?;
        let ie_who: String = row.try_get_by_index(3)?;
        let ie_text: String = row.try_get_by_index(4)?;
        let _ie_answers: Option<i64> = row.try_get_by_index(5)?;
        let ie_kind: Option<String> = row.try_get_by_index(6)?;
        let ie_round: Option<i64> = row.try_get_by_index(7)?;
        let room_id: i64 = row.try_get_by_index(8)?;

        let already = conn
            .query_one_raw(sqlv(
                "SELECT id FROM messages WHERE legacy_event_id = ?",
                vec![ie_id.into()],
            ))
            .await?;
        if already.is_some() {
            continue;
        }

        // Phase-1 exact-text deduplication for checkpoints (and pre-kinds non-empty notes).
        let trimmed = ie_text.trim();
        let allow_dedup = matches!(ie_kind.as_deref(), Some("checkpoint"))
            || (ie_kind.is_none() && !trimmed.is_empty());
        let expected_author = if ie_who == "person" {
            "user"
        } else {
            "assistant"
        };
        if allow_dedup {
            let existing = conn
                .query_one_raw(sqlv(
                    "SELECT id FROM messages \
                     WHERE room_id = ? AND legacy_event_id IS NULL \
                       AND author = ? \
                       AND TRIM(text) = ? \
                       AND ABS(created_at - ?) <= ? \
                     ORDER BY ABS(created_at - ?) ASC, id ASC \
                     LIMIT 1",
                    vec![
                        room_id.into(),
                        expected_author.into(),
                        trimmed.to_owned().into(),
                        ie_at.into(),
                        CHECKPOINT_DEDUP_WINDOW_MS.into(),
                        ie_at.into(),
                    ],
                ))
                .await?;
            if let Some(found) = existing {
                let msg_id: i64 = found.try_get_by_index(0)?;
                conn.execute_raw(sqlv(
                    "UPDATE messages \
                     SET event_kind = ?, event_who = ?, event_round = ?, legacy_event_id = ? \
                     WHERE id = ?",
                    vec![
                        ie_kind.clone().into(),
                        ie_who.clone().into(),
                        ie_round.into(),
                        ie_id.into(),
                        msg_id.into(),
                    ],
                ))
                .await?;
                continue;
            }
        }

        let author = if ie_kind.as_deref() == Some("trace") {
            "event"
        } else if ie_who == "person" {
            "user"
        } else if matches!(ie_kind.as_deref(), Some("checkpoint" | "message" | "ask")) {
            "assistant"
        } else if is_legacy_bookkeeping(&ie_text) {
            "event"
        } else {
            "assistant"
        };

        conn.execute_raw(sqlv(
            "INSERT INTO messages \
             (room_id, author, text, created_at, reply_to_id, turn, event_kind, event_who, event_answers, event_round, legacy_event_id) \
             VALUES (?, ?, ?, ?, NULL, NULL, ?, ?, NULL, ?, ?)",
            vec![
                room_id.into(),
                author.into(),
                ie_text.into(),
                ie_at.into(),
                ie_kind.into(),
                ie_who.into(),
                ie_round.into(),
                ie_id.into(),
            ],
        ))
        .await?;
    }

    // Remap event_answers to migrated messages.id values.
    conn.execute_raw(sql("UPDATE messages SET event_answers = ( \
             SELECT COALESCE( \
                 (SELECT m2.id FROM messages m2 WHERE m2.legacy_event_id = ie.answers), \
                 ie.answers \
             ) \
             FROM issue_events ie WHERE ie.id = messages.legacy_event_id \
         ) WHERE legacy_event_id IN (SELECT id FROM issue_events WHERE answers IS NOT NULL)"))
        .await?;

    let missing = count_of(
        conn,
        "SELECT COUNT(*) FROM issue_events ie \
         WHERE NOT EXISTS (SELECT 1 FROM messages m WHERE m.legacy_event_id = ie.id)",
    )
    .await?;
    if missing != 0 {
        return Err(DbErr::Custom(format!(
            "issue_events merge missed {missing} rows"
        )));
    }

    conn.execute_raw(sql("DROP TABLE issue_events")).await?;
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "creates thread_work and thread_work_seq and migrates every issue row 1:1"
)]
async fn create_and_populate_thread_work(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    let conn = manager.get_connection();
    let expected_issues = count_of(conn, "SELECT COUNT(*) FROM issues").await?;

    conn.execute_raw(sql("CREATE TABLE IF NOT EXISTS thread_work_seq ( \
             id           INTEGER PRIMARY KEY CHECK (id = 1), \
             next_task_id INTEGER NOT NULL \
         )"))
        .await?;
    let next_id = count_of(
        conn,
        "SELECT MAX( \
             COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'issues'), 0), \
             COALESCE((SELECT MAX(id) FROM issues), 0) \
         ) + 1",
    )
    .await?;
    conn.execute_raw(sqlv(
        "INSERT OR IGNORE INTO thread_work_seq (id, next_task_id) VALUES (1, ?)",
        vec![Ord::max(next_id, 1).into()],
    ))
    .await?;

    conn.execute_raw(sql("CREATE TABLE IF NOT EXISTS thread_work ( \
             room_id             INTEGER PRIMARY KEY REFERENCES rooms (id) ON DELETE CASCADE, \
             task_id             INTEGER NOT NULL UNIQUE, \
             body                TEXT, \
             owner               TEXT    NOT NULL, \
             status              TEXT    NOT NULL, \
             goal                INTEGER, \
             project             TEXT, \
             pid                 INTEGER, \
             hard                INTEGER NOT NULL DEFAULT 0, \
             size                TEXT, \
             priority            INTEGER NOT NULL DEFAULT 3, \
             due                 TEXT, \
             today               INTEGER NOT NULL DEFAULT 0, \
             parked_until        TEXT, \
             decide_by           TEXT, \
             decision            TEXT, \
             last_ask            INTEGER, \
             action              TEXT, \
             updated             INTEGER NOT NULL, \
             done_at             INTEGER, \
             last_note           TEXT, \
             parent_thread_id    INTEGER REFERENCES rooms (id) ON DELETE SET NULL, \
             progress            INTEGER, \
             total               INTEGER, \
             count_unit          TEXT, \
             tracked             INTEGER NOT NULL DEFAULT 0, \
             eta                 TEXT, \
             ultra               INTEGER NOT NULL DEFAULT 0, \
             ultra_parallel      INTEGER, \
             ultra_budget        INTEGER, \
             model               TEXT, \
             area                INTEGER, \
             kind                TEXT, \
             landed              TEXT, \
             fixed_by_thread_id  INTEGER REFERENCES rooms (id) ON DELETE SET NULL, \
             runner              TEXT, \
             next                TEXT, \
             unit                TEXT, \
             session             TEXT, \
             requested           TEXT, \
             origin_room         INTEGER REFERENCES rooms (id) ON DELETE SET NULL, \
             ultra_run           TEXT, \
             turn_file           TEXT, \
             requested_by        TEXT, \
             verified_requester  TEXT, \
             plan_updated        INTEGER, \
             plan_last_step      INTEGER, \
             unplanned_turn      INTEGER, \
             made_for_session    TEXT \
         )"))
        .await?;

    conn.execute_raw(sql(
        "INSERT OR IGNORE INTO thread_work ( \
             room_id, task_id, body, owner, status, goal, project, pid, hard, size, priority, \
             due, today, parked_until, decide_by, decision, last_ask, action, updated, done_at, \
             last_note, parent_thread_id, progress, total, count_unit, tracked, eta, ultra, \
             ultra_parallel, ultra_budget, model, area, kind, landed, fixed_by_thread_id, \
             runner, next, unit, session, requested, origin_room, ultra_run, turn_file, \
             requested_by, verified_requester, plan_updated, plan_last_step, unplanned_turn, \
             made_for_session \
         ) \
         SELECT \
             r.id, i.id, i.body, i.owner, i.status, i.goal, i.project, i.pid, i.hard, i.size, i.priority, \
             i.due, i.today, i.parked_until, i.decide_by, i.decision, \
             CASE WHEN i.last_ask IS NOT NULL \
                  THEN COALESCE((SELECT m.id FROM messages m WHERE m.legacy_event_id = i.last_ask), i.last_ask) \
                  ELSE NULL END, \
             i.action, i.updated, i.done_at, i.last_note, \
             (SELECT pr.id FROM rooms pr WHERE pr.task = i.parent), \
             i.progress, i.total, i.count_unit, i.tracked, i.eta, i.ultra, \
             i.ultra_parallel, i.ultra_budget, i.model, i.area, i.kind, i.landed, \
             (SELECT fr.id FROM rooms fr WHERE fr.task = i.fixed_by), \
             i.runner, i.next, i.unit, i.session, i.requested, \
             CASE WHEN i.room IS NOT NULL AND EXISTS (SELECT 1 FROM rooms orr WHERE orr.id = i.room) \
                  THEN i.room ELSE NULL END, \
             i.ultra_run, i.turn_file, i.requested_by, i.verified_requester, \
             i.plan_updated, i.plan_last_step, i.unplanned_turn, i.made_for_session \
         FROM issues i JOIN rooms r ON r.task = i.id",
    ))
    .await?;

    for idx in [
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_thread_work_task_id ON thread_work (task_id)",
        "CREATE INDEX IF NOT EXISTS idx_thread_work_parent ON thread_work (parent_thread_id)",
        "CREATE INDEX IF NOT EXISTS idx_thread_work_status ON thread_work (status)",
        "CREATE INDEX IF NOT EXISTS idx_thread_work_pid ON thread_work (pid)",
        "CREATE INDEX IF NOT EXISTS idx_thread_work_area ON thread_work (area)",
        "CREATE INDEX IF NOT EXISTS idx_thread_work_origin_room ON thread_work (origin_room)",
    ] {
        conn.execute_raw(sql(idx)).await?;
    }

    let got = count_of(conn, "SELECT COUNT(*) FROM thread_work").await?;
    if got != expected_issues {
        return Err(DbErr::Custom(format!(
            "thread_work row count mismatch: expected {expected_issues}, got {got}"
        )));
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "sequentially rebuilds every child table referencing issues so all FKs target rooms(id)"
)]
async fn rebuild_child_tables_up(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    let conn = manager.get_connection();

    // 1. plan_steps
    let plan_count = count_of(conn, "SELECT COUNT(*) FROM plan_steps").await?;
    let plan_seq = seq_of(conn, "plan_steps").await?;
    conn.execute_raw(sql("DROP TABLE IF EXISTS plan_steps_new"))
        .await?;
    conn.execute_raw(sql("CREATE TABLE plan_steps_new ( \
             id              INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, \
             thread_id       INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
             issue           INTEGER NOT NULL, \
             step            INTEGER NOT NULL, \
             parent          INTEGER, \
             position        INTEGER NOT NULL, \
             title           TEXT    NOT NULL, \
             state           TEXT    NOT NULL, \
             note            TEXT, \
             link            TEXT, \
             started         INTEGER, \
             finished        INTEGER, \
             created         INTEGER NOT NULL, \
             updated         INTEGER NOT NULL, \
             blocked_reason  TEXT, \
             pre_block_state TEXT, \
             pre_block_note  TEXT \
         )"))
        .await?;
    conn.execute_raw(sql(
        "INSERT INTO plan_steps_new ( \
             id, thread_id, issue, step, parent, position, title, state, note, link, \
             started, finished, created, updated, blocked_reason, pre_block_state, pre_block_note \
         ) \
         SELECT \
             p.id, r.id, p.issue, p.step, p.parent, p.position, p.title, p.state, p.note, p.link, \
             p.started, p.finished, p.created, p.updated, p.blocked_reason, p.pre_block_state, p.pre_block_note \
         FROM plan_steps p JOIN rooms r ON r.task = p.issue",
    ))
    .await?;
    if count_of(conn, "SELECT COUNT(*) FROM plan_steps_new").await? != plan_count {
        return Err(DbErr::Custom("plan_steps rebuild lost rows".to_owned()));
    }
    conn.execute_raw(sql("DROP TABLE plan_steps")).await?;
    conn.execute_raw(sql("ALTER TABLE plan_steps_new RENAME TO plan_steps"))
        .await?;
    restore_seq(conn, "plan_steps", plan_seq).await?;
    for idx in [
        "CREATE UNIQUE INDEX IF NOT EXISTS plan_steps_thread_step ON plan_steps (thread_id, step)",
        "CREATE INDEX IF NOT EXISTS plan_steps_thread_position ON plan_steps (thread_id, position)",
        "CREATE INDEX IF NOT EXISTS plan_steps_issue ON plan_steps (issue, step)",
    ] {
        conn.execute_raw(sql(idx)).await?;
    }

    // 2. artifacts
    let art_count = count_of(conn, "SELECT COUNT(*) FROM artifacts").await?;
    let art_seq = seq_of(conn, "artifacts").await?;
    conn.execute_raw(sql("DROP TABLE IF EXISTS artifacts_new"))
        .await?;
    conn.execute_raw(sql("CREATE TABLE artifacts_new ( \
             id          INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, \
             thread_id   INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
             issue       INTEGER NOT NULL, \
             ref         TEXT    NOT NULL, \
             kind        TEXT    NOT NULL, \
             caption     TEXT, \
             at          INTEGER NOT NULL, \
             data        TEXT, \
             round       INTEGER, \
             round_label TEXT, \
             position    INTEGER NOT NULL DEFAULT 0 \
         )"))
        .await?;
    conn.execute_raw(sql(
        "INSERT INTO artifacts_new ( \
             id, thread_id, issue, ref, kind, caption, at, data, round, round_label, position \
         ) \
         SELECT \
             a.id, r.id, a.issue, a.ref, a.kind, a.caption, a.at, a.data, a.round, a.round_label, a.position \
         FROM artifacts a JOIN rooms r ON r.task = a.issue",
    ))
    .await?;
    if count_of(conn, "SELECT COUNT(*) FROM artifacts_new").await? != art_count {
        return Err(DbErr::Custom("artifacts rebuild lost rows".to_owned()));
    }
    conn.execute_raw(sql("DROP TABLE artifacts")).await?;
    conn.execute_raw(sql("ALTER TABLE artifacts_new RENAME TO artifacts"))
        .await?;
    restore_seq(conn, "artifacts", art_seq).await?;
    for idx in [
        "CREATE UNIQUE INDEX IF NOT EXISTS artifacts_thread_ref ON artifacts (thread_id, ref)",
        "CREATE INDEX IF NOT EXISTS artifacts_issue_ref ON artifacts (issue, ref)",
    ] {
        conn.execute_raw(sql(idx)).await?;
    }

    // 3. links
    let link_count = count_of(conn, "SELECT COUNT(*) FROM links").await?;
    conn.execute_raw(sql("DROP TABLE IF EXISTS links_new"))
        .await?;
    conn.execute_raw(sql("CREATE TABLE links_new ( \
             thread_id INTEGER NOT NULL REFERENCES rooms (id) ON DELETE CASCADE, \
             issue     INTEGER, \
             kind      TEXT    NOT NULL, \
             ref       TEXT    NOT NULL, \
             machine   TEXT, \
             PRIMARY KEY (thread_id, kind, ref) \
         )"))
        .await?;
    conn.execute_raw(sql(
        "INSERT INTO links_new (thread_id, issue, kind, ref, machine) \
         SELECT r.id, l.issue, l.kind, l.ref, l.machine \
         FROM links l JOIN rooms r ON r.task = l.issue",
    ))
    .await?;
    if count_of(conn, "SELECT COUNT(*) FROM links_new").await? != link_count {
        return Err(DbErr::Custom("links rebuild lost rows".to_owned()));
    }
    conn.execute_raw(sql("DROP TABLE links")).await?;
    conn.execute_raw(sql("ALTER TABLE links_new RENAME TO links"))
        .await?;
    for idx in [
        "CREATE INDEX IF NOT EXISTS links_ref ON links (kind, ref)",
        "CREATE INDEX IF NOT EXISTS links_issue ON links (issue)",
    ] {
        conn.execute_raw(sql(idx)).await?;
    }

    // 4. runs
    let run_count = count_of(conn, "SELECT COUNT(*) FROM runs").await?;
    let run_seq = seq_of(conn, "runs").await?;
    conn.execute_raw(sql("DROP TABLE IF EXISTS runs_new"))
        .await?;
    conn.execute_raw(sql("CREATE TABLE runs_new ( \
             id          INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, \
             thread_id   INTEGER REFERENCES rooms (id) ON DELETE SET NULL, \
             task        INTEGER, \
             machine     TEXT    NOT NULL, \
             thread      TEXT    NOT NULL, \
             turn        TEXT, \
             kind        TEXT    NOT NULL DEFAULT 'thread', \
             asked       TEXT, \
             requested   INTEGER, \
             started     INTEGER, \
             ended       INTEGER, \
             outcome     TEXT, \
             last        TEXT, \
             status_line TEXT, \
             inferred    INTEGER NOT NULL DEFAULT 0, \
             applied     INTEGER NOT NULL DEFAULT 0 \
         )"))
        .await?;
    conn.execute_raw(sql(
        "INSERT INTO runs_new ( \
             id, thread_id, task, machine, thread, turn, kind, asked, requested, started, \
             ended, outcome, last, status_line, inferred, applied \
         ) \
         SELECT \
             ru.id, \
             COALESCE( \
                 (SELECT r.id FROM rooms r WHERE r.task = ru.task), \
                 (SELECT t.thread_id FROM threads t WHERE t.machine = ru.machine AND t.id = ru.thread), \
                 (SELECT t.thread_id FROM threads t WHERE t.id = ru.thread LIMIT 1) \
             ), \
             ru.task, ru.machine, ru.thread, ru.turn, ru.kind, ru.asked, ru.requested, ru.started, \
             ru.ended, ru.outcome, ru.last, ru.status_line, ru.inferred, ru.applied \
         FROM runs ru",
    ))
    .await?;
    if count_of(conn, "SELECT COUNT(*) FROM runs_new").await? != run_count {
        return Err(DbErr::Custom("runs rebuild lost rows".to_owned()));
    }
    conn.execute_raw(sql("DROP TABLE runs")).await?;
    conn.execute_raw(sql("ALTER TABLE runs_new RENAME TO runs"))
        .await?;
    restore_seq(conn, "runs", run_seq).await?;
    for idx in [
        "CREATE INDEX IF NOT EXISTS runs_thread_id ON runs (thread_id, id)",
        "CREATE INDEX IF NOT EXISTS runs_task ON runs (task, id)",
        "CREATE INDEX IF NOT EXISTS runs_thread ON runs (machine, thread, id)",
        "CREATE INDEX IF NOT EXISTS runs_open ON runs (ended)",
        "CREATE UNIQUE INDEX IF NOT EXISTS runs_turn ON runs (machine, turn)",
    ] {
        conn.execute_raw(sql(idx)).await?;
    }

    // 5. approval_requests (preserve all 4 ON DELETE CASCADE child tables via TEMP snapshots!)
    let ar_count = count_of(conn, "SELECT COUNT(*) FROM approval_requests").await?;
    let ar_seq = seq_of(conn, "approval_requests").await?;
    let af_seq = seq_of(conn, "approval_files").await?;
    let as_seq = seq_of(conn, "agent_spend").await?;
    let child_tables = [
        ("approval_files", "_p4_approval_files"),
        ("approval_slack_posts", "_p4_approval_slack_posts"),
        ("approval_link_nonces", "_p4_approval_link_nonces"),
        ("agent_spend", "_p4_agent_spend"),
    ];
    let mut child_counts = Vec::new();
    for (tbl, tmp) in child_tables {
        let count = count_of(conn, &format!("SELECT COUNT(*) FROM {tbl}")).await?;
        conn.execute_raw(sql(format!("DROP TABLE IF EXISTS temp.{tmp}")))
            .await?;
        conn.execute_raw(sql(format!(
            "CREATE TEMP TABLE {tmp} AS SELECT * FROM {tbl}"
        )))
        .await?;
        child_counts.push((tbl, tmp, count));
    }
    conn.execute_raw(sql("DROP TABLE IF EXISTS approval_requests_new"))
        .await?;
    conn.execute_raw(sql("CREATE TABLE approval_requests_new ( \
             id              INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, \
             agent_id        TEXT    NOT NULL REFERENCES configured_agents (id), \
             kind            TEXT    NOT NULL, \
             target          TEXT    NOT NULL, \
             summary         TEXT    NOT NULL, \
             text            TEXT, \
             payload_hash    BLOB    NOT NULL, \
             approver        TEXT    NOT NULL, \
             amount_cents    INTEGER, \
             thread_id       INTEGER REFERENCES rooms (id) ON DELETE SET NULL, \
             task_id         INTEGER, \
             state           TEXT    NOT NULL, \
             state_reason    TEXT, \
             source_ref      TEXT, \
             created_at      INTEGER NOT NULL, \
             decision        TEXT, \
             decided_at      INTEGER, \
             decided_by      TEXT, \
             decided_via     TEXT, \
             used_at         INTEGER, \
             used_by         TEXT, \
             closed_at       INTEGER, \
             link_nonce_hash BLOB UNIQUE, \
             slack_channel   TEXT, \
             slack_ts        TEXT \
         )"))
        .await?;
    conn.execute_raw(sql(
        "INSERT INTO approval_requests_new ( \
             id, agent_id, kind, target, summary, text, payload_hash, approver, amount_cents, \
             thread_id, task_id, state, state_reason, source_ref, created_at, decision, \
             decided_at, decided_by, decided_via, used_at, used_by, closed_at, link_nonce_hash, \
             slack_channel, slack_ts \
         ) \
         SELECT \
             ar.id, ar.agent_id, ar.kind, ar.target, ar.summary, ar.text, ar.payload_hash, ar.approver, ar.amount_cents, \
             (SELECT r.id FROM rooms r WHERE r.task = ar.task_id), \
             ar.task_id, ar.state, ar.state_reason, ar.source_ref, ar.created_at, ar.decision, \
             ar.decided_at, ar.decided_by, ar.decided_via, ar.used_at, ar.used_by, ar.closed_at, ar.link_nonce_hash, \
             ar.slack_channel, ar.slack_ts \
         FROM approval_requests ar",
    ))
    .await?;
    if count_of(conn, "SELECT COUNT(*) FROM approval_requests_new").await? != ar_count {
        return Err(DbErr::Custom(
            "approval_requests rebuild lost rows".to_owned(),
        ));
    }
    conn.execute_raw(sql("DROP TABLE approval_requests"))
        .await?;
    conn.execute_raw(sql(
        "ALTER TABLE approval_requests_new RENAME TO approval_requests",
    ))
    .await?;
    restore_seq(conn, "approval_requests", ar_seq).await?;
    for (tbl, tmp, expected) in child_counts {
        conn.execute_raw(sql(format!(
            "INSERT OR IGNORE INTO {tbl} SELECT * FROM temp.{tmp}"
        )))
        .await?;
        let restored = count_of(conn, &format!("SELECT COUNT(*) FROM {tbl}")).await?;
        if restored != expected {
            return Err(DbErr::Custom(format!(
                "{tbl} restoration mismatch: expected {expected}, got {restored}"
            )));
        }
        conn.execute_raw(sql(format!("DROP TABLE temp.{tmp}")))
            .await?;
    }
    restore_seq(conn, "approval_files", af_seq).await?;
    restore_seq(conn, "agent_spend", as_seq).await?;
    for idx in [
        "CREATE INDEX IF NOT EXISTS approval_requests_state ON approval_requests (state)",
        "CREATE INDEX IF NOT EXISTS approval_requests_payload ON approval_requests (agent_id, kind, payload_hash)",
        "CREATE INDEX IF NOT EXISTS approval_requests_thread_id ON approval_requests (thread_id)",
        "CREATE INDEX IF NOT EXISTS approval_requests_task_id ON approval_requests (task_id)",
    ] {
        conn.execute_raw(sql(idx)).await?;
    }

    // 6. goal_links
    let gl_count = count_of(conn, "SELECT COUNT(*) FROM goal_links").await?;
    conn.execute_raw(sql("DROP TABLE IF EXISTS goal_links_new"))
        .await?;
    conn.execute_raw(sql(
        "CREATE TABLE goal_links_new ( \
             goal_id       INTEGER NOT NULL, \
             target_kind   TEXT    NOT NULL CHECK (target_kind IN ('space','channel','task','thread')), \
             target_id     TEXT    NOT NULL, \
             thread_id     INTEGER REFERENCES rooms (id) ON DELETE CASCADE, \
             created_at_ms INTEGER NOT NULL, \
             PRIMARY KEY (goal_id, target_kind, target_id) \
         )",
    ))
    .await?;
    conn.execute_raw(sql(
        "INSERT INTO goal_links_new (goal_id, target_kind, target_id, thread_id, created_at_ms) \
         SELECT \
             gl.goal_id, gl.target_kind, gl.target_id, \
             CASE \
                 WHEN gl.target_kind = 'task' THEN (SELECT r.id FROM rooms r WHERE r.task = CAST(gl.target_id AS INTEGER)) \
                 WHEN gl.target_kind = 'thread' THEN (SELECT r.id FROM rooms r WHERE r.id = CAST(gl.target_id AS INTEGER)) \
                 ELSE NULL \
             END, \
             gl.created_at_ms \
         FROM goal_links gl",
    ))
    .await?;
    if count_of(conn, "SELECT COUNT(*) FROM goal_links_new").await? != gl_count {
        return Err(DbErr::Custom("goal_links rebuild lost rows".to_owned()));
    }
    conn.execute_raw(sql("DROP TABLE goal_links")).await?;
    conn.execute_raw(sql("ALTER TABLE goal_links_new RENAME TO goal_links"))
        .await?;
    for idx in [
        "CREATE INDEX IF NOT EXISTS idx_goal_links_target ON goal_links (target_kind, target_id)",
        "CREATE INDEX IF NOT EXISTS idx_goal_links_thread_id ON goal_links (thread_id)",
    ] {
        conn.execute_raw(sql(idx)).await?;
    }

    // 7. dependency_links
    let dl_count = count_of(conn, "SELECT COUNT(*) FROM dependency_links").await?;
    conn.execute_raw(sql("DROP TABLE IF EXISTS dependency_links_new"))
        .await?;
    conn.execute_raw(sql(
        "CREATE TABLE dependency_links_new ( \
             subject_kind    TEXT    NOT NULL CHECK (subject_kind IN ('task','thread','plan_step','routine')), \
             subject_id      TEXT    NOT NULL, \
             connection_id   TEXT    NOT NULL, \
             capability      TEXT    NOT NULL, \
             origin          TEXT    NOT NULL CHECK (origin IN ('declared','observed')), \
             thread_id       INTEGER REFERENCES rooms (id) ON DELETE CASCADE, \
             created_at_ms   INTEGER NOT NULL, \
             last_used_at_ms INTEGER, \
             PRIMARY KEY (subject_kind, subject_id, connection_id, capability) \
         )",
    ))
    .await?;
    conn.execute_raw(sql(
        "INSERT INTO dependency_links_new ( \
             subject_kind, subject_id, connection_id, capability, origin, thread_id, created_at_ms, last_used_at_ms \
         ) \
         SELECT \
             dl.subject_kind, dl.subject_id, dl.connection_id, dl.capability, dl.origin, \
             CASE \
                 WHEN dl.subject_kind = 'task' THEN (SELECT r.id FROM rooms r WHERE r.task = CAST(dl.subject_id AS INTEGER)) \
                 WHEN dl.subject_kind = 'plan_step' THEN ( \
                     SELECT r.id FROM rooms r WHERE r.task = CAST( \
                         CASE WHEN instr(dl.subject_id, ':') > 0 \
                              THEN substr(dl.subject_id, 1, instr(dl.subject_id, ':') - 1) \
                              ELSE dl.subject_id END AS INTEGER \
                     ) \
                 ) \
                 WHEN dl.subject_kind = 'thread' THEN (SELECT r.id FROM rooms r WHERE r.id = CAST(dl.subject_id AS INTEGER)) \
                 ELSE NULL \
             END, \
             dl.created_at_ms, dl.last_used_at_ms \
         FROM dependency_links dl",
    ))
    .await?;
    if count_of(conn, "SELECT COUNT(*) FROM dependency_links_new").await? != dl_count {
        return Err(DbErr::Custom(
            "dependency_links rebuild lost rows".to_owned(),
        ));
    }
    conn.execute_raw(sql("DROP TABLE dependency_links")).await?;
    conn.execute_raw(sql(
        "ALTER TABLE dependency_links_new RENAME TO dependency_links",
    ))
    .await?;
    for idx in [
        "CREATE INDEX IF NOT EXISTS dependency_links_by_connection ON dependency_links (connection_id)",
        "CREATE INDEX IF NOT EXISTS dependency_links_by_thread ON dependency_links (thread_id)",
    ] {
        conn.execute_raw(sql(idx)).await?;
    }

    // 8. chrome_tasks & connection_outages
    if !manager.has_column("chrome_tasks", "thread_id").await? {
        conn.execute_raw(sql(
            "ALTER TABLE chrome_tasks ADD COLUMN thread_id INTEGER NULL REFERENCES rooms (id) ON DELETE CASCADE",
        ))
        .await?;
    }
    conn.execute_raw(sql(
        "UPDATE chrome_tasks SET thread_id = (SELECT r.id FROM rooms r WHERE r.task = chrome_tasks.task) \
         WHERE thread_id IS NULL",
    ))
    .await?;
    conn.execute_raw(sql(
        "CREATE INDEX IF NOT EXISTS idx_chrome_tasks_thread_id ON chrome_tasks (thread_id)",
    ))
    .await?;

    if !manager
        .has_column("connection_outages", "alert_thread_id")
        .await?
    {
        conn.execute_raw(sql(
            "ALTER TABLE connection_outages ADD COLUMN alert_thread_id INTEGER NULL REFERENCES rooms (id) ON DELETE SET NULL",
        ))
        .await?;
    }
    conn.execute_raw(sql("UPDATE connection_outages SET alert_thread_id = ( \
             SELECT r.id FROM rooms r WHERE r.task = connection_outages.alert_task \
         ) WHERE alert_thread_id IS NULL AND alert_task IS NOT NULL"))
        .await?;

    Ok(())
}

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let has_issues = manager.has_table("issues").await?;
        let has_thread_work = manager.has_table("thread_work").await?;
        let main_id = ensure_main_room(conn).await?;

        if !has_issues && has_thread_work {
            ensure_message_event_columns(manager).await?;
            ensure_thread_links_and_backfill_sessions(manager, false, main_id).await?;
            check_foreign_keys(conn).await?;
            return Ok(());
        }

        conn.execute_raw(sql("PRAGMA defer_foreign_keys = ON"))
            .await?;

        backfill_orphan_issue_rooms(manager, main_id).await?;
        ensure_thread_links_and_backfill_sessions(manager, true, main_id).await?;
        merge_issue_events_into_messages(manager).await?;
        create_and_populate_thread_work(manager).await?;
        rebuild_child_tables_up(manager).await?;

        conn.execute_raw(sql("DROP TABLE issues")).await?;
        check_foreign_keys(conn).await?;
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        clippy::similar_names,
        reason = "reversibly restores pre-Phase-4 tables and foreign keys"
    )]
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        if !manager.has_table("thread_work").await? {
            return Ok(());
        }

        conn.execute_raw(sql("PRAGMA defer_foreign_keys = ON"))
            .await?;

        // 1. Recreate issues
        conn.execute_raw(sql("DROP TABLE IF EXISTS issues")).await?;
        conn.execute_raw(sql("CREATE TABLE issues ( \
                 id                 INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, \
                 title              TEXT    NOT NULL, \
                 body               TEXT, \
                 owner              TEXT    NOT NULL, \
                 status             TEXT    NOT NULL, \
                 goal               INTEGER, \
                 project            TEXT, \
                 pid                INTEGER, \
                 hard               INTEGER NOT NULL DEFAULT 0, \
                 size               TEXT, \
                 priority           INTEGER NOT NULL DEFAULT 3, \
                 due                TEXT, \
                 today              INTEGER NOT NULL DEFAULT 0, \
                 parked_until       TEXT, \
                 decide_by          TEXT, \
                 decision           TEXT, \
                 action             TEXT, \
                 created            INTEGER NOT NULL, \
                 updated            INTEGER NOT NULL, \
                 done_at            INTEGER, \
                 last_note          TEXT, \
                 parent             INTEGER, \
                 progress           INTEGER, \
                 total              INTEGER, \
                 count_unit         TEXT, \
                 tracked            INTEGER NOT NULL DEFAULT 0, \
                 eta                TEXT, \
                 ultra              INTEGER NOT NULL DEFAULT 0, \
                 ultra_parallel     INTEGER, \
                 ultra_budget       INTEGER, \
                 model              TEXT, \
                 area               INTEGER, \
                 kind               TEXT, \
                 landed             TEXT, \
                 fixed_by           INTEGER, \
                 runner             TEXT, \
                 next               TEXT, \
                 unit               TEXT, \
                 session            TEXT, \
                 requested          TEXT, \
                 room               INTEGER, \
                 last_ask           INTEGER, \
                 ultra_run          TEXT, \
                 turn_file          TEXT, \
                 requested_by       TEXT, \
                 plan_updated       INTEGER, \
                 plan_last_step     INTEGER, \
                 unplanned_turn     INTEGER, \
                 made_for_session   TEXT, \
                 verified_requester TEXT, \
                 space_id           INTEGER \
             )"))
            .await?;

        conn.execute_raw(sql(
            "INSERT INTO issues ( \
                 id, title, body, owner, status, goal, project, pid, hard, size, priority, due, \
                 today, parked_until, decide_by, decision, action, created, updated, done_at, \
                 last_note, parent, progress, total, count_unit, tracked, eta, ultra, \
                 ultra_parallel, ultra_budget, model, area, kind, landed, fixed_by, runner, \
                 next, unit, session, requested, room, last_ask, ultra_run, turn_file, \
                 requested_by, plan_updated, plan_last_step, unplanned_turn, made_for_session, \
                 verified_requester, space_id \
             ) \
             SELECT \
                 tw.task_id, r.name, tw.body, tw.owner, tw.status, tw.goal, tw.project, tw.pid, tw.hard, tw.size, tw.priority, tw.due, \
                 tw.today, tw.parked_until, tw.decide_by, tw.decision, tw.action, r.created_at, tw.updated, tw.done_at, \
                 tw.last_note, \
                 (SELECT ptw.task_id FROM thread_work ptw WHERE ptw.room_id = tw.parent_thread_id), \
                 tw.progress, tw.total, tw.count_unit, tw.tracked, tw.eta, tw.ultra, \
                 tw.ultra_parallel, tw.ultra_budget, tw.model, tw.area, tw.kind, tw.landed, \
                 (SELECT ftw.task_id FROM thread_work ftw WHERE ftw.room_id = tw.fixed_by_thread_id), \
                 tw.runner, tw.next, tw.unit, tw.session, tw.requested, tw.origin_room, \
                 CASE WHEN tw.last_ask IS NOT NULL \
                      THEN COALESCE((SELECT m.legacy_event_id FROM messages m WHERE m.id = tw.last_ask), tw.last_ask) \
                      ELSE NULL END, \
                 tw.ultra_run, tw.turn_file, tw.requested_by, tw.plan_updated, tw.plan_last_step, \
                 tw.unplanned_turn, tw.made_for_session, tw.verified_requester, r.space_id \
             FROM thread_work tw JOIN rooms r ON r.id = tw.room_id",
        ))
        .await?;
        for idx in [
            "CREATE INDEX IF NOT EXISTS issues_parent ON issues (parent)",
            "CREATE INDEX IF NOT EXISTS issues_area ON issues (area)",
            "CREATE INDEX IF NOT EXISTS issues_status ON issues (status)",
            "CREATE INDEX IF NOT EXISTS issues_pid ON issues (pid)",
            "CREATE INDEX IF NOT EXISTS idx_issues_space ON issues (space_id)",
        ] {
            conn.execute_raw(sql(idx)).await?;
        }
        let max_task = count_of(conn, "SELECT COALESCE(MAX(id), 0) FROM issues").await?;
        restore_seq(conn, "issues", (max_task > 0).then_some(max_task)).await?;

        // 2. Recreate issue_events from messages with event_who IS NOT NULL (legacy ids first to
        // avoid PK collisions with rows created after the migration).
        conn.execute_raw(sql("DROP TABLE IF EXISTS issue_events"))
            .await?;
        conn.execute_raw(sql("CREATE TABLE issue_events ( \
                 id      INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, \
                 issue   INTEGER NOT NULL REFERENCES issues (id) ON DELETE CASCADE, \
                 at      INTEGER NOT NULL, \
                 who     TEXT    NOT NULL, \
                 text    TEXT    NOT NULL, \
                 answers INTEGER, \
                 kind    TEXT, \
                 round   INTEGER \
             )"))
            .await?;
        conn.execute_raw(sql(
            "INSERT INTO issue_events (id, issue, at, who, text, answers, kind, round) \
             SELECT \
                 m.legacy_event_id, tw.task_id, m.created_at, m.event_who, m.text, \
                 CASE WHEN m.event_answers IS NOT NULL \
                      THEN COALESCE((SELECT m2.legacy_event_id FROM messages m2 WHERE m2.id = m.event_answers), m.event_answers) \
                      ELSE NULL END, \
                 m.event_kind, m.event_round \
             FROM messages m JOIN thread_work tw ON tw.room_id = m.room_id \
             WHERE m.event_who IS NOT NULL AND m.legacy_event_id IS NOT NULL \
             ORDER BY m.legacy_event_id ASC",
        ))
        .await?;
        conn.execute_raw(sql(
            "INSERT INTO issue_events (issue, at, who, text, answers, kind, round) \
             SELECT \
                 tw.task_id, m.created_at, m.event_who, m.text, \
                 CASE WHEN m.event_answers IS NOT NULL \
                      THEN COALESCE((SELECT m2.legacy_event_id FROM messages m2 WHERE m2.id = m.event_answers), m.event_answers) \
                      ELSE NULL END, \
                 m.event_kind, m.event_round \
             FROM messages m JOIN thread_work tw ON tw.room_id = m.room_id \
             WHERE m.event_who IS NOT NULL AND m.legacy_event_id IS NULL \
             ORDER BY m.id ASC",
        ))
        .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS issue_events_issue ON issue_events (issue, id)",
        ))
        .await?;

        // 3. Rebuild child tables back to pre-Phase-4 schemas.
        let plan_seq = seq_of(conn, "plan_steps").await?;
        conn.execute_raw(sql("DROP TABLE IF EXISTS plan_steps_old"))
            .await?;
        conn.execute_raw(sql("CREATE TABLE plan_steps_old ( \
                 id              INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, \
                 issue           INTEGER NOT NULL REFERENCES issues (id) ON DELETE CASCADE, \
                 step            INTEGER NOT NULL, \
                 parent          INTEGER, \
                 position        INTEGER NOT NULL, \
                 title           TEXT    NOT NULL, \
                 state           TEXT    NOT NULL, \
                 note            TEXT, \
                 link            TEXT, \
                 started         INTEGER, \
                 finished        INTEGER, \
                 created         INTEGER NOT NULL, \
                 updated         INTEGER NOT NULL, \
                 blocked_reason  TEXT, \
                 pre_block_state TEXT, \
                 pre_block_note  TEXT \
             )"))
            .await?;
        conn.execute_raw(sql(
            "INSERT INTO plan_steps_old ( \
                 id, issue, step, parent, position, title, state, note, link, \
                 started, finished, created, updated, blocked_reason, pre_block_state, pre_block_note \
             ) \
             SELECT id, issue, step, parent, position, title, state, note, link, \
                    started, finished, created, updated, blocked_reason, pre_block_state, pre_block_note \
             FROM plan_steps",
        ))
        .await?;
        conn.execute_raw(sql("DROP TABLE plan_steps")).await?;
        conn.execute_raw(sql("ALTER TABLE plan_steps_old RENAME TO plan_steps"))
            .await?;
        restore_seq(conn, "plan_steps", plan_seq).await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS plan_steps_issue_position ON plan_steps (issue, position)",
        ))
        .await?;
        conn.execute_raw(sql(
            "CREATE UNIQUE INDEX IF NOT EXISTS plan_steps_issue_step ON plan_steps (issue, step)",
        ))
        .await?;

        let art_seq = seq_of(conn, "artifacts").await?;
        conn.execute_raw(sql("DROP TABLE IF EXISTS artifacts_old"))
            .await?;
        conn.execute_raw(sql("CREATE TABLE artifacts_old ( \
                 id          INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, \
                 issue       INTEGER NOT NULL REFERENCES issues (id) ON DELETE CASCADE, \
                 ref         TEXT    NOT NULL, \
                 kind        TEXT    NOT NULL, \
                 caption     TEXT, \
                 at          INTEGER NOT NULL, \
                 data        TEXT, \
                 round       INTEGER, \
                 round_label TEXT, \
                 position    INTEGER NOT NULL DEFAULT 0 \
             )"))
            .await?;
        conn.execute_raw(sql(
            "INSERT INTO artifacts_old (id, issue, ref, kind, caption, at, data, round, round_label, position) \
             SELECT id, issue, ref, kind, caption, at, data, round, round_label, position FROM artifacts",
        ))
        .await?;
        conn.execute_raw(sql("DROP TABLE artifacts")).await?;
        conn.execute_raw(sql("ALTER TABLE artifacts_old RENAME TO artifacts"))
            .await?;
        restore_seq(conn, "artifacts", art_seq).await?;
        conn.execute_raw(sql(
            "CREATE UNIQUE INDEX IF NOT EXISTS artifacts_issue_ref ON artifacts (issue, ref)",
        ))
        .await?;

        conn.execute_raw(sql("DROP TABLE IF EXISTS links_old"))
            .await?;
        conn.execute_raw(sql("CREATE TABLE links_old ( \
                 issue   INTEGER NOT NULL REFERENCES issues (id) ON DELETE CASCADE, \
                 kind    TEXT    NOT NULL, \
                 ref     TEXT    NOT NULL, \
                 machine TEXT, \
                 PRIMARY KEY (issue, kind, ref) \
             )"))
            .await?;
        conn.execute_raw(sql("INSERT INTO links_old (issue, kind, ref, machine) \
             SELECT issue, kind, ref, machine FROM links WHERE issue IS NOT NULL"))
            .await?;
        conn.execute_raw(sql("DROP TABLE links")).await?;
        conn.execute_raw(sql("ALTER TABLE links_old RENAME TO links"))
            .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS links_ref ON links (kind, ref)",
        ))
        .await?;

        let run_seq = seq_of(conn, "runs").await?;
        conn.execute_raw(sql("DROP TABLE IF EXISTS runs_old"))
            .await?;
        conn.execute_raw(sql("CREATE TABLE runs_old ( \
                 id          INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, \
                 task        INTEGER, \
                 machine     TEXT    NOT NULL, \
                 thread      TEXT    NOT NULL, \
                 turn        TEXT, \
                 kind        TEXT    NOT NULL DEFAULT 'thread', \
                 asked       TEXT, \
                 requested   INTEGER, \
                 started     INTEGER, \
                 ended       INTEGER, \
                 outcome     TEXT, \
                 last        TEXT, \
                 status_line TEXT, \
                 inferred    INTEGER NOT NULL DEFAULT 0, \
                 applied     INTEGER NOT NULL DEFAULT 0 \
             )"))
            .await?;
        conn.execute_raw(sql("INSERT INTO runs_old ( \
                 id, task, machine, thread, turn, kind, asked, requested, started, \
                 ended, outcome, last, status_line, inferred, applied \
             ) \
             SELECT id, task, machine, thread, turn, kind, asked, requested, started, \
                    ended, outcome, last, status_line, inferred, applied FROM runs"))
            .await?;
        conn.execute_raw(sql("DROP TABLE runs")).await?;
        conn.execute_raw(sql("ALTER TABLE runs_old RENAME TO runs"))
            .await?;
        restore_seq(conn, "runs", run_seq).await?;
        for idx in [
            "CREATE INDEX IF NOT EXISTS runs_task ON runs (task, ended)",
            "CREATE INDEX IF NOT EXISTS runs_thread ON runs (thread, ended)",
            "CREATE UNIQUE INDEX IF NOT EXISTS runs_turn ON runs (machine, turn)",
        ] {
            conn.execute_raw(sql(idx)).await?;
        }

        let ar_seq = seq_of(conn, "approval_requests").await?;
        let af_seq = seq_of(conn, "approval_files").await?;
        let as_seq = seq_of(conn, "agent_spend").await?;
        for (tbl, tmp) in [
            ("approval_files", "_p4d_approval_files"),
            ("approval_slack_posts", "_p4d_approval_slack_posts"),
            ("approval_link_nonces", "_p4d_approval_link_nonces"),
            ("agent_spend", "_p4d_agent_spend"),
        ] {
            conn.execute_raw(sql(format!("DROP TABLE IF EXISTS temp.{tmp}")))
                .await?;
            conn.execute_raw(sql(format!(
                "CREATE TEMP TABLE {tmp} AS SELECT * FROM {tbl}"
            )))
            .await?;
        }
        conn.execute_raw(sql("DROP TABLE IF EXISTS approval_requests_old"))
            .await?;
        conn.execute_raw(sql("CREATE TABLE approval_requests_old ( \
                 id              INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, \
                 agent_id        TEXT    NOT NULL REFERENCES configured_agents (id), \
                 kind            TEXT    NOT NULL, \
                 target          TEXT    NOT NULL, \
                 summary         TEXT    NOT NULL, \
                 text            TEXT, \
                 payload_hash    BLOB    NOT NULL, \
                 approver        TEXT    NOT NULL, \
                 amount_cents    INTEGER, \
                 task_id         INTEGER REFERENCES issues (id) ON DELETE SET NULL, \
                 state           TEXT    NOT NULL, \
                 state_reason    TEXT, \
                 source_ref      TEXT, \
                 created_at      INTEGER NOT NULL, \
                 decision        TEXT, \
                 decided_at      INTEGER, \
                 decided_by      TEXT, \
                 decided_via     TEXT, \
                 used_at         INTEGER, \
                 used_by         TEXT, \
                 closed_at       INTEGER, \
                 link_nonce_hash BLOB UNIQUE, \
                 slack_channel   TEXT, \
                 slack_ts        TEXT \
             )"))
            .await?;
        conn.execute_raw(sql(
            "INSERT INTO approval_requests_old ( \
                 id, agent_id, kind, target, summary, text, payload_hash, approver, amount_cents, \
                 task_id, state, state_reason, source_ref, created_at, decision, decided_at, \
                 decided_by, decided_via, used_at, used_by, closed_at, link_nonce_hash, slack_channel, slack_ts \
             ) \
             SELECT id, agent_id, kind, target, summary, text, payload_hash, approver, amount_cents, \
                    task_id, state, state_reason, source_ref, created_at, decision, decided_at, \
                    decided_by, decided_via, used_at, used_by, closed_at, link_nonce_hash, slack_channel, slack_ts \
             FROM approval_requests",
        ))
        .await?;
        conn.execute_raw(sql("DROP TABLE approval_requests"))
            .await?;
        conn.execute_raw(sql(
            "ALTER TABLE approval_requests_old RENAME TO approval_requests",
        ))
        .await?;
        restore_seq(conn, "approval_requests", ar_seq).await?;
        for (tbl, tmp) in [
            ("approval_files", "_p4d_approval_files"),
            ("approval_slack_posts", "_p4d_approval_slack_posts"),
            ("approval_link_nonces", "_p4d_approval_link_nonces"),
            ("agent_spend", "_p4d_agent_spend"),
        ] {
            conn.execute_raw(sql(format!(
                "INSERT OR IGNORE INTO {tbl} SELECT * FROM temp.{tmp}"
            )))
            .await?;
            conn.execute_raw(sql(format!("DROP TABLE temp.{tmp}")))
                .await?;
        }
        restore_seq(conn, "approval_files", af_seq).await?;
        restore_seq(conn, "agent_spend", as_seq).await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS approval_requests_state ON approval_requests (state)",
        ))
        .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS approval_requests_payload ON approval_requests (agent_id, kind, payload_hash)",
        ))
        .await?;

        conn.execute_raw(sql("DROP TABLE IF EXISTS goal_links_old"))
            .await?;
        conn.execute_raw(sql("CREATE TABLE goal_links_old ( \
                 goal_id       INTEGER NOT NULL, \
                 target_kind   TEXT    NOT NULL CHECK (target_kind IN ('space','channel','task')), \
                 target_id     TEXT    NOT NULL, \
                 created_at_ms INTEGER NOT NULL, \
                 PRIMARY KEY (goal_id, target_kind, target_id) \
             )"))
            .await?;
        conn.execute_raw(sql(
            "INSERT INTO goal_links_old (goal_id, target_kind, target_id, created_at_ms) \
             SELECT goal_id, target_kind, target_id, created_at_ms FROM goal_links \
             WHERE target_kind IN ('space','channel','task')",
        ))
        .await?;
        conn.execute_raw(sql("DROP TABLE goal_links")).await?;
        conn.execute_raw(sql("ALTER TABLE goal_links_old RENAME TO goal_links"))
            .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS idx_goal_links_target ON goal_links (target_kind, target_id)",
        ))
        .await?;

        conn.execute_raw(sql("DROP TABLE IF EXISTS dependency_links_old"))
            .await?;
        conn.execute_raw(sql(
            "CREATE TABLE dependency_links_old ( \
                 subject_kind    TEXT    NOT NULL CHECK (subject_kind IN ('task','plan_step','routine')), \
                 subject_id      TEXT    NOT NULL, \
                 connection_id   TEXT    NOT NULL, \
                 capability      TEXT    NOT NULL, \
                 origin          TEXT    NOT NULL CHECK (origin IN ('declared','observed')), \
                 created_at_ms   INTEGER NOT NULL, \
                 last_used_at_ms INTEGER, \
                 PRIMARY KEY (subject_kind, subject_id, connection_id, capability) \
             )",
        ))
        .await?;
        conn.execute_raw(sql(
            "INSERT INTO dependency_links_old ( \
                 subject_kind, subject_id, connection_id, capability, origin, created_at_ms, last_used_at_ms \
             ) \
             SELECT subject_kind, subject_id, connection_id, capability, origin, created_at_ms, last_used_at_ms \
             FROM dependency_links WHERE subject_kind IN ('task','plan_step','routine')",
        ))
        .await?;
        conn.execute_raw(sql("DROP TABLE dependency_links")).await?;
        conn.execute_raw(sql(
            "ALTER TABLE dependency_links_old RENAME TO dependency_links",
        ))
        .await?;
        conn.execute_raw(sql(
            "CREATE INDEX IF NOT EXISTS dependency_links_by_connection ON dependency_links (connection_id)",
        ))
        .await?;

        // 4. Drop added indexes & columns, then drop thread_work tables.
        for drop in [
            "DROP INDEX IF EXISTS idx_chrome_tasks_thread_id",
            "DROP INDEX IF EXISTS idx_threads_thread_id",
            "DROP INDEX IF EXISTS idx_messages_legacy_event_id",
            "DROP INDEX IF EXISTS idx_messages_room_event",
            "DROP INDEX IF EXISTS idx_messages_event_answers",
        ] {
            conn.execute_raw(sql(drop)).await?;
        }
        for (tbl, col) in [
            ("connection_outages", "alert_thread_id"),
            ("chrome_tasks", "thread_id"),
            ("threads", "thread_id"),
            ("messages", "legacy_event_id"),
            ("messages", "event_round"),
            ("messages", "event_answers"),
            ("messages", "event_who"),
            ("messages", "event_kind"),
        ] {
            if manager.has_column(tbl, col).await? {
                conn.execute_raw(sql(format!("ALTER TABLE {tbl} DROP COLUMN {col}")))
                    .await?;
            }
        }
        conn.execute_raw(sql("DROP TABLE IF EXISTS thread_work"))
            .await?;
        conn.execute_raw(sql("DROP TABLE IF EXISTS thread_work_seq"))
            .await?;

        Ok(())
    }
}
