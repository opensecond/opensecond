//! Recall's index: the pieces of text (`docs`), their full-text index (`docs_fts`), their
//! embedding vectors (`vecs` in the sibling `vecs.db` sidecar, with transparent read fallback to
//! legacy `main.vecs`), how far each source is indexed (`marks`) and how far each agent transcript
//! is read (`transcript_offsets`).
//!
//! `docs_fts` is an SQLite FTS5 table that triggers keep in step with `docs`, so every write
//! here is an ordinary `SeaORM` one. A word search is the one query that names it
//! (`MATCH`, ranked by `bm25`), and it is the only SQL in this file, as ADR 0016 allows.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use opensecond_core::memory::recall::{
    DEFAULT_VECTOR_ENCODING, Doc, HistoryCutoff, NewDoc, ReadableScope, VectorEncoding,
    VectorScope, Vectors, base_reference, encode_vector_blob, piece_number, piece_reference,
    pieces, source,
};
use opensecond_core::task::Status;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    DbBackend, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Statement,
};
use sha2::{Digest as _, Sha256};

use crate::entity::{doc, doc_vector, mark, transcript_offset};
use crate::time::{instant, millis};
use crate::vectors::{self, VecDatabase, VecMigrationReport, VecsHandle};
use crate::{DbError, begin_write};

/// The word search scoped to a [`ReadableScope::Space`] BEFORE `ORDER BY bm25 LIMIT ?`.
const WORD_SEARCH_SPACE: &str = "SELECT d.id, d.source, d.reference, d.at, d.title, d.text, d.place \
     FROM docs_fts f \
     JOIN docs d ON d.id = f.rowid \
     LEFT JOIN messages m ON d.source = 'chat' AND m.id = CAST(substr(d.reference, 6) AS INTEGER) \
     LEFT JOIN rooms r ON d.source = 'chat' AND r.id = m.room_id \
     WHERE docs_fts MATCH ? AND (d.source <> 'chat' OR r.space_id = ?) \
     ORDER BY bm25(docs_fts, 2.0, 1.0) LIMIT ?";

/// The word search strictly confined to a [`ReadableScope::GuestRoom`] BEFORE `ORDER BY bm25 LIMIT ?`.
const WORD_SEARCH_GUEST: &str = "SELECT d.id, d.source, d.reference, d.at, d.title, d.text, d.place \
     FROM docs_fts f \
     JOIN docs d ON d.id = f.rowid \
     LEFT JOIN messages m ON d.source = 'chat' AND m.id = CAST(substr(d.reference, 6) AS INTEGER) \
     WHERE docs_fts MATCH ? \
       AND ( \
         (d.source = 'fact' AND substr(d.reference, 1, ?) = ?) \
         OR ( \
           d.source = 'chat' \
           AND d.reference GLOB 'chat:[0-9]*' \
           AND substr(d.reference, 6) NOT GLOB '*[^0-9#]*' \
           AND m.room_id = ? \
           AND (? IS NULL OR m.id > ?) \
           AND (? IS NULL OR d.at >= ?) \
         ) \
       ) \
     ORDER BY bm25(docs_fts, 2.0, 1.0) LIMIT ?";

/// How many pieces match one word: the full-text index's own count.
const WORD_COUNT: &str = "SELECT count(*) FROM docs_fts WHERE docs_fts MATCH ?";

/// What one indexing pass writes, in one transaction.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexBatch {
    /// Things to index (each in pieces); one already there with the same title and text is
    /// left alone.
    pub docs: Vec<NewDoc>,
    /// Sources indexed whole each time (the notes, the facts): their pieces whose reference is
    /// not in the set are dropped.
    pub only: Vec<(String, HashSet<String>)>,
    /// How far each source is indexed now.
    pub marks: Vec<(String, String)>,
}

/// How far a transcript has been read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TranscriptOffset {
    /// The bytes read, up to the end of a line.
    pub offset: u64,
    /// The lines read.
    pub line: u64,
}

/// Reads and writes recall's index, keeping embedding vectors in the sidecar `vecs.db` pool.
#[derive(Clone, Debug)]
pub struct RecallStore {
    conn: DatabaseConnection,
    vecs: VecsHandle,
}

impl RecallStore {
    pub(crate) fn new(conn: DatabaseConnection, vecs: VecsHandle) -> Self {
        Self { conn, vecs }
    }

    /// Creates a [`RecallStore`] backed by an already-migrated main connection and an isolated
    /// in-memory sidecar vector database (for `:memory:` tests).
    ///
    /// # Errors
    ///
    /// [`DbError::Connect`] or [`DbError::Migrate`].
    pub async fn connect_in_memory(conn: DatabaseConnection) -> Result<Self, DbError> {
        let vecs = VecDatabase::in_memory().await?;
        Ok(Self {
            conn,
            vecs: VecsHandle::from_open(vecs),
        })
    }

    /// Path to the sidecar vector database file, or `None` for an in-memory sidecar.
    #[must_use]
    pub fn vecs_path(&self) -> Option<&Path> {
        self.vecs.path()
    }

    /// How far `key` is indexed, if it has been.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn mark(&self, key: &str) -> Result<Option<String>, DbError> {
        Ok(mark::Entity::find_by_id(key)
            .one(&self.conn)
            .await?
            .map(|row| row.value))
    }

    /// Writes `batch` in one transaction; `true` when a piece changed.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn index(&self, batch: &IndexBatch) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let mut changed = false;
        let mut invalidated = Vec::new();
        for new in &batch.docs {
            changed |= put(&txn, new, &mut invalidated).await?;
        }
        for (kind, keep) in &batch.only {
            let rows = doc::Entity::find()
                .filter(doc::Column::Source.eq(kind.as_str()))
                .all(&txn)
                .await?;
            let gone: Vec<i64> = rows
                .into_iter()
                .filter(|row| !keep.contains(base_reference(&row.reference)))
                .map(|row| row.id)
                .collect();
            invalidated.extend(gone.iter().copied());
            changed |= delete(&txn, gone).await?;
        }
        for (key, value) in &batch.marks {
            set_mark(&txn, key, value).await?;
        }
        txn.commit().await?;
        self.delete_vectors_if_present(&invalidated).await?;
        Ok(changed)
    }

    /// How far every transcript read so far has been read, by path.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn transcript_offsets(&self) -> Result<HashMap<String, TranscriptOffset>, DbError> {
        Ok(transcript_offset::Entity::find()
            .all(&self.conn)
            .await?
            .into_iter()
            .map(|row| (row.path, offset_from_row(row.offset, row.line)))
            .collect())
    }

    /// How far the transcript at `path` has been read; none when it never was.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn transcript_offset(&self, path: &str) -> Result<Option<TranscriptOffset>, DbError> {
        Ok(transcript_offset::Entity::find_by_id(path)
            .one(&self.conn)
            .await?
            .map(|row| offset_from_row(row.offset, row.line)))
    }

    /// Indexes `docs`, read from the transcript at `path`, and saves that it is read up to
    /// `read`, in one transaction; `true` when a piece changed.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn read_transcript(
        &self,
        path: &str,
        read: TranscriptOffset,
        docs: &[NewDoc],
    ) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let mut changed = false;
        let mut invalidated = Vec::new();
        for new in docs {
            changed |= put(&txn, new, &mut invalidated).await?;
        }
        let row = transcript_offset::ActiveModel {
            path: Set(path.to_owned()),
            offset: Set(i64::try_from(read.offset).unwrap_or(i64::MAX)),
            line: Set(i64::try_from(read.line).unwrap_or(i64::MAX)),
        };
        transcript_offset::Entity::insert(row)
            .on_conflict(
                OnConflict::column(transcript_offset::Column::Path)
                    .update_columns([
                        transcript_offset::Column::Offset,
                        transcript_offset::Column::Line,
                    ])
                    .to_owned(),
            )
            .exec_without_returning(&txn)
            .await?;
        txn.commit().await?;
        self.delete_vectors_if_present(&invalidated).await?;
        Ok(changed)
    }

    /// Forgets the transcript at `path` (it got shorter: it was rewritten), and its pieces, so it
    /// is read again from the start.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn forget_transcript(&self, path: &str) -> Result<(), DbError> {
        let txn = begin_write(&self.conn).await?;
        let prefix = format!("{path}:");
        let (lower, upper) = ascii_prefix_bounds(path, b':');
        let rows = doc::Entity::find()
            .filter(doc::Column::Source.is_in([source::SESSION, source::SUMMARY]))
            .filter(doc::Column::Reference.gte(lower))
            .filter(doc::Column::Reference.lt(upper))
            .all(&txn)
            .await?;
        let gone: Vec<i64> = rows
            .into_iter()
            .filter(|row| row.reference.starts_with(&prefix))
            .map(|row| row.id)
            .collect();
        let invalidated = gone.clone();
        delete(&txn, gone).await?;
        transcript_offset::Entity::delete_by_id(path)
            .exec(&txn)
            .await?;
        txn.commit().await?;
        self.delete_vectors_if_present(&invalidated).await?;
        Ok(())
    }

    /// The pieces matching the full-text query `query` permitted by `scope`, filtered BEFORE
    /// `ORDER BY bm25 LIMIT ?` so out-of-scope docs never crowd out permitted matches.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] (a query FTS5 can't read among them), or
    /// [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn search_words(
        &self,
        query: &str,
        limit: u64,
        scope: &ReadableScope,
    ) -> Result<Vec<Doc>, DbError> {
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let statement = match scope {
            ReadableScope::Denied => return Ok(Vec::new()),
            ReadableScope::Space { space, .. } => Statement::from_sql_and_values(
                DbBackend::Sqlite,
                WORD_SEARCH_SPACE,
                [query.into(), space.get().into(), limit_i64.into()],
            ),
            ReadableScope::GuestRoom {
                room,
                agent_id,
                cutoff,
            } => {
                let prefix = format!("{}/", agent_id.facts_category());
                let prefix_len = i64::try_from(prefix.chars().count()).unwrap_or(i64::MAX);
                let (after_id, min_ts) = match cutoff {
                    None => (None, None),
                    Some(HistoryCutoff::AfterMessage(id)) => (Some(id.get()), None),
                    Some(HistoryCutoff::AtOrAfterTimestamp(ts)) => (None, Some(millis(*ts))),
                };
                Statement::from_sql_and_values(
                    DbBackend::Sqlite,
                    WORD_SEARCH_GUEST,
                    [
                        query.into(),
                        prefix_len.into(),
                        prefix.into(),
                        room.get().into(),
                        after_id.into(),
                        after_id.into(),
                        min_ts.into(),
                        min_ts.into(),
                        limit_i64.into(),
                    ],
                )
            }
        };
        doc::Entity::find()
            .from_raw_sql(statement)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// How many pieces hold `word` (a word of letters and digits only, searched as a quoted
    /// string, so nothing in it is read as syntax).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn word_count(&self, word: &str) -> Result<u64, DbError> {
        let quoted = format!("\"{}\"", word.replace('"', ""));
        let row = self
            .conn
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                WORD_COUNT,
                [quoted.into()],
            ))
            .await?;
        Ok(row
            .and_then(|row| row.try_get_by_index::<i64>(0).ok())
            .and_then(|n| u64::try_from(n).ok())
            .unwrap_or(0))
    }

    /// Deletes the pieces `ids` (their full-text entries and vectors go with them); how many
    /// there were.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_pieces(&self, ids: &[i64]) -> Result<u64, DbError> {
        let txn = begin_write(&self.conn).await?;
        let mut gone = 0;
        for chunk in ids.chunks(500) {
            gone += doc::Entity::delete_many()
                .filter(doc::Column::Id.is_in(chunk.iter().copied()))
                .exec(&txn)
                .await?
                .rows_affected;
        }
        txn.commit().await?;
        self.delete_vectors_if_present(ids).await?;
        Ok(gone)
    }

    /// The pieces with these ids that are still there, by id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn docs(&self, ids: &[i64]) -> Result<HashMap<i64, Doc>, DbError> {
        let mut found = HashMap::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            for row in doc::Entity::find()
                .filter(doc::Column::Id.is_in(chunk.iter().copied()))
                .all(&self.conn)
                .await?
            {
                let doc = from_row(row)?;
                found.insert(doc.id, doc);
            }
        }
        Ok(found)
    }

    /// How many pieces are indexed.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn count(&self) -> Result<u64, DbError> {
        Ok(doc::Entity::find().count(&self.conn).await?)
    }

    /// How many pieces of `kind` are indexed.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn count_of(&self, kind: &str) -> Result<u64, DbError> {
        Ok(doc::Entity::find()
            .filter(doc::Column::Source.eq(kind))
            .count(&self.conn)
            .await?)
    }

    /// At most `limit` pieces with no vector yet: the facts first, then the chat and tasks,
    /// then the summaries, then the rest; newest first within each.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn unembedded(&self, limit: u64) -> Result<Vec<Doc>, DbError> {
        let target = usize::try_from(limit).unwrap_or(usize::MAX);
        if target == 0 {
            return Ok(Vec::new());
        }
        let embedded = self.vector_ids().await?;
        let rows: Vec<(i64, String)> = doc::Entity::find()
            .select_only()
            .columns([doc::Column::Id, doc::Column::Source])
            .order_by_desc(doc::Column::Id)
            .into_tuple::<(i64, String)>()
            .all(&self.conn)
            .await?;

        let mut facts = Vec::new();
        let mut chat_and_task = Vec::new();
        let mut summaries = Vec::new();
        let mut other = Vec::new();

        for (id, kind) in rows {
            if embedded.contains(&id) {
                continue;
            }
            match kind.as_str() {
                source::FACT => {
                    facts.push(id);
                    if facts.len() >= target {
                        break;
                    }
                }
                source::CHAT | source::TASK => chat_and_task.push(id),
                source::SUMMARY => summaries.push(id),
                _ => other.push(id),
            }
        }

        let mut wanted = Vec::with_capacity(
            target.min(facts.len() + chat_and_task.len() + summaries.len() + other.len()),
        );
        for bucket in [facts, chat_and_task, summaries, other] {
            let left = target.saturating_sub(wanted.len());
            if left == 0 {
                break;
            }
            wanted.extend(bucket.into_iter().take(left));
        }

        let mut fetched = self.docs(&wanted).await?;
        Ok(wanted
            .into_iter()
            .filter_map(|id| fetched.remove(&id))
            .collect())
    }

    /// Stores these pieces' vectors with default unscoped [`VectorScope`] metadata.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn store_vectors(&self, vectors: &[(i64, Vec<f32>)]) -> Result<(), DbError> {
        self.store_vectors_with_encoding(vectors, DEFAULT_VECTOR_ENCODING)
            .await
    }

    /// Stores these pieces' vectors carrying `(space_id, room_id)` ownership tags for mandatory
    /// pre-top-k filtering.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn store_scoped_vectors(
        &self,
        vectors: &[(i64, VectorScope, Vec<f32>)],
    ) -> Result<(), DbError> {
        self.store_scoped_vectors_with_encoding(vectors, DEFAULT_VECTOR_ENCODING)
            .await
    }

    /// Stores these pieces' vectors encoded as `encoding`, in place of any they had. A piece gone
    /// since is skipped.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn store_vectors_with_encoding(
        &self,
        vectors: &[(i64, Vec<f32>)],
        encoding: VectorEncoding,
    ) -> Result<(), DbError> {
        let scoped: Vec<(i64, VectorScope, Vec<f32>)> = vectors
            .iter()
            .map(|(id, vec)| (*id, VectorScope::default(), vec.clone()))
            .collect();
        self.store_scoped_vectors_with_encoding(&scoped, encoding)
            .await
    }

    /// Stores scoped `(id, scope, vector)` entries encoded as `encoding` into sidecar `vecs.db`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn store_scoped_vectors_with_encoding(
        &self,
        vectors: &[(i64, VectorScope, Vec<f32>)],
        encoding: VectorEncoding,
    ) -> Result<(), DbError> {
        if vectors.is_empty() {
            return Ok(());
        }
        let mut live_ids = HashSet::with_capacity(vectors.len());
        let ids: Vec<i64> = vectors.iter().map(|(id, _, _)| *id).collect();
        for chunk in ids.chunks(500) {
            for id in doc::Entity::find()
                .select_only()
                .column(doc::Column::Id)
                .filter(doc::Column::Id.is_in(chunk.iter().copied()))
                .into_tuple::<i64>()
                .all(&self.conn)
                .await?
            {
                live_ids.insert(id);
            }
        }
        let encoded: Vec<(i64, VectorScope, Vec<u8>)> = vectors
            .iter()
            .filter(|(id, _, _)| live_ids.contains(id))
            .map(|(id, scope, vector)| (*id, *scope, encode_vector_blob(vector, encoding)))
            .collect();
        if encoded.is_empty() {
            return Ok(());
        }
        self.vecs
            .get_or_open()
            .await?
            .upsert_scoped_blobs(&encoded)
            .await
    }

    /// Every vector, by piece id (in id order), decoded to `f32`.
    ///
    /// Reads from sidecar `vecs.db` when present; otherwise falls back read-only to legacy
    /// `main.vecs`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn vectors(&self) -> Result<Vec<(i64, Vec<f32>)>, DbError> {
        if self.vecs.exists_or_initialized() {
            self.vecs.get_or_open().await?.load_all_f32().await
        } else {
            vectors::load_all_f32_from_conn(&self.conn).await
        }
    }

    /// Loads every vector directly into a flat quantized [`Vectors`] block without per-row
    /// `Vec<f32>` allocations for `Int8` blobs.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn load_vectors_block(&self) -> Result<Vectors, DbError> {
        if self.vecs.exists_or_initialized() {
            self.vecs.get_or_open().await?.load_vectors_block().await
        } else {
            vectors::load_vectors_block_from_conn(&self.conn).await
        }
    }

    /// Drops every vector (another model makes them now) from both sidecar `vecs.db` and any
    /// remaining legacy `main.vecs` rows.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn drop_vectors(&self) -> Result<(), DbError> {
        if self.vecs.exists_or_initialized() {
            self.vecs.get_or_open().await?.delete_all().await?;
        }
        if vectors::has_legacy_vecs(&self.conn).await? {
            let txn = begin_write(&self.conn).await?;
            doc_vector::Entity::delete_many().exec(&txn).await?;
            txn.commit().await?;
        }
        Ok(())
    }

    /// Sets the mark `key` to `value`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set_mark(&self, key: &str, value: &str) -> Result<(), DbError> {
        set_mark(&self.conn, key, value).await
    }

    /// The ids of the pieces that have a vector.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn vector_ids(&self) -> Result<HashSet<i64>, DbError> {
        if self.vecs.exists_or_initialized() {
            self.vecs.get_or_open().await?.vector_ids().await
        } else {
            Ok(doc_vector::Entity::find()
                .select_only()
                .column(doc_vector::Column::Id)
                .into_tuple::<i64>()
                .all(&self.conn)
                .await?
                .into_iter()
                .collect())
        }
    }

    /// Migrates any legacy `main.vecs` rows into sidecar `vecs.db` using
    /// [`DEFAULT_VECTOR_ENCODING`].
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::CopyMismatch`].
    pub async fn migrate_legacy_vecs(&self) -> Result<VecMigrationReport, DbError> {
        self.migrate_legacy_vecs_with_encoding(DEFAULT_VECTOR_ENCODING)
            .await
    }

    /// Migrates any legacy `main.vecs` rows into sidecar `vecs.db` encoded as `encoding`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::CopyMismatch`].
    pub async fn migrate_legacy_vecs_with_encoding(
        &self,
        encoding: VectorEncoding,
    ) -> Result<VecMigrationReport, DbError> {
        if !vectors::has_legacy_vecs(&self.conn).await? {
            return Ok(VecMigrationReport::default());
        }
        let vecs_db = self.vecs.get_or_open().await?;
        vectors::migrate_legacy_vecs(&self.conn, vecs_db, encoding).await
    }

    /// Deletes any vectors in sidecar `vecs.db` whose `id` no longer exists in `main.docs`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn prune_orphaned_vectors(&self) -> Result<u64, DbError> {
        if !self.vecs.exists_or_initialized() {
            return Ok(0);
        }
        let vecs_db = self.vecs.get_or_open().await?;
        let sidecar_ids = vecs_db.vector_ids().await?;
        if sidecar_ids.is_empty() {
            return Ok(0);
        }
        let live_ids: HashSet<i64> = doc::Entity::find()
            .select_only()
            .column(doc::Column::Id)
            .into_tuple::<i64>()
            .all(&self.conn)
            .await?
            .into_iter()
            .collect();
        let orphans: Vec<i64> = sidecar_ids
            .into_iter()
            .filter(|id| !live_ids.contains(id))
            .collect();
        vecs_db.delete_ids(&orphans).await
    }

    /// Reclaims freed pages inside sidecar `vecs.db` (if present or initialized).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn vacuum_vectors(&self) -> Result<(), DbError> {
        if self.vecs.exists_or_initialized() {
            self.vecs.get_or_open().await?.vacuum().await?;
        }
        Ok(())
    }

    async fn delete_vectors_if_present(&self, ids: &[i64]) -> Result<(), DbError> {
        if ids.is_empty() || !self.vecs.exists_or_initialized() {
            return Ok(());
        }
        self.vecs.get_or_open().await?.delete_ids(ids).await?;
        Ok(())
    }
}

/// Computes a SHA-256 hash of `text` with runs of ASCII/Unicode whitespace collapsed to a single
/// space, avoiding intermediate string allocation.
fn normalized_text_hash(text: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for (idx, word) in text.split_whitespace().enumerate() {
        if idx > 0 {
            hasher.update(b" ");
        }
        hasher.update(word.as_bytes());
    }
    hasher.finalize().into()
}

/// Strips a trailing ` (<status>)` suffix from a task summary title when `<status>` is a valid
/// [`Status`] label, so status-only changes do not trigger a redundant re-embed.
fn strip_task_status_suffix(title: &str) -> &str {
    if let Some((prefix, rest)) = title.rsplit_once(" (")
        && let Some(status) = rest.strip_suffix(')')
        && Status::parse(status).is_some()
    {
        return prefix;
    }
    title
}

/// Builds half-open UTF-8/BINARY-collated B-tree range bounds `[base + sep, base + (sep + 1))`
/// for an ASCII separator byte so SQLite uses `docs_source_reference` instead of a `LIKE` scan.
fn ascii_prefix_bounds(base: &str, sep: u8) -> (String, String) {
    let mut lower = String::with_capacity(base.len() + 1);
    lower.push_str(base);
    lower.push(char::from(sep));
    let mut upper = String::with_capacity(base.len() + 1);
    upper.push_str(base);
    upper.push(char::from(sep + 1));
    (lower, upper)
}

/// Loads normalized-text hashes for existing history chunks belonging to `task_key` via a B-tree
/// range scan on `docs_source_reference` (`['<task_key>@', '<task_key>A')`).
async fn existing_task_line_hashes(
    conn: &impl ConnectionTrait,
    task_key: &str,
) -> Result<HashSet<[u8; 32]>, DbError> {
    let lower = format!("{task_key}@");
    let upper = format!("{task_key}A");
    let texts: Vec<String> = doc::Entity::find()
        .select_only()
        .column(doc::Column::Text)
        .filter(doc::Column::Source.eq(source::TASK))
        .filter(doc::Column::Reference.gte(lower))
        .filter(doc::Column::Reference.lt(upper))
        .into_tuple::<String>()
        .all(conn)
        .await?;
    Ok(texts
        .into_iter()
        .map(|text| normalized_text_hash(&text))
        .collect())
}

/// Indexes `new` in pieces: each new or changed piece written, and the pieces of a longer
/// version of it dropped. Appends updated or deleted piece ids to `invalidated` so sidecar
/// vectors are removed after commit. `true` when anything changed.
async fn put(
    conn: &impl ConnectionTrait,
    new: &NewDoc,
    invalidated: &mut Vec<i64>,
) -> Result<bool, DbError> {
    let parts = pieces(&new.text);
    let mut changed = false;
    let is_task = new.source == source::TASK;
    let task_line_key = if is_task {
        new.reference.split_once('@').map(|(key, _)| key)
    } else {
        None
    };
    let mut seen_task_hashes: Option<HashSet<[u8; 32]>> = None;

    for (n, text) in parts.iter().enumerate() {
        let reference = piece_reference(&new.reference, n);
        let found = doc::Entity::find()
            .filter(doc::Column::Source.eq(new.source.as_str()))
            .filter(doc::Column::Reference.eq(reference.as_str()))
            .one(conn)
            .await?;
        match found {
            Some(row) if row.text == *text && row.title == new.title => {}
            Some(row)
                if is_task
                    && normalized_text_hash(&row.text) == normalized_text_hash(text)
                    && if task_line_key.is_some() {
                        row.title == new.title
                    } else {
                        strip_task_status_suffix(&row.title).trim()
                            == strip_task_status_suffix(&new.title).trim()
                    } => {}
            Some(row) => {
                let row_id = row.id;
                let mut change: doc::ActiveModel = row.into();
                change.at = Set(new.at.map(millis));
                change.title = Set(new.title.clone());
                change.text = Set(text.clone());
                change.place = Set(new.place.clone());
                change.update(conn).await?;
                invalidated.push(row_id);
                changed = true;
            }
            None => {
                if let Some(task_key) = task_line_key {
                    let hashes = match seen_task_hashes.as_mut() {
                        Some(set) => set,
                        None => seen_task_hashes
                            .insert(existing_task_line_hashes(conn, task_key).await?),
                    };
                    if !hashes.insert(normalized_text_hash(text)) {
                        continue;
                    }
                }
                doc::ActiveModel {
                    source: Set(new.source.clone()),
                    reference: Set(reference),
                    at: Set(new.at.map(millis)),
                    title: Set(new.title.clone()),
                    text: Set(text.clone()),
                    place: Set(new.place.clone()),
                    ..Default::default()
                }
                .insert(conn)
                .await?;
                changed = true;
            }
        }
    }
    // A text that got shorter leaves no old pieces behind.
    let (lower, upper) = ascii_prefix_bounds(&new.reference, b'#');
    let later = doc::Entity::find()
        .filter(doc::Column::Source.eq(new.source.as_str()))
        .filter(doc::Column::Reference.gte(lower))
        .filter(doc::Column::Reference.lt(upper))
        .all(conn)
        .await?;
    let gone: Vec<i64> = later
        .into_iter()
        .filter(|row| {
            piece_number(&new.reference, &row.reference).is_some_and(|n| n >= parts.len())
        })
        .map(|row| row.id)
        .collect();
    invalidated.extend(gone.iter().copied());
    Ok(delete(conn, gone).await? || changed)
}

/// Deletes the pieces `ids` (their full-text entries and vectors go with them); `true` when
/// there were any.
async fn delete(conn: &impl ConnectionTrait, ids: Vec<i64>) -> Result<bool, DbError> {
    if ids.is_empty() {
        return Ok(false);
    }
    for chunk in ids.chunks(500) {
        doc::Entity::delete_many()
            .filter(doc::Column::Id.is_in(chunk.iter().copied()))
            .exec(conn)
            .await?;
    }
    Ok(true)
}

async fn set_mark(conn: &impl ConnectionTrait, key: &str, value: &str) -> Result<(), DbError> {
    mark::Entity::insert(mark::ActiveModel {
        key: Set(key.to_owned()),
        value: Set(value.to_owned()),
    })
    .on_conflict(
        OnConflict::column(mark::Column::Key)
            .update_column(mark::Column::Value)
            .to_owned(),
    )
    .exec_without_returning(conn)
    .await?;
    Ok(())
}

fn offset_from_row(offset: i64, line: i64) -> TranscriptOffset {
    TranscriptOffset {
        offset: u64::try_from(offset).unwrap_or_default(),
        line: u64::try_from(line).unwrap_or_default(),
    }
}

fn from_row(row: doc::Model) -> Result<Doc, DbError> {
    Ok(Doc {
        id: row.id,
        at: row.at.map(instant).transpose()?,
        source: row.source,
        reference: row.reference,
        title: row.title,
        text: row.text,
        place: row.place,
    })
}

#[cfg(test)]
mod tests {
    use sea_orm::QueryTrait as _;

    use super::*;
    use crate::{Database, DatabaseUrl};

    #[tokio::test]
    async fn prefix_range_queries_use_docs_source_reference_index() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("recall-plan.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();

        let (put_lo, put_hi) = ascii_prefix_bounds("msg:1", b'#');
        let put_sql = doc::Entity::find()
            .filter(doc::Column::Source.eq(source::NOTE))
            .filter(doc::Column::Reference.gte(put_lo))
            .filter(doc::Column::Reference.lt(put_hi))
            .build(DbBackend::Sqlite);
        let put_plan: Vec<String> = db
            .conn
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                format!("EXPLAIN QUERY PLAN {}", put_sql.sql),
                put_sql.values.map_or_else(Vec::new, |v| v.0),
            ))
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.try_get_by_index::<String>(3).unwrap())
            .collect();
        let put_joined = put_plan.join(" | ");
        assert!(
            put_joined.contains("SEARCH docs USING")
                && put_joined.contains("docs_source_reference"),
            "put plan must use docs_source_reference index: {put_joined}"
        );
        assert!(
            !put_joined.contains("SCAN docs"),
            "put plan must not scan docs: {put_joined}"
        );

        let (tr_lo, tr_hi) = ascii_prefix_bounds("path/to/جلسة", b':');
        let tr_sql = doc::Entity::find()
            .filter(doc::Column::Source.is_in([source::SESSION, source::SUMMARY]))
            .filter(doc::Column::Reference.gte(tr_lo))
            .filter(doc::Column::Reference.lt(tr_hi))
            .build(DbBackend::Sqlite);
        let tr_plan: Vec<String> = db
            .conn
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                format!("EXPLAIN QUERY PLAN {}", tr_sql.sql),
                tr_sql.values.map_or_else(Vec::new, |v| v.0),
            ))
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.try_get_by_index::<String>(3).unwrap())
            .collect();
        let tr_joined = tr_plan.join(" | ");
        assert!(
            tr_joined.contains("SEARCH docs USING") && tr_joined.contains("docs_source_reference"),
            "forget_transcript plan must use docs_source_reference index: {tr_joined}"
        );
        assert!(
            !tr_joined.contains("SCAN docs"),
            "forget_transcript plan must not scan docs: {tr_joined}"
        );

        // Behavioral boundary check: ':' (0x3A) matches, ';' (0x3B) does not.
        let keep = NewDoc {
            source: source::SESSION.to_owned(),
            reference: "transcript/جلسة;1".to_owned(),
            at: None,
            title: "Keep".to_owned(),
            text: "should stay".to_owned(),
            place: String::new(),
        };
        let drop_doc = NewDoc {
            source: source::SESSION.to_owned(),
            reference: "transcript/جلسة:0".to_owned(),
            at: None,
            title: "Drop".to_owned(),
            text: "should be forgotten".to_owned(),
            place: String::new(),
        };
        let mut invalidated = Vec::new();
        put(&db.conn, &keep, &mut invalidated).await.unwrap();
        put(&db.conn, &drop_doc, &mut invalidated).await.unwrap();
        db.recall()
            .forget_transcript("transcript/جلسة")
            .await
            .unwrap();
        let remaining: Vec<String> = doc::Entity::find()
            .select_only()
            .column(doc::Column::Reference)
            .into_tuple()
            .all(&db.conn)
            .await
            .unwrap();
        assert_eq!(remaining, vec!["transcript/جلسة;1".to_owned()]);

        db.close().await.unwrap();
    }
}
