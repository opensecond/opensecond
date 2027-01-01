//! Kernel adapter bridging `opensecond-plugin-memory`'s [`RecallService`] to `opensecond-db`
//! stores (`RecallStore`, `ConversationStore`, `ScopeStore`) and optional [`RecallNotesSource`] /
//! [`RecallVoiceNotesSource`] ports backed by `opensecond-plugin-notes` and
//! `opensecond-plugin-messaging`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::memory::notes::Note;
use opensecond_core::memory::recall::{Doc, NewDoc, ReadableScope, VectorScope, Vectors};
use opensecond_core::messaging::voice::VoiceNote;
use opensecond_core::task::TaskId;
use opensecond_core::{Clock, MessageId, RoomId, SpaceId};
use opensecond_db::{ConversationStore, IndexBatch, RecallStore, ScopeStore, TranscriptOffset};
use opensecond_plugin_memory::MemoryPlugin;
pub use opensecond_plugin_memory::{
    EMBED_MARK, EmbedError, Embedder, Forgotten, HttpEmbedder, HttpRecallReranker, MAX_PER_PASS,
    MemoryStorageError, NoEmbedder, NoReranker, RECALL_EVERY, RecallError, RecallIndexBatch,
    RecallParts, RecallReranker, RecallService, RecallStorage, RecallTaskLineRecord,
    RecallTaskRecord, RecallTranscriptOffset, RerankedText, SLICE_BYTES, SaidRecord,
};
use opensecond_plugin_messaging::{MessagingPlugin, PluginVoiceNoteStorage};
use opensecond_plugin_notes::{NoteService, NotesPlugin};

use crate::services::facts::FactService;

/// Read-only notes source consumed by [`RecallService`] to index quick notes and diary entries
/// without depending on legacy Core `NoteStore`.
pub trait RecallNotesSource: fmt::Debug + Send + Sync {
    /// Returns a compact change watermark (`"<count> @ <max_updated_ms>"`).
    fn stamp(&self) -> BoxFuture<'_, Result<String, MemoryStorageError>>;

    /// Lists all notes to index.
    fn list(&self) -> BoxFuture<'_, Result<Vec<Note>, MemoryStorageError>>;
}

/// Empty [`RecallNotesSource`] used when `opensecond-plugin-notes` is absent or disabled.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRecallNotes;

impl RecallNotesSource for NoRecallNotes {
    fn stamp(&self) -> BoxFuture<'_, Result<String, MemoryStorageError>> {
        Box::pin(async { Ok("0 @ 0".to_owned()) })
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<Note>, MemoryStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

impl RecallNotesSource for NoteService {
    fn stamp(&self) -> BoxFuture<'_, Result<String, MemoryStorageError>> {
        Box::pin(async move {
            Self::stamp(self)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<Note>, MemoryStorageError>> {
        Box::pin(async move {
            Self::list(self, None, None)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }
}

impl RecallNotesSource for NotesPlugin {
    fn stamp(&self) -> BoxFuture<'_, Result<String, MemoryStorageError>> {
        Box::pin(async move {
            let Some(service) = self.service() else {
                return Ok("0 @ 0".to_owned());
            };
            service
                .stamp()
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<Note>, MemoryStorageError>> {
        Box::pin(async move {
            let Some(service) = self.service() else {
                return Ok(Vec::new());
            };
            service
                .list(None, None)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }
}

/// Read-only completed voice-notes source consumed by [`RecallService`] without depending on
/// legacy Core `VoiceNoteStore`.
pub trait RecallVoiceNotesSource: fmt::Debug + Send + Sync {
    /// Returns completed voice notes after `after`.
    fn done_after(
        &self,
        after: Option<Timestamp>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<VoiceNote>, MemoryStorageError>>;
}

/// Empty [`RecallVoiceNotesSource`] used when `opensecond-plugin-messaging` is absent or disabled.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRecallVoiceNotes;

impl RecallVoiceNotesSource for NoRecallVoiceNotes {
    fn done_after(
        &self,
        _after: Option<Timestamp>,
        _limit: u64,
    ) -> BoxFuture<'_, Result<Vec<VoiceNote>, MemoryStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

impl RecallVoiceNotesSource for PluginVoiceNoteStorage {
    fn done_after(
        &self,
        after: Option<Timestamp>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<VoiceNote>, MemoryStorageError>> {
        Box::pin(async move {
            <Self as opensecond_plugin_messaging::VoiceNoteStorage>::done_after(self, after, limit)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }
}

impl RecallVoiceNotesSource for MessagingPlugin {
    fn done_after(
        &self,
        after: Option<Timestamp>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<VoiceNote>, MemoryStorageError>> {
        Box::pin(async move {
            let Some(store) = self.plugin_store() else {
                return Ok(Vec::new());
            };
            opensecond_plugin_messaging::VoiceNoteStorage::done_after(
                &PluginVoiceNoteStorage::new(store),
                after,
                limit,
            )
            .await
            .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }
}

/// Kernel store bundle used to construct a [`RecallService`].
#[derive(Clone, Debug)]
pub struct KernelRecallParts {
    /// Recall index store.
    pub store: RecallStore,
    /// Conversation store.
    pub conversation: ConversationStore,
    /// Optional quick-notes source (backed by `NotesPlugin` when enabled).
    pub notes: Option<Arc<dyn RecallNotesSource>>,
    /// Facts service.
    pub facts: FactService,
    /// Optional completed voice-notes source (backed by `MessagingPlugin` when enabled).
    pub voice: Option<Arc<dyn RecallVoiceNotesSource>>,
    /// Optional ADR 0045 scopes store.
    pub scopes: Option<ScopeStore>,
    /// Embedding model backend.
    pub embedder: Arc<dyn Embedder>,
    /// Optional transcripts directory.
    pub transcripts: Option<PathBuf>,
    /// Local time zone for formatting note timestamps.
    pub zone: TimeZone,
}

/// Builds a [`RecallService`] backed by kernel SQLite stores.
#[must_use]
pub fn build_recall_service(
    parts: KernelRecallParts,
    clock: Option<Arc<dyn Clock>>,
    memory: Option<&MemoryPlugin>,
) -> RecallService {
    let storage = Arc::new(KernelRecallStorage {
        store: parts.store,
        conversation: parts.conversation,
        notes: parts.notes.unwrap_or_else(|| Arc::new(NoRecallNotes)),
        voice: parts.voice.unwrap_or_else(|| Arc::new(NoRecallVoiceNotes)),
        scopes: parts.scopes,
    });
    let service = RecallService::new(RecallParts {
        storage,
        facts: parts.facts,
        embedder: parts.embedder,
        transcripts: parts.transcripts,
        zone: parts.zone,
    });
    let service = match clock {
        Some(clock) => service.with_clock(clock),
        None => service,
    };
    match memory {
        Some(plugin) => plugin.attach_recall(service),
        None => service,
    }
}

#[derive(Clone, Debug)]
struct KernelRecallStorage {
    store: RecallStore,
    conversation: ConversationStore,
    notes: Arc<dyn RecallNotesSource>,
    voice: Arc<dyn RecallVoiceNotesSource>,
    scopes: Option<ScopeStore>,
}

impl RecallStorage for KernelRecallStorage {
    fn mark<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .mark(key)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn set_mark<'a>(
        &'a self,
        key: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<(), MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .set_mark(key, value)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn index<'a>(
        &'a self,
        batch: &'a RecallIndexBatch,
    ) -> BoxFuture<'a, Result<bool, MemoryStorageError>> {
        Box::pin(async move {
            let db_batch = IndexBatch {
                docs: batch.docs.clone(),
                only: batch.only.clone(),
                marks: batch.marks.clone(),
            };
            self.store
                .index(&db_batch)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn transcript_offsets(
        &self,
    ) -> BoxFuture<'_, Result<HashMap<String, RecallTranscriptOffset>, MemoryStorageError>> {
        Box::pin(async move {
            Ok(self
                .store
                .transcript_offsets()
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))?
                .into_iter()
                .map(|(k, v)| {
                    (
                        k,
                        RecallTranscriptOffset {
                            offset: v.offset,
                            line: v.line,
                        },
                    )
                })
                .collect())
        })
    }

    fn transcript_offset<'a>(
        &'a self,
        path: &'a str,
    ) -> BoxFuture<'a, Result<Option<RecallTranscriptOffset>, MemoryStorageError>> {
        Box::pin(async move {
            Ok(self
                .store
                .transcript_offset(path)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))?
                .map(|v| RecallTranscriptOffset {
                    offset: v.offset,
                    line: v.line,
                }))
        })
    }

    fn read_transcript<'a>(
        &'a self,
        path: &'a str,
        offset: RecallTranscriptOffset,
        docs: &'a [NewDoc],
    ) -> BoxFuture<'a, Result<bool, MemoryStorageError>> {
        Box::pin(async move {
            let db_offset = TranscriptOffset {
                offset: offset.offset,
                line: offset.line,
            };
            self.store
                .read_transcript(path, db_offset, docs)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn forget_transcript<'a>(
        &'a self,
        path: &'a str,
    ) -> BoxFuture<'a, Result<(), MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .forget_transcript(path)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn search_words<'a>(
        &'a self,
        query: &'a str,
        limit: u64,
        scope: &'a ReadableScope,
    ) -> BoxFuture<'a, Result<Vec<Doc>, MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .search_words(query, limit, scope)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn word_count<'a>(&'a self, word: &'a str) -> BoxFuture<'a, Result<u64, MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .word_count(word)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn delete_pieces<'a>(
        &'a self,
        ids: &'a [i64],
    ) -> BoxFuture<'a, Result<u64, MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .delete_pieces(ids)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn docs<'a>(
        &'a self,
        ids: &'a [i64],
    ) -> BoxFuture<'a, Result<HashMap<i64, Doc>, MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .docs(ids)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn count(&self) -> BoxFuture<'_, Result<u64, MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .count()
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn unembedded(&self, limit: u64) -> BoxFuture<'_, Result<Vec<Doc>, MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .unembedded(limit)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn store_vectors<'a>(
        &'a self,
        vectors: &'a [(i64, VectorScope, Vec<f32>)],
    ) -> BoxFuture<'a, Result<(), MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .store_scoped_vectors(vectors)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn load_vectors_block(&self) -> BoxFuture<'_, Result<Vectors, MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .load_vectors_block()
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn drop_vectors(&self) -> BoxFuture<'_, Result<(), MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .drop_vectors()
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn vector_ids(&self) -> BoxFuture<'_, Result<HashSet<i64>, MemoryStorageError>> {
        Box::pin(async move {
            self.store
                .vector_ids()
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn said_after(
        &self,
        after: Option<MessageId>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<SaidRecord>, MemoryStorageError>> {
        Box::pin(async move {
            let rows = self
                .conversation
                .said_after(after, limit)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))?;
            let mut guest_by_room: HashMap<RoomId, HashSet<String>> = HashMap::new();
            let mut room_space_by_room: HashMap<RoomId, SpaceId> = HashMap::new();
            let mut agent_home_spaces: HashMap<String, SpaceId> = HashMap::new();
            if let Some(scopes) = &self.scopes {
                let rooms: HashSet<RoomId> = rows
                    .iter()
                    .filter(|m| m.author_agent_id.is_some())
                    .map(|m| m.room)
                    .collect();
                if !rooms.is_empty() {
                    let rooms_vec: Vec<RoomId> = rooms.iter().copied().collect();
                    if let Ok(metas) = scopes.metas_of(&rooms_vec).await {
                        for (rid, meta) in metas {
                            room_space_by_room.insert(rid, meta.space);
                        }
                    }
                    if let Ok(homes) = scopes.agent_home_spaces().await {
                        agent_home_spaces = homes;
                    }
                    for room in rooms {
                        let guests: HashSet<String> = scopes
                            .roster(room)
                            .await
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|e| e.role.is_guest())
                            .map(|e| e.agent.as_str().to_owned())
                            .collect();
                        guest_by_room.insert(room, guests);
                    }
                }
            }
            Ok(rows
                .into_iter()
                .map(|m| {
                    let is_guest = m.author_is_guest
                        || m.author_agent_id.as_ref().is_some_and(|agent_id| {
                            guest_by_room
                                .get(&m.room)
                                .is_some_and(|guests| guests.contains(agent_id.as_str()))
                                || (!agent_id.is_main()
                                    && room_space_by_room.get(&m.room).is_some_and(|room_space| {
                                        agent_home_spaces
                                            .get(agent_id.as_str())
                                            .is_some_and(|home| home != room_space)
                                    }))
                        });
                    SaidRecord {
                        id: m.id,
                        room: m.room,
                        room_name: m.room_name,
                        mine: m.mine,
                        is_guest,
                        text: m.text,
                        at: m.at,
                    }
                })
                .collect())
        })
    }

    fn rooms_of<'a>(
        &'a self,
        messages: &'a [MessageId],
    ) -> BoxFuture<'a, Result<HashMap<MessageId, (RoomId, String)>, MemoryStorageError>> {
        Box::pin(async move {
            self.conversation
                .rooms_of(messages)
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }

    fn notes_stamp(&self) -> BoxFuture<'_, Result<String, MemoryStorageError>> {
        self.notes.stamp()
    }

    fn list_notes(&self) -> BoxFuture<'_, Result<Vec<Note>, MemoryStorageError>> {
        self.notes.list()
    }

    fn tasks_changed_after(
        &self,
        _after: Option<Timestamp>,
        _limit: u64,
    ) -> BoxFuture<'_, Result<Vec<RecallTaskRecord>, MemoryStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn task_lines_after(
        &self,
        _after: i64,
        _limit: u64,
    ) -> BoxFuture<'_, Result<Vec<RecallTaskLineRecord>, MemoryStorageError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn task_space(
        &self,
        _task: TaskId,
    ) -> BoxFuture<'_, Result<Option<SpaceId>, MemoryStorageError>> {
        Box::pin(async { Ok(None) })
    }

    fn voice_done_after(
        &self,
        after: Option<Timestamp>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<VoiceNote>, MemoryStorageError>> {
        self.voice.done_after(after, limit)
    }

    fn room_spaces(&self) -> BoxFuture<'_, Result<HashMap<RoomId, SpaceId>, MemoryStorageError>> {
        Box::pin(async move {
            let Some(scopes) = &self.scopes else {
                return Ok(HashMap::new());
            };
            Ok(scopes
                .all_meta()
                .await
                .map_err(|err| MemoryStorageError(err.to_string()))?
                .into_iter()
                .map(|m| (m.room, m.space))
                .collect())
        })
    }
}
