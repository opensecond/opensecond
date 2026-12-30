// License: PolyForm-Noncommercial-1.0.0

//! Stores backing the generic microkernel extension host sockets:
//! - [`SearchDocStore`] over `search_docs` and FTS5 `search_docs_fts`
//! - [`RoomBadgeStore`] over `room_badges`

use opensecond_core::{RoomId, SpaceId};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement, Value};

use crate::DbError;

/// Row stored in `search_docs` and indexed by `search_docs_fts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchDocRow {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Plugin-unique document identifier.
    pub doc_id: String,
    /// Optional Space scope.
    pub space_id: Option<SpaceId>,
    /// Optional room scope.
    pub room_id: Option<RoomId>,
    /// Plugin-defined document kind.
    pub kind: String,
    /// Document title.
    pub title: String,
    /// Searchable body text.
    pub body: String,
    /// RFC 3339 update timestamp string.
    pub updated_at: String,
}

/// Parameters for [`SearchDocStore::search`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchDocQuery {
    /// FTS5 match expression.
    pub query: String,
    /// Optional Space filter.
    pub space_id: Option<SpaceId>,
    /// Optional room filter.
    pub room_id: Option<RoomId>,
    /// Optional plugin filter.
    pub plugin_id: Option<String>,
    /// Optional document kind filter.
    pub kind: Option<String>,
    /// Maximum hits to return.
    pub limit: usize,
}

/// Ranked FTS5 match returned by [`SearchDocStore::search`].
#[derive(Clone, Debug, PartialEq)]
pub struct SearchDocHit {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Plugin-unique document identifier.
    pub doc_id: String,
    /// Optional Space scope.
    pub space_id: Option<SpaceId>,
    /// Optional room scope.
    pub room_id: Option<RoomId>,
    /// Plugin-defined document kind.
    pub kind: String,
    /// Document title.
    pub title: String,
    /// Plain body snippet produced by FTS5.
    pub snippet: String,
    /// Raw BM25 score (lower is better in SQLite FTS5).
    pub score: f64,
    /// RFC 3339 update timestamp string.
    pub updated_at: String,
}

/// Generic plugin-owned FTS5 document store (`search_docs` / `search_docs_fts`).
#[derive(Clone, Debug)]
pub struct SearchDocStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl SearchDocStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Inserts or updates a searchable document keyed by `(plugin_id, doc_id)`.
    ///
    /// Trigger-maintained `search_docs_fts` stays synchronized automatically.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn upsert(&self, doc: &SearchDocRow) -> Result<(), DbError> {
        let sql = "\
            INSERT INTO search_docs \
                (plugin_id, doc_id, space_id, room_id, kind, title, body, updated_at) \
            VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
            ON CONFLICT (plugin_id, doc_id) DO UPDATE SET \
                space_id   = excluded.space_id, \
                room_id    = excluded.room_id, \
                kind       = excluded.kind, \
                title      = excluded.title, \
                body       = excluded.body, \
                updated_at = excluded.updated_at";
        let params: Vec<Value> = vec![
            doc.plugin_id.clone().into(),
            doc.doc_id.clone().into(),
            doc.space_id.map(SpaceId::get).into(),
            doc.room_id.map(RoomId::get).into(),
            doc.kind.clone().into(),
            doc.title.clone().into(),
            doc.body.clone().into(),
            doc.updated_at.clone().into(),
        ];
        self.conn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                sql,
                params,
            ))
            .await?;
        Ok(())
    }

    /// Removes one document keyed by `(plugin_id, doc_id)`, returning whether a row was deleted.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn remove(&self, plugin_id: &str, doc_id: &str) -> Result<bool, DbError> {
        let res = self
            .conn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "DELETE FROM search_docs WHERE plugin_id = ? AND doc_id = ?",
                [plugin_id.to_owned().into(), doc_id.to_owned().into()],
            ))
            .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Removes all indexed documents owned by `plugin_id`, returning the deleted row count.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn remove_plugin(&self, plugin_id: &str) -> Result<u64, DbError> {
        let res = self
            .conn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "DELETE FROM search_docs WHERE plugin_id = ?",
                [plugin_id.to_owned().into()],
            ))
            .await?;
        Ok(res.rows_affected())
    }

    /// Searches `search_docs_fts` with optional `space_id`, `room_id`, `plugin_id`, and `kind`
    /// filters applied before `ORDER BY bm25 LIMIT ?`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn search(&self, query: &SearchDocQuery) -> Result<Vec<SearchDocHit>, DbError> {
        let trimmed = query.query.trim();
        if trimmed.is_empty() || query.limit == 0 {
            return Ok(Vec::new());
        }
        let mut sql = String::from(
            "SELECT d.plugin_id, d.doc_id, d.space_id, d.room_id, d.kind, d.title, \
                    snippet(search_docs_fts, 1, '', '', '…', 24) AS snippet, \
                    bm25(search_docs_fts, 2.0, 1.0) AS score, \
                    d.updated_at \
             FROM search_docs_fts \
             JOIN search_docs d ON d.rowid = search_docs_fts.rowid \
             WHERE search_docs_fts MATCH ?",
        );
        let mut params: Vec<Value> = vec![trimmed.to_owned().into()];
        if let Some(space_id) = query.space_id {
            sql.push_str(" AND d.space_id = ?");
            params.push(space_id.get().into());
        }
        if let Some(room_id) = query.room_id {
            sql.push_str(" AND d.room_id = ?");
            params.push(room_id.get().into());
        }
        if let Some(plugin_id) = query.plugin_id.as_deref() {
            sql.push_str(" AND d.plugin_id = ?");
            params.push(plugin_id.to_owned().into());
        }
        if let Some(kind) = query.kind.as_deref() {
            sql.push_str(" AND d.kind = ?");
            params.push(kind.to_owned().into());
        }
        let limit_i64 = i64::try_from(query.limit).unwrap_or(i64::MAX);
        sql.push_str(" ORDER BY score ASC, d.updated_at DESC LIMIT ?");
        params.push(limit_i64.into());

        let rows = self
            .read_conn
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                sql,
                params,
            ))
            .await?;

        let mut hits = Vec::with_capacity(rows.len());
        for row in rows {
            let space_raw: Option<i64> = row.try_get_by_index(2)?;
            let room_raw: Option<i64> = row.try_get_by_index(3)?;
            hits.push(SearchDocHit {
                plugin_id: row.try_get_by_index(0)?,
                doc_id: row.try_get_by_index(1)?,
                space_id: space_raw.map(SpaceId::new),
                room_id: room_raw.map(RoomId::new),
                kind: row.try_get_by_index(4)?,
                title: row.try_get_by_index(5)?,
                snippet: row.try_get_by_index(6)?,
                score: row.try_get_by_index(7)?,
                updated_at: row.try_get_by_index(8)?,
            });
        }
        Ok(hits)
    }
}

/// Row stored in `room_badges`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomBadgeRow {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Target room identifier.
    pub room_id: RoomId,
    /// Plugin-defined badge kind.
    pub kind: String,
    /// Short display label.
    pub label: String,
    /// Numeric count (0 when non-numeric).
    pub count: i64,
    /// Visual tone hint.
    pub tone: String,
    /// RFC 3339 update timestamp string.
    pub updated_at: String,
}

/// Generic room badge store (`room_badges`).
#[derive(Clone, Debug)]
pub struct RoomBadgeStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl RoomBadgeStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Inserts or updates a badge keyed by `(plugin_id, room_id, kind)`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set_badge(&self, badge: &RoomBadgeRow) -> Result<(), DbError> {
        let sql = "\
            INSERT INTO room_badges \
                (plugin_id, room_id, kind, label, count, tone, updated_at) \
            VALUES (?, ?, ?, ?, ?, ?, ?) \
            ON CONFLICT (plugin_id, room_id, kind) DO UPDATE SET \
                label      = excluded.label, \
                count      = excluded.count, \
                tone       = excluded.tone, \
                updated_at = excluded.updated_at";
        let params: Vec<Value> = vec![
            badge.plugin_id.clone().into(),
            badge.room_id.get().into(),
            badge.kind.clone().into(),
            badge.label.clone().into(),
            badge.count.into(),
            badge.tone.clone().into(),
            badge.updated_at.clone().into(),
        ];
        self.conn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                sql,
                params,
            ))
            .await?;
        Ok(())
    }

    /// Deletes a badge keyed by `(plugin_id, room_id, kind)`, returning whether it existed.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn clear_badge(
        &self,
        plugin_id: &str,
        room_id: RoomId,
        kind: &str,
    ) -> Result<bool, DbError> {
        let res = self
            .conn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "DELETE FROM room_badges WHERE plugin_id = ? AND room_id = ? AND kind = ?",
                [
                    plugin_id.to_owned().into(),
                    room_id.get().into(),
                    kind.to_owned().into(),
                ],
            ))
            .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Returns all badges attached to `room_id`, ordered deterministically.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn badges_for_room(&self, room_id: RoomId) -> Result<Vec<RoomBadgeRow>, DbError> {
        self.badges_for_rooms(&[room_id]).await
    }

    /// Batch-loads all badges attached to any room in `room_ids` using a parameterized `IN (...)`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn badges_for_rooms(
        &self,
        room_ids: &[RoomId],
    ) -> Result<Vec<RoomBadgeRow>, DbError> {
        if room_ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = std::iter::repeat_n("?", room_ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT plugin_id, room_id, kind, label, count, tone, updated_at \
             FROM room_badges \
             WHERE room_id IN ({placeholders}) \
             ORDER BY room_id ASC, plugin_id ASC, kind ASC"
        );
        let params: Vec<Value> = room_ids.iter().map(|id| id.get().into()).collect();
        let rows = self
            .read_conn
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                sql,
                params,
            ))
            .await?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let room_raw: i64 = row.try_get_by_index(1)?;
            out.push(RoomBadgeRow {
                plugin_id: row.try_get_by_index(0)?,
                room_id: RoomId::new(room_raw),
                kind: row.try_get_by_index(2)?,
                label: row.try_get_by_index(3)?,
                count: row.try_get_by_index(4)?,
                tone: row.try_get_by_index(5)?,
                updated_at: row.try_get_by_index(6)?,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Database, DatabaseUrl};

    async fn temp_db() -> (tempfile::TempDir, Database) {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("sockets.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        (dir, db)
    }

    #[tokio::test]
    async fn search_doc_store_upserts_updates_searches_and_removes() {
        let (_dir, db) = temp_db().await;
        let store = db.search_docs();

        store
            .upsert(&SearchDocRow {
                plugin_id: "notes".to_owned(),
                doc_id: "n-1".to_owned(),
                space_id: Some(SpaceId::PERSONAL),
                room_id: Some(RoomId::MAIN),
                kind: "note".to_owned(),
                title: "Quarterly Roadmap".to_owned(),
                body: "Ship the microkernel plugin sockets cleanly.".to_owned(),
                updated_at: "2026-12-30T00:00:00.000Z".to_owned(),
            })
            .await
            .unwrap();
        store
            .upsert(&SearchDocRow {
                plugin_id: "tasks".to_owned(),
                doc_id: "t-1".to_owned(),
                space_id: Some(SpaceId::new(2)),
                room_id: Some(RoomId::new(42)),
                kind: "task".to_owned(),
                title: "Socket Cleanup".to_owned(),
                body: "Verify FTS5 trigger updates.".to_owned(),
                updated_at: "2026-12-30T00:01:00.000Z".to_owned(),
            })
            .await
            .unwrap();

        let hits = store
            .search(&SearchDocQuery {
                query: "sockets".to_owned(),
                space_id: Some(SpaceId::PERSONAL),
                room_id: None,
                plugin_id: None,
                kind: None,
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].plugin_id, "notes");
        assert_eq!(hits[0].doc_id, "n-1");

        // Update keeps FTS5 index synchronized.
        store
            .upsert(&SearchDocRow {
                plugin_id: "notes".to_owned(),
                doc_id: "n-1".to_owned(),
                space_id: Some(SpaceId::PERSONAL),
                room_id: Some(RoomId::MAIN),
                kind: "note".to_owned(),
                title: "Updated Heading".to_owned(),
                body: "Mentions telemetry pipelines instead.".to_owned(),
                updated_at: "2026-12-30T00:02:00.000Z".to_owned(),
            })
            .await
            .unwrap();

        let removed_hits = store
            .search(&SearchDocQuery {
                query: "microkernel".to_owned(),
                space_id: None,
                room_id: None,
                plugin_id: Some("notes".to_owned()),
                kind: None,
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(removed_hits.len(), 0);
        let updated_hits = store
            .search(&SearchDocQuery {
                query: "telemetry".to_owned(),
                space_id: None,
                room_id: None,
                plugin_id: Some("notes".to_owned()),
                kind: Some("note".to_owned()),
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(updated_hits.len(), 1);
        assert_eq!(updated_hits[0].title, "Updated Heading");

        assert!(store.remove("notes", "n-1").await.unwrap());
        assert!(!store.remove("notes", "n-1").await.unwrap());
        assert_eq!(store.remove_plugin("tasks").await.unwrap(), 1);
        assert_eq!(
            store
                .search(&SearchDocQuery {
                    query: "trigger".to_owned(),
                    space_id: None,
                    room_id: None,
                    plugin_id: None,
                    kind: None,
                    limit: 10,
                })
                .await
                .unwrap(),
            Vec::<SearchDocHit>::new()
        );
    }

    #[tokio::test]
    async fn room_badge_store_sets_batches_and_clears() {
        let (_dir, db) = temp_db().await;
        let store = db.room_badges();

        store
            .set_badge(&RoomBadgeRow {
                plugin_id: "tasks".to_owned(),
                room_id: RoomId::new(1),
                kind: "open".to_owned(),
                label: "3 open".to_owned(),
                count: 3,
                tone: "info".to_owned(),
                updated_at: "2026-12-30T00:00:00.000Z".to_owned(),
            })
            .await
            .unwrap();
        store
            .set_badge(&RoomBadgeRow {
                plugin_id: "routines".to_owned(),
                room_id: RoomId::new(2),
                kind: "paused".to_owned(),
                label: "Paused".to_owned(),
                count: 0,
                tone: "warning".to_owned(),
                updated_at: "2026-12-30T00:00:00.000Z".to_owned(),
            })
            .await
            .unwrap();

        // Update existing badge.
        store
            .set_badge(&RoomBadgeRow {
                plugin_id: "tasks".to_owned(),
                room_id: RoomId::new(1),
                kind: "open".to_owned(),
                label: "1 open".to_owned(),
                count: 1,
                tone: "neutral".to_owned(),
                updated_at: "2026-12-30T00:05:00.000Z".to_owned(),
            })
            .await
            .unwrap();

        assert_eq!(store.badges_for_rooms(&[]).await.unwrap().len(), 0);
        let one = store.badges_for_room(RoomId::new(1)).await.unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].count, 1);
        assert_eq!(one[0].label, "1 open");

        let batch = store
            .badges_for_rooms(&[RoomId::new(1), RoomId::new(2), RoomId::new(99)])
            .await
            .unwrap();
        assert_eq!(batch.len(), 2);

        assert!(
            store
                .clear_badge("tasks", RoomId::new(1), "open")
                .await
                .unwrap()
        );
        assert!(
            !store
                .clear_badge("tasks", RoomId::new(1), "open")
                .await
                .unwrap()
        );
        assert_eq!(
            store.badges_for_room(RoomId::new(1)).await.unwrap().len(),
            0
        );
    }
}
