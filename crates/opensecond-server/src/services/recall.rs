//! Recall: one search over everything the assistant has seen (`opensecond_core::memory::recall`),
//! so what never became a fact can still be found, in other words than the ones used then.
//!
//! Indexed: the chat with the assistant (new messages only), the owner's quick notes and the
//! assistant's diary, the facts (both whole each time, so an edit or a deletion shows), and,
//! when a folder of agent transcripts is configured, what was said in those sessions and their
//! compaction summaries ([`super::transcripts`]). Two searches are fused: words (SQLite FTS5,
//! BM25) and meaning (the nearest vectors of an outside embedding model, behind [`Embedder`]).
//! Without a model it searches by words alone. ADR 0016 has the reasons.
//!
//! The index is brought up to date every minute ([`RecallService::keep_indexing`]): the chat,
//! notes and facts, the transcripts that grew (each read at most 64 MiB a minute, in 8 MiB
//! slices, whole lines only), and the vectors of the pieces that changed. A search first
//! indexes the chat, notes and facts up to that moment.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use futures_util::future::BoxFuture;
use jiff::tz::TimeZone;
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::forget::Tombstone;
use opensecond_core::memory::recall::{
    Doc, EACH, Filter, Found, NewDoc, Vectors, embed_query, embed_text, match_query, normalised,
    query_words, source,
};
use opensecond_core::task::TaskId;
use opensecond_core::{Clock, MessageId, RoomId, SpaceId};
use opensecond_db::{
    ConversationStore, DbError, IndexBatch, NoteStore, RecallStore, ScopeStore, TranscriptOffset,
};
use opensecond_plugin_memory::MemoryPlugin;
use opensecond_plugin_memory::profile::chat_message_id;
use opensecond_plugin_memory::recall::{
    admit_docs, build_chat_doc, build_fact_doc, build_note_doc, build_task_doc,
    build_task_line_doc, build_voice_doc, classify_forget_words, filter_saying_docs,
    fuse_and_dedup, rank_and_dedup,
};
use opensecond_plugin_sdk::{EpisodeHit, EpisodeQuery, EpisodeSearch, RecallIndexStats};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
use tokio_util::sync::CancellationToken;

use super::facts::{FactError, FactService};
use super::transcripts::{Role, may_say, place, said};
use crate::http::read_body;

/// How often the index is brought up to date.
pub const RECALL_EVERY: Duration = Duration::from_secs(60);

/// The mark under which the chat is indexed: the last message's id.
const CHAT_MARK: &str = "chat";
/// How far the tasks are indexed: the last change.
const TASKS_MARK: &str = "issues";
/// How far the tasks' history is indexed: its last line.
const LINES_MARK: &str = "events";
/// How far the voice notes are indexed: the last one transcribed.
const VOICE_MARK: &str = "voice";
/// Which model made the vectors, and their length (`<model> <dimension>`): vectors of another
/// model are not comparable, so a change embeds every piece again.
pub const EMBED_MARK: &str = "embed_model";

/// The folder an agent session keeps its sub-agents' transcripts in: workers' chatter, not
/// what the owner said, so it is not indexed.
const SUBAGENTS: &str = "subagents";

/// How many of the meaning search's nearest are read before the filters.
const NEAR_CANDIDATES: usize = 200;

/// Embedding batches between two new vector snapshots while a lot is embedded.
const SNAPSHOT_EVERY: usize = 64;

/// Messages indexed per transaction.
const CHAT_BATCH: u64 = 500;

/// A transcript is read in slices this big.
pub const SLICE_BYTES: usize = 8 << 20;

/// At most this much of one transcript is read per pass.
pub const MAX_PER_PASS: u64 = 64 << 20;

/// Pieces embedded per call to the model.
const EMBED_BATCH: u64 = 32;

/// The longest embeddings answer read: a batch's vectors take a few megabytes at most.
const ANSWER_LIMIT: usize = 64 << 20;

/// How many of the word search's best are read before the filters.
const WORD_CANDIDATES: u64 = 200;

/// An outside embedding model: a vector for each text, in order. A fake answers in tests.
pub trait Embedder: fmt::Debug + Send + Sync {
    /// The texts' vectors, in order (not yet normalised).
    fn embed<'a>(&'a self, texts: &'a [String])
    -> BoxFuture<'a, Result<Vec<Vec<f32>>, EmbedError>>;

    /// Which model it is, as kept with the vectors it made ([`EMBED_MARK`]).
    fn name(&self) -> String {
        "unnamed".to_owned()
    }
}

/// Why the model gave no vectors.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EmbedError {
    /// No model is configured.
    #[error("no embedding model is configured")]
    NotConfigured,
    /// The model could not be reached.
    #[error("the embedding model could not be reached")]
    Unreachable(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The model's answer was not vectors for the texts.
    #[error("the embedding model answered something else: {0}")]
    Answer(String),
}

/// No model: recall searches by words alone.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoEmbedder;

impl Embedder for NoEmbedder {
    fn embed<'a>(
        &'a self,
        _texts: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<Vec<f32>>, EmbedError>> {
        Box::pin(async { Err(EmbedError::NotConfigured) })
    }
}

/// A model behind an OpenAI-style embeddings endpoint (`POST <url>/v1/embeddings` with
/// `{ input: [...], model? }`, answering `{ data: [{ embedding: [...] }, ...] }`), such as a
/// local llama.cpp or Ollama server.
pub struct HttpEmbedder {
    client: reqwest::Client,
    url: String,
    model: Option<String>,
}

impl fmt::Debug for HttpEmbedder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpEmbedder")
            .field("url", &self.url)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

impl HttpEmbedder {
    /// The model at `url` (`http://127.0.0.1:8795`), asked for `model` when given, reached
    /// with `client`.
    #[must_use]
    pub fn new(client: reqwest::Client, url: &str, model: Option<String>) -> Self {
        Self {
            client,
            url: url.trim_end_matches('/').to_owned(),
            model,
        }
    }
}

impl Embedder for HttpEmbedder {
    fn name(&self) -> String {
        self.model.clone().unwrap_or_else(|| self.url.clone())
    }

    fn embed<'a>(
        &'a self,
        texts: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<Vec<f32>>, EmbedError>> {
        Box::pin(async move {
            let mut body = json!({ "input": texts });
            if let Some(model) = &self.model {
                body["model"] = Value::from(model.as_str());
            }
            let response = self
                .client
                .post(format!("{}/v1/embeddings", self.url))
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.to_string())
                .timeout(Duration::from_secs(120))
                .send()
                .await
                .map_err(|error| EmbedError::Unreachable(Box::new(error)))?;
            let status = response.status();
            let body = read_body(response, ANSWER_LIMIT)
                .await
                .map_err(|error| EmbedError::Unreachable(Box::new(error)))?;
            if !status.is_success() {
                return Err(EmbedError::Answer(status.to_string()));
            }
            if body.cut {
                return Err(EmbedError::Answer("an answer over 64 MiB".to_owned()));
            }
            let answer: Value = serde_json::from_slice(&body.bytes)
                .map_err(|error| EmbedError::Answer(error.to_string()))?;
            vectors_of(&answer, texts.len())
        })
    }
}

/// The vectors in an embeddings answer, one per text.
fn vectors_of(answer: &Value, count: usize) -> Result<Vec<Vec<f32>>, EmbedError> {
    let data = answer
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| EmbedError::Answer("no data".to_owned()))?;
    let vectors: Vec<Vec<f32>> = data
        .iter()
        .map(|item| {
            item.get("embedding")
                .and_then(Value::as_array)
                .map_or_default(|parts| {
                    parts
                        .iter()
                        .map(|part| {
                            #[expect(
                                clippy::cast_possible_truncation,
                                reason = "embeddings are f32s sent as JSON numbers"
                            )]
                            let part = part.as_f64().unwrap_or(0.0) as f32;
                            part
                        })
                        .collect()
                })
        })
        .collect();
    if vectors.len() == count {
        Ok(vectors)
    } else {
        Err(EmbedError::Answer(format!(
            "{} vectors for {count} texts",
            vectors.len()
        )))
    }
}

/// Why recall could not index or search.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RecallError {
    /// The database failed.
    #[error(transparent)]
    Database(#[from] DbError),
    /// The facts could not be read.
    #[error(transparent)]
    Facts(#[from] FactError),
    /// A transcript could not be read.
    #[error("a transcript could not be read")]
    Transcript(#[source] std::io::Error),
}

/// What recall is built from.
#[derive(Clone, Debug)]
pub struct RecallParts {
    /// The index.
    pub store: RecallStore,
    /// The chat, read back.
    pub conversation: ConversationStore,
    /// The notes.
    pub notes: NoteStore,
    /// The facts.
    pub facts: FactService,
    /// The tasks and their history, indexed as `task`.
    pub tasks: opensecond_db::TaskStore,
    /// The voice notes people sent, indexed as `voice` once transcribed.
    pub voice: opensecond_db::VoiceNoteStore,
    /// The embedding model.
    pub embedder: Arc<dyn Embedder>,
    /// The folder of agent transcripts (`.jsonl` files, in folders of their own), if any.
    pub transcripts: Option<PathBuf>,
    /// The time zone the notes' times are shown in.
    pub zone: TimeZone,
}

/// Indexes and searches everything said.
#[derive(Clone, Debug)]
pub struct RecallService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    parts: RecallParts,
    /// One indexing pass at a time.
    syncing: tokio::sync::Mutex<()>,
    /// Every vector, once loaded: a snapshot a search scores while a new one is made.
    vectors: RwLock<Option<Arc<Vectors>>>,
    /// A piece changed since the vectors were last brought up to date.
    changed: AtomicBool,
    /// What the owner forgot: a new piece that says it again is not indexed.
    tombstones: Mutex<Arc<Vec<Tombstone>>>,
    /// The embedding model was checked against the one that made the vectors kept.
    model_checked: AtomicBool,
    /// The facts' and notes' stamps when they were last indexed: unchanged, they are not
    /// read again and the index is not written.
    indexed_stamp: Mutex<Option<String>>,
    /// Attached `MemoryPlugin` notified when searches execute.
    memory: OnceLock<MemoryPlugin>,
    /// The clock recency is seen from (the system's when none is attached).
    clock: OnceLock<Arc<dyn Clock>>,
    /// Scope store used to enforce ADR 0045 Space partition filtering.
    scopes: OnceLock<ScopeStore>,
}

impl RecallService {
    /// Recall over `parts`.
    #[must_use]
    pub fn new(parts: RecallParts) -> Self {
        Self {
            inner: Arc::new(Inner {
                parts,
                syncing: tokio::sync::Mutex::new(()),
                vectors: RwLock::new(None),
                changed: AtomicBool::new(true),
                tombstones: Mutex::new(Arc::new(Vec::new())),
                model_checked: AtomicBool::new(false),
                indexed_stamp: Mutex::new(None),
                memory: OnceLock::new(),
                clock: OnceLock::new(),
                scopes: OnceLock::new(),
            }),
        }
    }

    /// Sees how recent a piece is from `clock`.
    #[must_use]
    pub fn with_clock(self, clock: Arc<dyn Clock>) -> Self {
        drop(self.inner.clock.set(clock));
        self
    }

    /// Attaches [`ScopeStore`] so searches can enforce ADR 0045 Space isolation.
    #[must_use]
    pub fn with_scopes(self, scopes: ScopeStore) -> Self {
        drop(self.inner.scopes.set(scopes));
        self
    }

    /// Now, as recency is seen from.
    fn now(&self) -> jiff::Timestamp {
        self.inner
            .clock
            .get()
            .map_or_else(jiff::Timestamp::now, |clock| clock.now())
    }

    /// The room (and its name now) each chat piece of `docs` was said in, by piece id.
    async fn rooms_of<'a>(
        &self,
        docs: impl IntoIterator<Item = &'a Doc>,
    ) -> Result<HashMap<i64, (RoomId, String)>, RecallError> {
        let chat: Vec<(i64, MessageId)> = docs
            .into_iter()
            .filter(|doc| doc.source == source::CHAT)
            .filter_map(|doc| {
                chat_message_id(&doc.reference).map(|id| (doc.id, MessageId::new(id)))
            })
            .collect();
        if chat.is_empty() {
            return Ok(HashMap::new());
        }
        let messages: Vec<MessageId> = chat.iter().map(|(_, message)| *message).collect();
        let rooms = self.inner.parts.conversation.rooms_of(&messages).await?;
        Ok(chat
            .into_iter()
            .filter_map(|(doc, message)| rooms.get(&message).cloned().map(|room| (doc, room)))
            .collect())
    }

    /// `docs`, each passing `filter` for its room, ADR 0045 Space partition, and sensitive-fact
    /// exclusion, in order.
    #[expect(
        clippy::too_many_lines,
        reason = "filters room, Space partition, and sensitive facts in one pass"
    )]
    async fn in_room(&self, docs: Vec<Doc>, filter: &Filter) -> Result<Vec<Doc>, RecallError> {
        if filter.room.is_none() && filter.space.is_none() && !filter.exclude_sensitive_facts {
            return Ok(docs);
        }
        let needs_rooms = filter.room.is_some()
            || (filter.space.is_some() && docs.iter().any(|doc| doc.source == source::CHAT));
        let rooms = if needs_rooms {
            self.rooms_of(&docs).await?
        } else {
            HashMap::new()
        };

        let Some(target_space) = filter.space else {
            let safe_facts: Option<HashSet<String>> = if filter.exclude_sensitive_facts
                && docs.iter().any(|d| d.source == source::FACT)
            {
                Some(
                    self.inner
                        .parts
                        .facts
                        .facts(None)
                        .await?
                        .into_iter()
                        .filter(opensecond_core::memory::external::is_external_readable_fact)
                        .map(|f| f.id)
                        .collect(),
                )
            } else {
                None
            };
            return Ok(docs
                .into_iter()
                .filter(|doc| {
                    filter.keeps_in(doc, rooms.get(&doc.id).map(|(room, _)| *room))
                        && (doc.source != source::FACT
                            || safe_facts.as_ref().is_none_or(|set| {
                                set.contains(opensecond_core::memory::recall::base_reference(
                                    &doc.reference,
                                ))
                            }))
                })
                .collect());
        };

        let room_spaces: HashMap<RoomId, SpaceId> = if let Some(scopes) = self.inner.scopes.get()
            && docs.iter().any(|d| d.source == source::CHAT)
        {
            scopes
                .all_meta()
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|m| (m.room, m.space))
                .collect()
        } else {
            HashMap::new()
        };

        let visible_facts: Option<HashSet<String>> =
            if docs.iter().any(|d| d.source == source::FACT) {
                Some(
                    self.inner
                        .parts
                        .facts
                        .facts_in_space(None, Some(target_space))
                        .await?
                        .into_iter()
                        .filter(|f| {
                            !filter.exclude_sensitive_facts
                                || opensecond_core::memory::external::is_external_readable_fact(f)
                        })
                        .map(|f| f.id)
                        .collect(),
                )
            } else {
                None
            };

        let mut out = Vec::with_capacity(docs.len());
        for doc in docs {
            if !filter.keeps_in(&doc, rooms.get(&doc.id).map(|(room, _)| *room)) {
                continue;
            }
            let space_ok = match doc.source.as_str() {
                source::FACT => visible_facts.as_ref().is_some_and(|set| {
                    set.contains(opensecond_core::memory::recall::base_reference(
                        &doc.reference,
                    ))
                }),
                source::CHAT => {
                    let hit_space = rooms.get(&doc.id).map_or(SpaceId::PERSONAL, |(r, _)| {
                        room_spaces.get(r).copied().unwrap_or(SpaceId::PERSONAL)
                    });
                    hit_space == target_space
                }
                source::TASK => {
                    let task_id = doc
                        .reference
                        .split('@')
                        .next()
                        .and_then(|k| k.split_once('-'))
                        .and_then(|(_, n)| n.parse::<i64>().ok())
                        .filter(|&id| id > 0)
                        .map(TaskId::new);
                    let hit_space = match task_id {
                        Some(id) => self
                            .inner
                            .parts
                            .tasks
                            .get(id)
                            .await
                            .ok()
                            .flatten()
                            .and_then(|t| t.space)
                            .unwrap_or(SpaceId::PERSONAL),
                        None => SpaceId::PERSONAL,
                    };
                    hit_space == target_space
                }
                _ => target_space == SpaceId::PERSONAL,
            };
            if space_ok {
                out.push(doc);
            }
        }
        Ok(out)
    }

    /// Binds [`MemoryPlugin`] so searches update plugin telemetry.
    pub fn use_memory(&self, memory: MemoryPlugin) {
        drop(self.inner.memory.set(memory));
    }

    /// Builder helper binding [`MemoryPlugin`] to this [`RecallService`].
    #[must_use]
    pub fn with_memory(self, memory: MemoryPlugin) -> Self {
        self.use_memory(memory);
        self
    }

    /// Captures live recall index statistics for `MemoryPlugin::summary`.
    ///
    /// # Errors
    ///
    /// [`RecallError::Database`].
    pub async fn stats(&self) -> Result<RecallIndexStats, RecallError> {
        let indexed_docs = self.store().count().await?;
        let embedded_docs = match self.snapshot() {
            Some(vectors) => vectors.len(),
            None => self.store().vector_ids().await?.len(),
        };
        let embed_model = self.store().mark(EMBED_MARK).await?;
        let has_embedder = self.inner.parts.embedder.name() != "unnamed";
        Ok(RecallIndexStats {
            indexed_docs,
            embedded_docs,
            has_embedder,
            embed_model,
        })
    }

    fn store(&self) -> &RecallStore {
        &self.inner.parts.store
    }

    /// Indexes the chat (its new messages), the notes and the facts up to now.
    ///
    /// # Errors
    ///
    /// [`RecallError`].
    pub async fn sync(&self) -> Result<(), RecallError> {
        let _one = self.inner.syncing.lock().await;
        self.read_tombstones().await?;
        self.sync_chat().await?;
        self.sync_tasks().await?;
        self.sync_task_lines().await?;
        self.sync_voice().await?;
        let parts = &self.inner.parts;
        // Read before what it stamps, so a change made while they are read shows next pass.
        let stamp = format!(
            "{} | {}",
            parts.facts.stamp().await?,
            parts.notes.stamp().await?
        );
        if self
            .inner
            .indexed_stamp
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_deref()
            == Some(stamp.as_str())
        {
            return Ok(());
        }
        let notes = parts.notes.list(None, None).await?;
        let mut docs = Vec::with_capacity(notes.len());
        let mut kept = HashSet::new();
        for note in notes {
            let reference = format!("note:{}", note.uid);
            kept.insert(reference);
            docs.push(build_note_doc(
                &note.uid,
                note.who,
                &note.day,
                note.at,
                note.text,
                &parts.zone,
            ));
        }
        let mut docs = self.admit(docs);
        let facts = parts.facts.facts(None).await?;
        let mut fact_ids = HashSet::new();
        for fact in facts {
            fact_ids.insert(fact.id.clone());
            docs.push(build_fact_doc(fact));
        }
        let batch = IndexBatch {
            docs,
            only: vec![
                (source::NOTE.to_owned(), kept),
                (source::FACT.to_owned(), fact_ids),
            ],
            marks: Vec::new(),
        };
        if self.store().index(&batch).await? {
            self.inner.changed.store(true, Ordering::Release);
        }
        *self
            .inner
            .indexed_stamp
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(stamp);
        Ok(())
    }

    /// The instant mark `key` holds, if it holds one.
    async fn instant_mark(&self, key: &str) -> Result<Option<jiff::Timestamp>, RecallError> {
        Ok(self
            .store()
            .mark(key)
            .await?
            .and_then(|mark| mark.parse::<jiff::Timestamp>().ok()))
    }

    /// Reads what the owner forgot, for the pass about to run.
    async fn read_tombstones(&self) -> Result<(), RecallError> {
        let read = self.inner.parts.facts.tombstones().await?;
        *self
            .inner
            .tombstones
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(read);
        Ok(())
    }

    /// `docs` without those that say again what the owner forgot.
    fn admit(&self, docs: Vec<NewDoc>) -> Vec<NewDoc> {
        let tombstones = Arc::clone(
            &self
                .inner
                .tombstones
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        admit_docs(docs, &tombstones)
    }

    /// Indexes `docs`, and moves mark `key` to `mark`.
    async fn put(&self, docs: Vec<NewDoc>, key: &str, mark: String) -> Result<(), RecallError> {
        let batch = IndexBatch {
            docs: self.admit(docs),
            only: Vec::new(),
            marks: vec![(key.to_owned(), mark)],
        };
        if self.store().index(&batch).await? {
            self.inner.changed.store(true, Ordering::Release);
        }
        Ok(())
    }

    /// Indexes the tasks changed since they were last indexed: each one's title, status and
    /// brief, as `task`.
    async fn sync_tasks(&self) -> Result<(), RecallError> {
        loop {
            let after = self.instant_mark(TASKS_MARK).await?;
            let tasks = self
                .inner
                .parts
                .tasks
                .changed_after(after, CHAT_BATCH)
                .await?;
            let Some(last) = tasks.last().map(|task| task.updated) else {
                return Ok(());
            };
            let docs = tasks
                .into_iter()
                .map(|task| {
                    let key = task.key();
                    build_task_doc(
                        &key,
                        &task.title,
                        task.status.as_str(),
                        task.body,
                        task.updated,
                    )
                })
                .collect();
            self.put(docs, TASKS_MARK, opensecond_core::memory::iso(last))
                .await?;
        }
    }

    /// Indexes the lines written in the tasks' history since it was last indexed, as `task`.
    async fn sync_task_lines(&self) -> Result<(), RecallError> {
        loop {
            let after = self
                .store()
                .mark(LINES_MARK)
                .await?
                .and_then(|mark| mark.parse::<i64>().ok())
                .unwrap_or(0);
            let lines = self
                .inner
                .parts
                .tasks
                .lines_after(after, CHAT_BATCH)
                .await?;
            let Some(last) = lines.last().map(|line| line.id) else {
                return Ok(());
            };
            let docs = lines
                .into_iter()
                .filter(|line| {
                    let trimmed = line.line.text.trim();
                    !trimmed.is_empty() && !opensecond_core::task::session::is_bookkeeping(trimmed)
                })
                .map(|line| {
                    let key = line.task.key();
                    build_task_line_doc(
                        &key,
                        &line.title,
                        line.id,
                        line.line.who.as_str(),
                        line.line.at,
                        line.line.text,
                    )
                })
                .collect();
            self.put(docs, LINES_MARK, last.to_string()).await?;
        }
    }

    /// Indexes the voice notes transcribed since they were last indexed, as what was said, as
    /// `voice`.
    async fn sync_voice(&self) -> Result<(), RecallError> {
        loop {
            let after = self.instant_mark(VOICE_MARK).await?;
            let notes = self.inner.parts.voice.done_after(after, CHAT_BATCH).await?;
            let Some(last) = notes.last().and_then(|note| note.done_at) else {
                return Ok(());
            };
            let docs = notes.into_iter().map(build_voice_doc).collect();
            self.put(docs, VOICE_MARK, opensecond_core::memory::iso(last))
                .await?;
        }
    }

    /// Indexes the messages said since the chat was last indexed.
    async fn sync_chat(&self) -> Result<(), RecallError> {
        loop {
            let after = self
                .store()
                .mark(CHAT_MARK)
                .await?
                .and_then(|mark| mark.parse::<i64>().ok())
                .map(MessageId::new);
            let said = self
                .inner
                .parts
                .conversation
                .said_after(after, CHAT_BATCH)
                .await?;
            let Some(last) = said.last().map(|message| message.id) else {
                return Ok(());
            };
            let docs = said
                .into_iter()
                .map(|message| {
                    build_chat_doc(
                        message.id.get(),
                        message.mine,
                        message.room,
                        &message.room_name,
                        message.at,
                        message.text,
                    )
                })
                .collect();
            let batch = IndexBatch {
                docs: self.admit(docs),
                only: Vec::new(),
                marks: vec![(CHAT_MARK.to_owned(), last.get().to_string())],
            };
            if self.store().index(&batch).await? {
                self.inner.changed.store(true, Ordering::Release);
            }
        }
    }

    /// Reads every transcript that grew since it was last read (none without a folder). One
    /// that fails is logged and left for the next pass.
    ///
    /// # Errors
    ///
    /// [`RecallError::Database`].
    pub async fn read_transcripts(&self) -> Result<(), RecallError> {
        let Some(root) = self.inner.parts.transcripts.clone() else {
            return Ok(());
        };
        let files = tokio::task::spawn_blocking(move || {
            let mut files = Vec::new();
            walk(&root, &root, &mut files);
            files
        })
        .await
        .unwrap_or_default();
        let read = self.store().transcript_offsets().await?;
        self.read_tombstones().await?;
        for (path, folder, size) in files {
            let key = path.to_string_lossy().into_owned();
            if read.get(&key).is_some_and(|known| known.offset == size) {
                continue;
            }
            let _one = self.inner.syncing.lock().await;
            if let Err(error) = self.read_transcript(&path, &key, &folder, size).await {
                self.inner.changed.store(true, Ordering::Release);
                tracing::warn!(path = %key, error = %error, "recall: a transcript was not read");
            }
        }
        Ok(())
    }

    /// Reads the new whole lines of the transcript at `path` (`size` bytes long now).
    async fn read_transcript(
        &self,
        path: &Path,
        key: &str,
        folder: &str,
        size: u64,
    ) -> Result<(), RecallError> {
        let store = self.store();
        let mut at = store.transcript_offset(key).await?.unwrap_or_default();
        if size < at.offset {
            store.forget_transcript(key).await?;
            at = TranscriptOffset::default();
        }
        if size == at.offset {
            return Ok(());
        }
        let mut file = tokio::fs::File::open(path)
            .await
            .map_err(RecallError::Transcript)?;
        let mut slice = vec![0_u8; SLICE_BYTES];
        let mut budget = MAX_PER_PASS;
        let place_name = place(folder);
        while at.offset < size && budget > 0 {
            let n = read_at(&mut file, &mut slice, at.offset, size).await?;
            if n == 0 {
                break;
            }
            budget = budget.saturating_sub(n as u64);
            let Some(end) = slice[..n].iter().rposition(|byte| *byte == b'\n') else {
                if n < slice.len() {
                    break; // the last line, still being written
                }
                // A line over a slice is tool output: skipped to its end, and its place saved.
                let Some(after) =
                    line_end(&mut file, &mut slice, at.offset + n as u64, size).await?
                else {
                    break;
                };
                budget = budget.saturating_sub(after - at.offset - n as u64);
                at = TranscriptOffset {
                    offset: after,
                    line: at.line + 1,
                };
                store.read_transcript(key, at, &[]).await?;
                continue;
            };
            let mut docs = Vec::new();
            let mut line = at.line;
            for raw in slice[..end].split(|byte| *byte == b'\n') {
                line += 1;
                if !may_say(raw) {
                    continue;
                }
                let Ok(value) = serde_json::from_slice::<Value>(raw) else {
                    continue;
                };
                let Some((role, text)) = said(&value) else {
                    continue;
                };
                let reference = format!("{key}:{line}");
                docs.push(NewDoc {
                    source: if role == Role::Summary {
                        source::SUMMARY
                    } else {
                        source::SESSION
                    }
                    .to_owned(),
                    at: value
                        .get("timestamp")
                        .and_then(Value::as_str)
                        .and_then(|at| at.parse().ok()),
                    title: format!("{} · {place_name}", role.as_str()),
                    place: reference.clone(),
                    reference,
                    text,
                });
            }
            at = TranscriptOffset {
                offset: at.offset + end as u64 + 1,
                line,
            };
            let docs = self.admit(docs);
            if store.read_transcript(key, at, &docs).await? {
                self.inner.changed.store(true, Ordering::Release);
            }
        }
        Ok(())
    }

    /// Embeds the pieces with no vector yet; `true` when every piece has one now (`false`: the
    /// model didn't answer, or there is none). The first time, when the model is not the one
    /// that made the vectors kept ([`EMBED_MARK`]), those are dropped and every piece is
    /// embedded again.
    ///
    /// # Errors
    ///
    /// [`RecallError::Database`].
    pub async fn embed_new(&self) -> Result<bool, RecallError> {
        self.load_vectors().await?;
        if !self.inner.model_checked.load(Ordering::Acquire) {
            // Once a start: which model answers now, by the length of a vector it makes.
            let probe = vec![embed_query("recall")];
            let Ok(vectors) = self.inner.parts.embedder.embed(&probe).await else {
                return Ok(false);
            };
            if let Some(vector) = vectors.first().filter(|vector| !vector.is_empty()) {
                self.model_changed(vector.len()).await?;
                self.inner.model_checked.store(true, Ordering::Release);
            }
        }
        let mut fresh: Vec<(i64, Vec<f32>)> = Vec::new();
        let mut batches = 0;
        let done = loop {
            let batch = self.store().unembedded(EMBED_BATCH).await?;
            if batch.is_empty() {
                break true;
            }
            let texts: Vec<String> = batch
                .iter()
                .map(|doc| embed_text(&doc.title, &doc.text))
                .collect();
            let Ok(vectors) = self.inner.parts.embedder.embed(&texts).await else {
                break false;
            };
            let vectors: Vec<(i64, Vec<f32>)> = batch
                .iter()
                .zip(vectors)
                .map(|(doc, vector)| (doc.id, normalised(vector)))
                .filter(|(_, vector)| !vector.is_empty())
                .collect();
            self.store().store_vectors(&vectors).await?;
            fresh.extend(vectors);
            batches += 1;
            if batches % SNAPSHOT_EVERY == 0 {
                self.add_vectors(&std::mem::take(&mut fresh));
            }
        };
        self.add_vectors(&fresh);
        Ok(done)
    }

    /// Whether the model now embedding (making vectors `dimension` long) is another than the one
    /// that made the vectors kept; if so, those are dropped, and the mark names the new one. An
    /// index from before the mark keeps its vectors when they are as long.
    async fn model_changed(&self, dimension: usize) -> Result<bool, RecallError> {
        let now = format!("{} {dimension}", self.inner.parts.embedder.name());
        let kept = self.store().mark(EMBED_MARK).await?;
        if kept.as_deref() == Some(now.as_str()) {
            return Ok(false);
        }
        let held = self.snapshot().map_or(0, |vectors| vectors.dimension());
        let changed = kept.is_some() || (held != 0 && held != dimension);
        if changed {
            tracing::info!(was = ?kept, now = %now, "recall: the embedding model changed; every piece is embedded again");
            self.store().drop_vectors().await?;
            *self
                .inner
                .vectors
                .write()
                .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(Vectors::default()));
        }
        self.store().set_mark(EMBED_MARK, &now).await?;
        Ok(changed)
    }

    /// The vectors as loaded, if they are.
    fn snapshot(&self) -> Option<Arc<Vectors>> {
        self.inner
            .vectors
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Makes the snapshot with `added` in it the one searched.
    fn add_vectors(&self, added: &[(i64, Vec<f32>)]) {
        if added.is_empty() {
            return;
        }
        let mut held = self
            .inner
            .vectors
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(vectors) = held.as_ref() {
            *held = Some(Arc::new(vectors.with(added)));
        }
    }

    /// Loads every vector, once.
    async fn load_vectors(&self) -> Result<(), RecallError> {
        if self.snapshot().is_none() {
            let vectors = self.store().load_vectors_block().await?;
            *self
                .inner
                .vectors
                .write()
                .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(vectors));
        }
        Ok(())
    }

    /// Forgets the vectors whose pieces changed or went (their rows are gone with them).
    async fn prune_vectors(&self) -> Result<(), RecallError> {
        let Some(vectors) = self.snapshot() else {
            return Ok(());
        };
        let live = self.store().vector_ids().await?;
        let pruned =
            tokio::task::spawn_blocking(move || vectors.retaining(|id| live.contains(&id)))
                .await
                .unwrap_or_default();
        *self
            .inner
            .vectors
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(pruned));
        Ok(())
    }

    /// One indexing pass: the chat, notes and facts, the transcripts, and the new vectors.
    ///
    /// # Errors
    ///
    /// [`RecallError`]; what failed is tried again next pass.
    pub async fn index(&self) -> Result<(), RecallError> {
        let done = async {
            self.sync().await?;
            self.read_transcripts().await?;
            if self.inner.changed.swap(false, Ordering::AcqRel) {
                self.prune_vectors().await?;
                if !self.embed_new().await? {
                    self.inner.changed.store(true, Ordering::Release);
                }
            }
            Ok(())
        }
        .await;
        if done.is_err() {
            self.inner.changed.store(true, Ordering::Release);
        }
        done
    }

    /// Indexes every `every` until `stop`, starting a few seconds in.
    pub async fn keep_indexing(self, every: Duration, stop: CancellationToken) {
        let mut ticks =
            tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(5), every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {
                    if let Err(error) = self.index().await {
                        tracing::warn!(error = %error, "recall: the index was not brought up to date");
                    }
                }
            }
        }
    }

    /// Searches for `query`: at most `limit` hits that pass `filter`, best first, the same
    /// words said twice shown once. The chat, notes and facts are indexed up to now first, which
    /// writes only when something was said or saved since the last pass.
    ///
    /// # Errors
    ///
    /// [`RecallError::Database`].
    pub async fn search(
        &self,
        query: &str,
        limit: usize,
        filter: &Filter,
    ) -> Result<Found, RecallError> {
        if let Err(error) = self.sync().await {
            tracing::warn!(error = %error, "recall: searching the index as it is");
        }
        let mut lists = Vec::new();
        let words = query_words(query);
        if !words.is_empty() {
            let found = self
                .store()
                .search_words(&match_query(&words), WORD_CANDIDATES)
                .await?;
            let kept = found.into_iter().filter(|doc| filter.keeps(doc)).collect();
            lists.push(
                self.in_room(kept, filter)
                    .await?
                    .iter()
                    .take(EACH)
                    .map(|doc| doc.id)
                    .collect(),
            );
        }
        let asked = vec![embed_query(query)];
        let query_vector = self
            .inner
            .parts
            .embedder
            .embed(&asked)
            .await
            .ok()
            .and_then(|vectors| vectors.into_iter().next())
            .map(normalised);
        if query_vector.is_some() {
            self.load_vectors().await?;
        }
        let vectors = self.snapshot().unwrap_or_default();
        let meaning = query_vector
            .as_ref()
            .is_some_and(|query| vectors.is_empty() || query.len() == vectors.dimension());
        if let Some(query_vector) = query_vector.filter(|_| meaning) {
            let narrow = filter.source.is_some()
                || filter.since.is_some()
                || filter.until.is_some()
                || filter.room.is_some()
                || filter.space.is_some()
                || filter.exclude_sensitive_facts;
            let scored = Arc::clone(&vectors);
            let near = tokio::task::spawn_blocking(move || {
                if narrow {
                    scored.nearest(&query_vector, scored.len())
                } else {
                    scored.nearest(&query_vector, NEAR_CANDIDATES)
                }
            })
            .await
            .unwrap_or_default();
            let mut ids = Vec::new();
            for chunk in near.chunks(NEAR_CANDIDATES) {
                if ids.len() >= EACH {
                    break;
                }
                let chunk: Vec<i64> = chunk.iter().map(|(id, _)| *id).collect();
                let mut docs = self.store().docs(&chunk).await?;
                let kept: Vec<Doc> = chunk
                    .iter()
                    .filter_map(|id| docs.remove(id))
                    .filter(|doc| filter.keeps(doc))
                    .collect();
                for doc in self.in_room(kept, filter).await? {
                    if ids.len() >= EACH {
                        break;
                    }
                    ids.push(doc.id);
                }
            }
            lists.push(ids);
        }
        let ranked = opensecond_core::memory::recall::fuse(&lists);
        let docs = self.store().docs(&ranked).await?;
        let hits = fuse_and_dedup(&lists, &docs, limit, self.now());
        if let Some(memory) = self.inner.memory.get() {
            memory.record_search_observed();
        }
        Ok(Found {
            hits,
            meaning,
            indexed: self.store().count().await?,
            embedded: vectors.len(),
        })
    }
}

impl RecallService {
    /// A search of past episodes for a turn being prepared ([`EpisodeQuery`]): the index as it
    /// is (not brought up to date first), the words and the meaning searched at once, the
    /// meaning given up (words alone, `degraded`) when the model hasn't answered within the
    /// query's `embed_budget` or the vectors aren't loaded yet. Each hit has its fused score
    /// (with recency), how it was found, and a chat piece's room.
    ///
    /// # Errors
    ///
    /// [`RecallError::Database`].
    pub async fn search_episodes(
        &self,
        query: &EpisodeQuery,
    ) -> Result<EpisodeSearch, RecallError> {
        let wanted = |doc: &Doc| query.sources.is_empty() || query.sources.contains(&doc.source);
        let words = query_words(&query.query);
        let vectors = self.snapshot().filter(|vectors| !vectors.is_empty());
        let has_vectors = vectors.is_some();
        let has_model = self.inner.parts.embedder.name() != "unnamed";
        let word_limit = ((query.limit.max(EACH) * 3) as u64).min(WORD_CANDIDATES);
        let word_search = async {
            if words.is_empty() {
                return Ok(Vec::new());
            }
            self.store()
                .search_words(&match_query(&words), word_limit)
                .await
        };
        let meaning_search = async {
            let vectors = vectors.clone()?;
            let asked = vec![embed_query(&query.query)];
            let asked_vec =
                tokio::time::timeout(query.embed_budget, self.inner.parts.embedder.embed(&asked))
                    .await
                    .ok()?
                    .ok()?
                    .into_iter()
                    .next()
                    .map(normalised)?;
            if asked_vec.len() != vectors.dimension() {
                return None;
            }
            let near =
                tokio::task::spawn_blocking(move || vectors.nearest(&asked_vec, NEAR_CANDIDATES))
                    .await
                    .ok()?;
            let ids: Vec<i64> = near.iter().map(|(id, _)| *id).collect();
            let near_docs = self.store().docs(&ids).await.ok()?;
            Some((near, near_docs))
        };
        let (found_words, meaning_result) = tokio::join!(word_search, meaning_search);

        let mut docs: HashMap<i64, Doc> = HashMap::new();
        let mut word_list = Vec::new();
        for doc in found_words? {
            if word_list.len() >= EACH {
                break;
            }
            if wanted(&doc) {
                word_list.push(doc.id);
                docs.insert(doc.id, doc);
            }
        }
        let found_by_words: HashSet<i64> = word_list.iter().copied().collect();
        let mut lists = vec![word_list];
        let mut closeness: HashMap<i64, f32> = HashMap::new();
        let meaning = if let Some((near, mut near_docs)) = meaning_result {
            let mut near_list = Vec::new();
            for (id, close) in near {
                if near_list.len() >= EACH {
                    break;
                }
                if let Some(doc) = near_docs.remove(&id)
                    && wanted(&doc)
                {
                    near_list.push(id);
                    closeness.insert(id, close);
                    docs.insert(id, doc);
                }
            }
            lists.push(near_list);
            true
        } else {
            false
        };
        let ranked = rank_and_dedup(&lists, &docs, query.limit, self.now());
        let mut rooms = self.rooms_of(ranked.iter().map(|(doc, _)| doc)).await?;
        let hits = ranked
            .into_iter()
            .map(|(doc, score)| {
                let room = rooms.remove(&doc.id);
                EpisodeHit {
                    word_hit: found_by_words.contains(&doc.id),
                    closeness: closeness.get(&doc.id).copied(),
                    room: room.as_ref().map(|(room, _)| *room),
                    room_name: room.map(|(_, name)| name),
                    score,
                    doc,
                }
            })
            .collect();
        Ok(EpisodeSearch {
            hits,
            meaning,
            degraded: !meaning && (has_vectors || has_model),
        })
    }
}

/// A fact the owner forgot, and how many pieces of the record went with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forgotten {
    /// The fact, as it was.
    pub fact: Fact,
    /// The pieces of the record taken out of recall with it (its own not counted).
    pub pieces: u64,
}

impl RecallService {
    /// The words of `fact` to forget it by, and the keys among them: those rare in the record
    /// (in at most one piece in a hundred, or 20), keys in hardly any (one in a thousand, or
    /// 5); all of its words when none is rare.
    async fn words_of(&self, fact: &Fact) -> Result<(Vec<String>, Vec<String>), RecallError> {
        let said = [
            Some(fact.title.as_str()),
            Some(fact.text.as_str()),
            fact.now.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
        let pieces = self.store().count().await?;
        let mut counts = HashMap::new();
        for word in opensecond_core::memory::forget::words(&said) {
            let count = self.store().word_count(&word).await?;
            counts.insert(word, count);
        }
        Ok(classify_forget_words(fact, pieces, &counts))
    }

    /// The pieces of the record (no fact) that say what the fact `id` says: those holding two
    /// of its distinctive words, or all of them when it has fewer. The ones "Forget everywhere"
    /// offers to take out with it, best first.
    ///
    /// # Errors
    ///
    /// [`RecallError::Facts`] when there is no such fact; [`RecallError::Database`].
    pub async fn saying(&self, id: &str) -> Result<Vec<Doc>, RecallError> {
        let fact = self.fact(id).await?;
        let (words, keys) = self.words_of(&fact).await?;
        self.pieces_saying(&words, &keys).await
    }

    async fn fact(&self, id: &str) -> Result<Fact, RecallError> {
        self.inner
            .parts
            .facts
            .facts(None)
            .await?
            .into_iter()
            .find(|fact| fact.id == id)
            .ok_or_else(|| RecallError::Facts(FactError::Refused(format!("no fact {id}"))))
    }

    async fn pieces_saying(
        &self,
        words: &[String],
        keys: &[String],
    ) -> Result<Vec<Doc>, RecallError> {
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let candidates = self
            .store()
            .search_words(&match_query(words), WORD_CANDIDATES)
            .await?;
        Ok(filter_saying_docs(candidates, words, keys))
    }

    /// Forgets the fact `id` everywhere, as the owner asked: the fact (its file, its pieces and
    /// their vectors), the pieces of the record `pieces` names (none: every one [`Self::saying`]
    /// finds), and a tombstone, so it is not kept or indexed again.
    ///
    /// # Errors
    ///
    /// [`RecallError::Facts`] when there is no such fact; [`RecallError::Database`].
    pub async fn forget_everywhere(
        &self,
        id: &str,
        pieces: Option<Vec<i64>>,
    ) -> Result<Forgotten, RecallError> {
        let fact = self.fact(id).await?;
        let (words, keys) = self.words_of(&fact).await?;
        let pieces = match pieces {
            Some(pieces) => pieces,
            None => self
                .pieces_saying(&words, &keys)
                .await?
                .into_iter()
                .map(|doc| doc.id)
                .collect(),
        };
        let fact = self.inner.parts.facts.forget(id, &words, &keys).await?;
        let gone = self.store().delete_pieces(&pieces).await?;
        // The fact's own pieces go as the facts are indexed again (its file is gone).
        self.sync().await?;
        self.prune_vectors().await?;
        Ok(Forgotten { fact, pieces: gone })
    }
}

/// Every `.jsonl` file under `dir` (`root`'s), with the first folder under `root` it is in and
/// its size, folders before what is in them, each folder in name order. Sub-agents' folders
/// are left out.
fn walk(root: &Path, dir: &Path, found: &mut Vec<(PathBuf, String, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let mut folders = Vec::new();
    for entry in entries {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if entry.file_name() != SUBAGENTS {
                folders.push(path);
            }
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "jsonl") {
            let folder = path
                .strip_prefix(root)
                .ok()
                .and_then(|relative| relative.components().next())
                .map_or_default(|first| first.as_os_str().to_string_lossy().into_owned());
            // Read from the file, not the folder's listing: on Windows the listing's size of a
            // file still open for writing (a transcript being written) lags behind.
            let size = std::fs::symlink_metadata(&path).map_or(0, |meta| meta.len());
            found.push((path, folder, size));
        }
    }
    for folder in folders {
        walk(root, &folder, found);
    }
}

/// Reads up to a slice of `file` from `offset` (not past `size`); how much was read.
async fn read_at(
    file: &mut tokio::fs::File,
    slice: &mut [u8],
    offset: u64,
    size: u64,
) -> Result<usize, RecallError> {
    let want = usize::try_from(size - offset).map_or(slice.len(), |left| left.min(slice.len()));
    file.seek(std::io::SeekFrom::Start(offset))
        .await
        .map_err(RecallError::Transcript)?;
    let mut read = 0;
    while read < want {
        let n = file
            .read(&mut slice[read..want])
            .await
            .map_err(RecallError::Transcript)?;
        if n == 0 {
            break;
        }
        read += n;
    }
    Ok(read)
}

/// Where the line going on at `from` ends (just after its newline); none when its end isn't
/// written yet.
async fn line_end(
    file: &mut tokio::fs::File,
    slice: &mut [u8],
    mut from: u64,
    size: u64,
) -> Result<Option<u64>, RecallError> {
    while from < size {
        let n = read_at(file, slice, from, size).await?;
        if n == 0 {
            break;
        }
        if let Some(newline) = slice[..n].iter().position(|byte| *byte == b'\n') {
            return Ok(Some(from + newline as u64 + 1));
        }
        from += n as u64;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_embeddings_answer_has_a_vector_per_text() {
        let answer = json!({ "data": [ { "embedding": [1.0, 2.0] }, { "embedding": [0.5] } ] });
        assert_eq!(
            vectors_of(&answer, 2).unwrap(),
            vec![vec![1.0, 2.0], vec![0.5]]
        );
        assert!(vectors_of(&answer, 3).is_err());
        assert!(vectors_of(&json!({ "error": "x" }), 1).is_err());
    }
}
