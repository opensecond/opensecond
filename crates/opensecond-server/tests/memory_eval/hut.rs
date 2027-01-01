//! A fresh hut with the corpus in it: the facts in a context folder, the chat, the agent
//! transcripts on disk (sub-agents' included, as a real folder has them), the tasks and their
//! history, the voice notes other people sent and the notes. Each piece of evidence is mapped to
//! the reference recall gives it, so a hit can be checked against the gold keys.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use jiff::Timestamp;
use opensecond_core::memory::recall::{Filter, Found, base_reference};
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::messaging::voice::{SeenNote, VoiceSource};
use opensecond_core::task::ThreadAssignee;
use opensecond_core::{ManualClock, RoomId};
use opensecond_db::{Database, NewBoundedThread, PluginMigrationInput};
use opensecond_plugin_memory::FactService;
use opensecond_plugin_memory::facts::{ProjectChange, SetFact, SetPerson};
use opensecond_plugin_messaging::{
    MESSAGING_PLUGIN_ID, MessagingPlugin, PluginVoiceNoteStorage, VoiceNoteOutcome,
    VoiceNoteStorage as _,
};
use opensecond_plugin_notes::{MemoryNoteStorage, NoteService, NoteStorage as _, OwnerNoteSave};
use opensecond_plugin_sdk::{OpenSecondPlugin as _, PluginStoreHandle};
use opensecond_server::app::build_fact_service;
use opensecond_server::plugins::DbPluginStorage;
use opensecond_server::services::recall::{
    Embedder, KernelRecallParts, RecallService, build_recall_service,
};
use serde_json::{Value, json};

use crate::corpus::{Corpus, Line};

/// When the questions are asked: the morning after the history ends.
pub(crate) const ASKED_AT: &str = "2026-11-01T09:00:00Z";

pub(crate) struct Hut {
    _dir: tempfile::TempDir,
    pub(crate) facts: FactService,
    pub(crate) recall: RecallService,
    /// Each piece of evidence's reference in the index, by its key.
    pub(crate) refs: HashMap<String, String>,
    /// The facts' ids, by key.
    pub(crate) fact_ids: HashMap<String, String>,
}

fn at(text: &str) -> Timestamp {
    text.parse()
        .unwrap_or_else(|error| panic!("{text}: {error}"))
}

/// A transcript line as an agent session writes it.
fn transcript_line(line: &Line) -> String {
    let value: Value = if line.role == "user" {
        json!({ "type": "user", "timestamp": line.at, "message": { "content": line.text } })
    } else {
        json!({ "type": "assistant", "timestamp": line.at,
            "message": { "content": [{ "type": "text", "text": line.text }] } })
    };
    format!("{value}\n")
}

/// Writes `lines` to the transcript `path`, mapping each key to its `path:line` reference.
fn write_transcript(path: &PathBuf, lines: &[Line], refs: &mut HashMap<String, String>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut text = String::new();
    for (n, line) in lines.iter().enumerate() {
        text.push_str(&transcript_line(line));
        refs.insert(line.key.clone(), format!("{}:{}", path.display(), n + 1));
    }
    std::fs::write(path, text).unwrap();
}

impl Hut {
    /// A hut holding `corpus`, its recall searching with `embedder`.
    #[expect(clippy::too_many_lines, reason = "each store of the corpus in turn")]
    pub(crate) async fn new(corpus: &Corpus, embedder: Arc<dyn Embedder>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let clock = Arc::new(ManualClock::new(at("2026-09-01T00:00:00Z")));
        let facts =
            build_fact_service(dir.path().join("context"), clock.clone(), db.events(), None);
        let transcripts = dir.path().join("transcripts");
        std::fs::create_dir_all(&transcripts).unwrap();
        let notes_storage = Arc::new(MemoryNoteStorage::new());
        let notes_service = NoteService::new(
            notes_storage.clone(),
            clock.clone(),
            jiff::tz::TimeZone::UTC,
        );
        let msg_db_store = db.plugin_store(MESSAGING_PLUGIN_ID).unwrap();
        let msg_migrations: Vec<PluginMigrationInput> = MessagingPlugin::new()
            .migrations()
            .into_iter()
            .map(|m| PluginMigrationInput {
                version: m.version,
                name: m.name,
                sql: m.sql,
            })
            .collect();
        msg_db_store
            .apply_migrations(&msg_migrations, at("2026-09-01T00:00:00Z"))
            .await
            .unwrap();
        let voice_store = PluginVoiceNoteStorage::new(PluginStoreHandle::new(Arc::new(
            DbPluginStorage::new(msg_db_store),
        )));
        let mut recall = build_recall_service(
            KernelRecallParts {
                store: db.recall(),
                conversation: db.conversation(),
                notes: Some(Arc::new(notes_service)),
                facts: facts.clone(),
                voice: Some(Arc::new(voice_store.clone())),
                scopes: None,
                embedder,
                transcripts: Some(transcripts.clone()),
                zone: jiff::tz::TimeZone::UTC,
            },
            None,
            None,
        );
        if let Ok(url) = std::env::var("OPENSECOND_RERANK_URL")
            && !url.trim().is_empty()
        {
            let model = std::env::var("OPENSECOND_RERANK_MODEL").ok();
            let reranker =
                opensecond_server::services::recall::HttpRecallReranker::new(&url, model).unwrap();
            recall = recall.with_reranker(Arc::new(reranker));
        }
        let mut refs = HashMap::new();
        let mut fact_ids = HashMap::new();

        for fact in &corpus.facts {
            clock.set(at(&fact.updated));
            // Only a person's card has a "now"; another fact says it in its text.
            let person = fact.category == opensecond_core::memory::facts::PEOPLE;
            let text = match (&fact.now, person) {
                (Some(now), false) => format!("{}\nNow: {now}", fact.text),
                _ => fact.text.clone(),
            };
            let id = facts
                .set_fact(SetFact {
                    category: fact.category.clone(),
                    title: fact.title.clone(),
                    text,
                    project: ProjectChange::given(fact.project.as_deref()),
                    ..SetFact::default()
                })
                .await
                .unwrap_or_else(|error| panic!("{}: {error}", fact.key));
            if let Some(now) = fact.now.as_ref().filter(|_| person) {
                facts
                    .set_person(SetPerson {
                        id: Some(id.clone()),
                        now: Some(now.clone()),
                        ..SetPerson::default()
                    })
                    .await
                    .unwrap_or_else(|error| panic!("{}: {error}", fact.key));
            }
            refs.insert(fact.key.clone(), id.clone());
            fact_ids.insert(fact.key.clone(), id);
        }

        for chat in &corpus.chat {
            let new = NewMessage {
                room: RoomId::MAIN,
                author: if chat.who == "owner" {
                    Author::User
                } else {
                    Author::Assistant
                },
                text: chat.text.clone(),
                reply_to: None,
            };
            let message = if new.author == Author::Assistant {
                db.messages()
                    .append_attributed(
                        new,
                        Some(&opensecond_core::agents::AgentId::MAIN),
                        0,
                        None,
                        at(&chat.at),
                    )
                    .await
                    .unwrap()
            } else {
                db.messages().append(new, at(&chat.at)).await.unwrap()
            };
            refs.insert(chat.key.clone(), format!("chat:{}", message.id.get()));
        }

        for session in &corpus.sessions {
            let path = transcripts.join(&session.folder).join(&session.file);
            write_transcript(&path, &session.lines, &mut refs);
        }
        for agent in &corpus.subagents {
            let path = transcripts
                .join(&agent.folder)
                .join(&agent.session)
                .join("subagents")
                .join(&agent.file);
            write_transcript(&path, &agent.lines, &mut refs);
        }

        for task in &corpus.tasks {
            let room = db
                .rooms()
                .create_bounded_thread(
                    NewBoundedThread {
                        parent: RoomId::MAIN,
                        anchor: None,
                        name: task.title.clone(),
                        assignee: ThreadAssignee::Human,
                        root_thread_id: None,
                    },
                    at(&task.created),
                )
                .await
                .unwrap();
            let opening_text = if task.body.trim().is_empty() {
                task.title.clone()
            } else {
                format!("{}\n{}", task.title, task.body)
            };
            let opening = db
                .messages()
                .append(
                    NewMessage {
                        room: room.id,
                        author: Author::User,
                        text: opening_text,
                        reply_to: None,
                    },
                    at(&task.created),
                )
                .await
                .unwrap();
            refs.insert(task.key.clone(), format!("chat:{}", opening.id.get()));
            for line in &task.lines {
                let msg = db
                    .messages()
                    .append_attributed(
                        NewMessage {
                            room: room.id,
                            author: Author::Assistant,
                            text: line.text.clone(),
                            reply_to: None,
                        },
                        Some(&opensecond_core::agents::AgentId::MAIN),
                        0,
                        None,
                        at(&line.at),
                    )
                    .await
                    .unwrap();
                refs.insert(line.key.clone(), format!("chat:{}", msg.id.get()));
            }
        }

        for voice in &corpus.voice {
            let seen = SeenNote {
                id: voice.key.clone(),
                source: if voice.source == "slack" {
                    VoiceSource::Slack
                } else {
                    VoiceSource::WhatsApp
                },
                reference: format!("eval:{}", voice.key),
                name: None,
                seconds: None,
                chat: Some(voice.chat.clone()),
                chat_name: Some(voice.chat.clone()),
                sender: Some(voice.sender.clone()),
                msg_at: Some(at(&voice.at)),
                msg: None,
            };
            voice_store.seen(&seen, at(&voice.at)).await.unwrap();
            voice_store
                .finish(
                    &voice.key,
                    &VoiceNoteOutcome::Done {
                        text: voice.text.clone(),
                        seconds: None,
                    },
                    at(&voice.at),
                )
                .await
                .unwrap();
            refs.insert(voice.key.clone(), voice.key.clone());
        }

        for note in &corpus.notes {
            let when = at(&note.at);
            let day = note.at.get(..10).unwrap().to_owned();
            let kept = if note.who == "owner" {
                notes_storage
                    .save_owners(
                        OwnerNoteSave {
                            uid: note.key.clone(),
                            text: note.text.clone(),
                            at: when,
                            day: day.clone(),
                        },
                        when,
                    )
                    .await
                    .unwrap()
            } else {
                notes_storage
                    .write_assistants(day.clone(), note.text.clone(), when)
                    .await
                    .unwrap()
            };
            refs.insert(note.key.clone(), format!("note:{}", kept.uid));
        }

        clock.set(at(ASKED_AT));
        let hut = Self {
            _dir: dir,
            facts,
            recall,
            refs,
            fact_ids,
        };
        hut.index().await;
        hut
    }

    /// Brings the index up to date, vectors included.
    pub(crate) async fn index(&self) {
        for _ in 0..4 {
            self.recall.index().await.unwrap();
        }
    }

    /// The best 8 for `q` in `since..until`.
    pub(crate) async fn ask(&self, q: &str, since: Option<&str>, until: Option<&str>) -> Found {
        let filter = Filter {
            since: since.and_then(opensecond_core::memory::recall::read_bound),
            until: until.and_then(opensecond_core::memory::recall::read_bound),
            ..Filter::default()
        };
        let scope = opensecond_core::memory::recall::ReadableScope::Space {
            space: opensecond_core::SpaceId::PERSONAL,
            room_cutoff: None,
        };
        self.recall.search(q, 8, &filter, &scope).await.unwrap()
    }

    /// The keys of `found`'s hits, in order (a hit that is no piece of evidence: its reference).
    pub(crate) fn keys_of(&self, found: &Found) -> Vec<String> {
        let by_ref: HashMap<&str, &str> = self
            .refs
            .iter()
            .map(|(key, reference)| (reference.as_str(), key.as_str()))
            .collect();
        found
            .hits
            .iter()
            .map(|hit| {
                let base = base_reference(&hit.reference);
                by_ref
                    .get(base)
                    .map_or_else(|| base.to_owned(), |key| (*key).to_owned())
            })
            .collect()
    }
}
