//! The typed rows an import maps into opensecond's tables, and their reading back for the
//! back-mapping check.
//!
//! Each record is an image of one row of an OpenSecond table, column for column: ids as the source
//! gave them, instants as milliseconds since the epoch (as the column stores them), days as
//! `YYYY-MM-DD` text. The importer builds them; this module is the only code that knows which
//! table and columns they are.

use opensecond_core::message::Author;
use opensecond_core::upload::FileKind;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::NotSet, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder,
};

use super::ImportStore;
use crate::DbError;
use crate::entity::{
    area, artifact, call, call_hint, call_line, correction, doc, doc_vector, file, health_day,
    link, message, message_file, message_ref, note, project, room, run, screentime_day, setting,
    thread_work, thread_work_seq, voice_note,
};

/// Rows per insert, under SQLite's limit on a statement's values for the widest table.
const BATCH: usize = 200;

/// Keys per read-back query.
const KEYS: usize = 500;

/// A record type whose fields are its table's columns, inserted as they are and read back by
/// its key column: the struct, its conversion from the entity's row, and the two store methods.
/// The columns listed after `fresh` are the server's own, which no archive has: an imported
/// row leaves them to their default (NULL), and replacing one leaves them as they are.
macro_rules! imported {
    (
        $(#[$doc:meta])*
        $name:ident in $entity:ident,
        insert $insert:ident,
        read $read:ident by $key_field:ident ($key_column:ident: $key_ty:ty) {
            $( $(#[$field_doc:meta])* $field:ident: $ty:ty, )*
        }
        $( fresh { $( $fresh:ident ),* $(,)? } )?
    ) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name {
            $( $(#[$field_doc])* pub $field: $ty, )*
        }

        impl From<$entity::Model> for $name {
            fn from(model: $entity::Model) -> Self {
                Self { $( $field: model.$field, )* }
            }
        }

        impl From<&$name> for $entity::ActiveModel {
            fn from(row: &$name) -> Self {
                Self {
                    $( $field: Set(row.$field.clone()), )*
                    $( $( $fresh: NotSet, )* )?
                }
            }
        }

        impl ImportStore {
            #[doc = concat!("Inserts imported [`", stringify!($name), "`]s as they are.")]
            ///
            /// # Errors
            ///
            /// [`DbError::Query`].
            pub async fn $insert(&self, rows: &[$name]) -> Result<(), DbError> {
                for chunk in rows.chunks(BATCH) {
                    let models = chunk.iter().map($entity::ActiveModel::from);
                    $entity::Entity::insert_many(models).exec(&self.txn).await?;
                }
                Ok(())
            }

            #[doc = concat!("The [`", stringify!($name), "`]s whose key is one of `keys`.")]
            ///
            /// # Errors
            ///
            /// [`DbError::Query`].
            pub async fn $read(&self, keys: &[$key_ty]) -> Result<Vec<$name>, DbError> {
                let mut found = Vec::with_capacity(keys.len());
                for chunk in keys.chunks(KEYS) {
                    found.extend(
                        $entity::Entity::find()
                            .filter($entity::Column::$key_column.is_in(chunk.iter().cloned()))
                            .all(&self.txn)
                            .await?
                            .into_iter()
                            .map($name::from),
                    );
                }
                Ok(found)
            }
        }
    };
}

imported! {
    /// A project (`projects`).
    ImportedProject in project,
    insert insert_projects,
    read projects_by_id by id (Id: i64) {
        /// Its id.
        id: i64,
        /// Its name.
        name: String,
        /// Its goal's id.
        goal: Option<i64>,
        /// Its priority.
        priority: i32,
        /// Its kind, in the source's spelling.
        kind: String,
        /// Its deadline, a day.
        deadline: Option<String>,
        /// Whether the deadline is hard.
        hard: bool,
        /// Its status, in the source's spelling.
        status: String,
        /// The day it is paused until.
        paused_until: Option<String>,
        /// When it was made, in milliseconds.
        created: i64,
        /// When it last changed, in milliseconds.
        updated: i64,
    }
}

imported! {
    /// An area of a project (`areas`).
    ImportedArea in area,
    insert insert_areas,
    read areas_by_id by id (Id: i64) {
        /// Its id.
        id: i64,
        /// Its project.
        pid: i64,
        /// Its name.
        name: String,
        /// Its status.
        status: String,
        /// Its goal, in words.
        goal: Option<String>,
        /// What it is about.
        about: Option<String>,
        /// When it was made, in milliseconds.
        created: i64,
        /// When it last changed, in milliseconds.
        updated: i64,
    }
}

/// A task image (`thread_work` joined with its bounded `rooms` row).
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a column of the imported task schema"
)]
pub struct ImportedTask {
    /// Its legacy task id.
    pub id: i64,
    /// Its title (`rooms.name`).
    pub title: String,
    /// Its brief.
    pub body: Option<String>,
    /// Whose it is.
    pub owner: String,
    /// Its status, in the source's spelling.
    pub status: String,
    /// Its goal's id.
    pub goal: Option<i64>,
    /// Its project, by name.
    pub project: Option<String>,
    /// Its project, by id.
    pub pid: Option<i64>,
    /// Whether its date is hard.
    pub hard: bool,
    /// Its size.
    pub size: Option<String>,
    /// Its priority.
    pub priority: i32,
    /// Its due day.
    pub due: Option<String>,
    /// Whether it is for today.
    pub today: bool,
    /// When it is parked until: a day or an instant, as given.
    pub parked_until: Option<String>,
    /// The day a decision is needed by.
    pub decide_by: Option<String>,
    /// Its ask, as JSON text.
    pub decision: Option<String>,
    /// The history line of its latest ask.
    pub last_ask: Option<i64>,
    /// What it asks for.
    pub action: Option<String>,
    /// When it was made, in milliseconds (`rooms.created_at`).
    pub created: i64,
    /// When it last changed, in milliseconds.
    pub updated: i64,
    /// When it was done, in milliseconds.
    pub done_at: Option<i64>,
    /// Its newest history line.
    pub last_note: Option<String>,
    /// Its parent task.
    pub parent: Option<i64>,
    /// Its progress.
    pub progress: Option<i64>,
    /// Its progress's total.
    pub total: Option<i64>,
    /// What its progress counts.
    pub count_unit: Option<String>,
    /// Whether it is tracked.
    pub tracked: bool,
    /// When it should be done, as given.
    pub eta: Option<String>,
    /// Whether it runs as an ultra run.
    pub ultra: bool,
    /// Its ultra run's lanes.
    pub ultra_parallel: Option<i32>,
    /// Its ultra run's budget.
    pub ultra_budget: Option<i64>,
    /// Its model.
    pub model: Option<String>,
    /// Its area.
    pub area: Option<i64>,
    /// Its kind.
    pub kind: Option<String>,
    /// Where its work landed.
    pub landed: Option<String>,
    /// The task that fixed it.
    pub fixed_by: Option<i64>,
    /// Its worker's runner.
    pub runner: Option<String>,
    /// Its worker's next step.
    pub next: Option<String>,
    /// Its worker's unit.
    pub unit: Option<String>,
    /// Its worker's session.
    pub session: Option<String>,
    /// Who asked for it, as given.
    pub requested: Option<String>,
    /// Its origin Channel (`thread_work.origin_room`).
    pub room: Option<i64>,
    /// Its ultra run.
    pub ultra_run: Option<String>,
    /// Its worker's turn file.
    pub turn_file: Option<String>,
    /// Who else asked for it, as JSON text.
    pub requested_by: Option<String>,
}

/// A line of a task's history (`messages` with `event_who IS NOT NULL`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedTaskEvent {
    /// Its legacy event id (`messages.legacy_event_id`).
    pub id: i64,
    /// Its task id.
    pub issue: i64,
    /// When, in milliseconds.
    pub at: i64,
    /// Who wrote it.
    pub who: String,
    /// What it says.
    pub text: String,
    /// The ask it answers.
    pub answers: Option<i64>,
}

/// Something a task produced (`artifacts`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedArtifact {
    /// Its id.
    pub id: i64,
    /// Its task.
    pub issue: i64,
    /// A path or a URL.
    pub reference: String,
    /// Its kind.
    pub kind: String,
    /// Its caption.
    pub caption: Option<String>,
    /// When, in milliseconds.
    pub at: i64,
    /// Its data, as JSON text.
    pub data: Option<String>,
}

/// What moves a task (`links`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedLink {
    /// Its task.
    pub issue: i64,
    /// Its kind.
    pub kind: String,
    /// What it links.
    pub reference: String,
    /// The machine it is on.
    pub machine: Option<String>,
}

/// A turn of work on a task (`runs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedRun {
    /// Its id.
    pub id: i64,
    /// Its task.
    pub task: Option<i64>,
    /// The machine it ran on.
    pub machine: String,
    /// The thread or session it ran in.
    pub thread: String,
    /// The thread's turn.
    pub turn: Option<String>,
    /// Its kind, in the source's spelling.
    pub kind: String,
    /// What it was asked.
    pub asked: Option<String>,
    /// When it was asked for, in milliseconds.
    pub requested: Option<i64>,
    /// When it started, in milliseconds.
    pub started: Option<i64>,
    /// When it ended, in milliseconds.
    pub ended: Option<i64>,
    /// How it ended, in the source's spelling.
    pub outcome: Option<String>,
    /// Its last words.
    pub last: Option<String>,
    /// Its status line.
    pub status_line: Option<String>,
    /// Whether its task was inferred.
    pub inferred: bool,
    /// Whether its result was applied to the task.
    pub applied: bool,
}

imported! {
    /// A setting (`settings`): its key and its JSON value.
    ImportedSetting in setting,
    insert insert_settings,
    read settings_by_key by key (Key: String) {
        /// Its key.
        key: String,
        /// Its value, as JSON text.
        value: String,
    }
}

imported! {
    /// A note (`notes`).
    ImportedNote in note,
    insert insert_notes,
    read notes_by_id by id (Id: i64) {
        /// Its id.
        id: i64,
        /// Its unique id.
        uid: String,
        /// Who wrote it, in the source's spelling.
        who: String,
        /// Its day.
        day: String,
        /// When, in milliseconds.
        at: i64,
        /// What it says.
        text: String,
        /// When it was made, in milliseconds.
        created: i64,
        /// When it last changed, in milliseconds.
        updated: i64,
    }
}

imported! {
    /// A correction and its lesson's trial (`corrections`).
    ImportedCorrection in correction,
    insert insert_corrections,
    read corrections_by_id by id (Id: i64) {
        /// Its id.
        id: i64,
        /// When, in milliseconds.
        at: i64,
        /// What was said.
        said: String,
        /// What was wrong.
        wrong: String,
        /// The lesson.
        lesson: Option<String>,
        /// Who logged it, in the source's spelling.
        source: String,
        /// The trial's state.
        trial: Option<String>,
        /// Who ended the trial.
        trial_by: Option<String>,
        /// When the trial ended, in milliseconds.
        trial_at: Option<i64>,
        /// The standing rule it became.
        rule: Option<i64>,
        /// The lesson as one short line to the owner.
        lesson_to_owner: Option<String>,
        /// What the nightly review made of a noticed candidate.
        triaged: Option<String>,
    }
}

imported! {
    /// A piece of text recall searches (`docs`).
    ImportedDoc in doc,
    insert insert_docs,
    read docs_by_id by id (Id: i64) {
        /// Its id.
        id: i64,
        /// Its kind.
        source: String,
        /// Where it comes from.
        reference: String,
        /// When, in milliseconds.
        at: Option<i64>,
        /// Its title.
        title: String,
        /// Its text.
        text: String,
        /// Where it was said.
        place: String,
    }
}

imported! {
    /// A piece's embedding vector (`vecs`): little-endian `f32`s.
    ImportedVector in doc_vector,
    insert insert_vectors,
    read vectors_by_id by id (Id: i64) {
        /// Its piece.
        id: i64,
        /// The vector's bytes.
        v: Vec<u8>,
    }
}

imported! {
    /// A recorded or shared call (`calls`).
    ImportedCall in call,
    insert insert_calls,
    read calls_by_id by id (Id: String) {
        /// Its id.
        id: String,
        /// Its title.
        title: String,
        /// Its task.
        task: Option<i64>,
        /// Its room.
        room_id: i64,
        /// Its status.
        status: String,
        /// Its tracks, as JSON text.
        tracks: String,
        /// Where it came from.
        source: Option<String>,
        /// Its transcript's path.
        transcript: Option<String>,
        /// What went wrong.
        error: Option<String>,
        /// How long it was.
        seconds: Option<f64>,
        /// When, in milliseconds.
        at: i64,
        /// When it was done, in milliseconds.
        done_at: Option<i64>,
        /// Whether its audio is gone.
        audio_gone: bool,
    }
}

imported! {
    /// A live transcript line of a call (`call_lines`).
    ImportedCallLine in call_line,
    insert insert_call_lines,
    read call_lines_by_id by id (Id: i64) {
        /// Its id.
        id: i64,
        /// Its call.
        call_id: String,
        /// Its track.
        track: String,
        /// Its time in the call, in seconds.
        t: f64,
        /// What was said.
        text: String,
        /// Its language.
        lang: Option<String>,
        /// Whether the transcriber was sure.
        sure: bool,
        /// When, in milliseconds.
        at: i64,
    }
}

imported! {
    /// A hint given during a call (`call_hints`).
    ImportedCallHint in call_hint,
    insert insert_call_hints,
    read call_hints_by_id by id (Id: i64) {
        /// Its id.
        id: i64,
        /// Its call.
        call_id: String,
        /// Its time in the call, in seconds.
        t: Option<f64>,
        /// The hint.
        text: String,
        /// When, in milliseconds.
        at: i64,
    }
}

imported! {
    /// A voice note and what it said (`voice_notes`).
    ImportedVoiceNote in voice_note,
    insert insert_voice_notes,
    read voice_notes_by_id by id (Id: String) {
        /// Its id.
        id: String,
        /// Where it came from.
        source: String,
        /// Its reference there.
        reference: String,
        /// Its name.
        name: Option<String>,
        /// How long it is.
        seconds: Option<f64>,
        /// Its status.
        status: String,
        /// What it said.
        text: Option<String>,
        /// What went wrong.
        error: Option<String>,
        /// How often it was tried.
        tries: i32,
        /// When it is tried next, in milliseconds.
        next_at: Option<i64>,
        /// Its chat.
        chat: Option<String>,
        /// Its chat's name.
        chat_name: Option<String>,
        /// Who sent it.
        sender: Option<String>,
        /// When it was sent, in milliseconds.
        msg_at: Option<i64>,
        /// Its message.
        msg: Option<String>,
        /// Where it was shown.
        shown: Option<String>,
        /// When it came, in milliseconds.
        at: i64,
        /// When it was done, in milliseconds.
        done_at: Option<i64>,
    }
}

imported! {
    /// A day of health data (`health`).
    ImportedHealthDay in health_day,
    insert insert_health_days,
    read health_days_by_date by date (Date: String) {
        /// The day.
        date: String,
        /// Its data, as JSON text.
        data: String,
        /// When it came, in milliseconds.
        at: i64,
    }
}

imported! {
    /// A day of a device's screen time (`screentime`).
    ImportedScreenTime in screentime_day,
    insert insert_screen_time,
    read screen_time_by_date by date (Date: String) {
        /// The day.
        date: String,
        /// The device.
        device: String,
        /// Its data, as JSON text.
        data: String,
        /// When it came, in milliseconds.
        at: i64,
    }
}

imported! {
    /// A message's chips (`message_refs`): its refs, as JSON text.
    ImportedMessageRefs in message_ref,
    insert insert_message_refs,
    read message_refs_by_message by message_id (MessageId: i64) {
        /// The message.
        message_id: i64,
        /// Its refs, as JSON text.
        refs: String,
    }
}

imported! {
    /// One of a message's files, in order (`message_files`).
    ImportedMessageFile in message_file,
    insert insert_message_files,
    read message_files_by_message by message_id (MessageId: i64) {
        /// The message.
        message_id: i64,
        /// Its place among the message's files.
        position: i32,
        /// The file.
        file_id: i64,
    }
}

/// A room (`rooms`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedRoom {
    /// Its id.
    pub id: i64,
    /// Its name.
    pub name: String,
    /// When it was made, in milliseconds.
    pub created_at: i64,
    /// When it was last seen, in milliseconds.
    pub seen_at: Option<i64>,
    /// The newest message seen.
    pub seen_through: Option<i64>,
    /// The project whose room it is.
    pub project_id: Option<i64>,
    /// Parent room or task thread in the conversation tree.
    pub parent: Option<i64>,
    /// Task id if this room is a task thread.
    pub task: Option<i64>,
    /// Anchor message id in `parent` if this room is an anchored task thread.
    pub anchor: Option<i64>,
}

/// A message (`messages`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedMessage {
    /// Its id.
    pub id: i64,
    /// Its room.
    pub room_id: i64,
    /// Who said it.
    pub author: Author,
    /// What was said.
    pub text: String,
    /// When, in milliseconds.
    pub created_at: i64,
    /// The message it replies to.
    pub reply_to_id: Option<i64>,
}

/// A stored file of the chat (`files`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedFile {
    /// Its id.
    pub id: i64,
    /// Its path in the uploads folder.
    pub stored_name: String,
    /// Its name as shown.
    pub name: String,
    /// Its kind.
    pub kind: FileKind,
    /// Its size.
    pub size: i64,
    /// When it was stored, in milliseconds.
    pub created_at: i64,
}

const fn author_of(author: Author) -> message::Author {
    match author {
        Author::User => message::Author::User,
        Author::Assistant => message::Author::Assistant,
        Author::Event => message::Author::Event,
    }
}

const fn author_from(author: message::Author) -> Author {
    match author {
        message::Author::User => Author::User,
        message::Author::Assistant => Author::Assistant,
        message::Author::Event => Author::Event,
    }
}

const fn kind_of(kind: FileKind) -> file::Kind {
    match kind {
        FileKind::Image => file::Kind::Image,
        FileKind::Video => file::Kind::Video,
        FileKind::File => file::Kind::File,
    }
}

const fn kind_from(kind: file::Kind) -> FileKind {
    match kind {
        file::Kind::Image => FileKind::Image,
        file::Kind::Video => FileKind::Video,
        file::Kind::File => FileKind::File,
    }
}

impl ImportStore {
    /// Inserts imported rooms, in place of any with the same id (Main is there from the start).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn insert_rooms(&self, rows: &[ImportedRoom]) -> Result<(), DbError> {
        for chunk in rows.chunks(BATCH) {
            let models = chunk.iter().map(|row| room::ActiveModel {
                id: Set(row.id),
                name: Set(row.name.clone()),
                created_at: Set(row.created_at),
                seen_at: Set(row.seen_at),
                seen_through: Set(row.seen_through),
                project_id: Set(row.project_id),
                parent: Set(if row.id == 1 {
                    None
                } else {
                    Some(row.parent.unwrap_or(1))
                }),
                task: Set(row.task),
                anchor: Set(row.anchor),
                archived_at: Set(None),
                space_id: Set(opensecond_core::SpaceId::PERSONAL.get()),
                visibility: Set(if row.id == 1 { "private" } else { "public" }.to_owned()),
                kind: Set(if row.task.is_some() {
                    "bounded"
                } else {
                    "ongoing"
                }
                .to_owned()),
                group_brief: Set(None),
                group_brief_version: Set(0),
                group_brief_updated_by: Set(None),
                lead_agent_id: Set(None),
                active_speaker_agent_id: Set(None),
                handover_pending: Set(false),
                handover_note: Set(None),
            });
            room::Entity::insert_many(models)
                .on_conflict(
                    OnConflict::column(room::Column::Id)
                        .update_columns([
                            room::Column::Name,
                            room::Column::CreatedAt,
                            room::Column::SeenAt,
                            room::Column::SeenThrough,
                            room::Column::ProjectId,
                            room::Column::Parent,
                            room::Column::Task,
                            room::Column::Anchor,
                        ])
                        .to_owned(),
                )
                .exec(&self.txn)
                .await?;
        }
        Ok(())
    }

    /// The rooms whose id is one of `ids`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn rooms_by_id(&self, ids: &[i64]) -> Result<Vec<ImportedRoom>, DbError> {
        let mut found = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(KEYS) {
            found.extend(
                room::Entity::find()
                    .filter(room::Column::Id.is_in(chunk.iter().copied()))
                    .all(&self.txn)
                    .await?
                    .into_iter()
                    .map(|row| ImportedRoom {
                        id: row.id,
                        name: row.name,
                        created_at: row.created_at,
                        seen_at: row.seen_at,
                        seen_through: row.seen_through,
                        project_id: row.project_id,
                        parent: row.parent,
                        task: row.task,
                        anchor: row.anchor,
                    }),
            );
        }
        Ok(found)
    }

    /// Every room's id, in order.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn room_ids(&self) -> Result<Vec<i64>, DbError> {
        Ok(room::Entity::find()
            .order_by_asc(room::Column::Id)
            .all(&self.txn)
            .await?
            .into_iter()
            .map(|row| row.id)
            .collect())
    }

    /// Inserts imported messages as they are.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn insert_messages(&self, rows: &[ImportedMessage]) -> Result<(), DbError> {
        for chunk in rows.chunks(BATCH) {
            let models = chunk.iter().map(|row| message::ActiveModel {
                id: Set(row.id),
                room_id: Set(row.room_id),
                author: Set(author_of(row.author)),
                text: Set(row.text.clone()),
                created_at: Set(row.created_at),
                reply_to_id: Set(row.reply_to_id),
                turn: NotSet,
                event_kind: NotSet,
                event_who: NotSet,
                event_answers: NotSet,
                event_round: NotSet,
                legacy_event_id: NotSet,
                author_agent_id: NotSet,
                author_is_guest: NotSet,
                hop: NotSet,
                run_id: NotSet,
                client_id: NotSet,
                recalled_from_json: NotSet,
            });
            message::Entity::insert_many(models).exec(&self.txn).await?;
        }
        Ok(())
    }

    /// The messages whose id is one of `ids`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn messages_by_id(&self, ids: &[i64]) -> Result<Vec<ImportedMessage>, DbError> {
        let mut found = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(KEYS) {
            found.extend(
                message::Entity::find()
                    .filter(message::Column::Id.is_in(chunk.iter().copied()))
                    .all(&self.txn)
                    .await?
                    .into_iter()
                    .map(|row| ImportedMessage {
                        id: row.id,
                        room_id: row.room_id,
                        author: author_from(row.author),
                        text: row.text,
                        created_at: row.created_at,
                        reply_to_id: row.reply_to_id,
                    }),
            );
        }
        Ok(found)
    }

    /// Inserts imported files as they are.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn insert_files(&self, rows: &[ImportedFile]) -> Result<(), DbError> {
        for chunk in rows.chunks(BATCH) {
            let models = chunk.iter().map(|row| file::ActiveModel {
                id: Set(row.id),
                stored_name: Set(row.stored_name.clone()),
                name: Set(row.name.clone()),
                kind: Set(kind_of(row.kind)),
                size: Set(row.size),
                width: Set(None),
                height: Set(None),
                thumbhash: Set(None),
                created_at: Set(row.created_at),
            });
            file::Entity::insert_many(models).exec(&self.txn).await?;
        }
        Ok(())
    }

    /// The files whose id is one of `ids`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn files_by_id(&self, ids: &[i64]) -> Result<Vec<ImportedFile>, DbError> {
        let mut found = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(KEYS) {
            found.extend(
                file::Entity::find()
                    .filter(file::Column::Id.is_in(chunk.iter().copied()))
                    .all(&self.txn)
                    .await?
                    .into_iter()
                    .map(|row| ImportedFile {
                        id: row.id,
                        stored_name: row.stored_name,
                        name: row.name,
                        kind: kind_from(row.kind),
                        size: row.size,
                        created_at: row.created_at,
                    }),
            );
        }
        Ok(found)
    }

    /// Inserts imported tasks into bounded `rooms` + `thread_work` (keeping `thread_work_seq`
    /// monotonic).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    #[expect(
        clippy::too_many_lines,
        reason = "inserts each imported task across rooms and thread_work"
    )]
    pub async fn insert_tasks(&self, rows: &[ImportedTask]) -> Result<(), DbError> {
        use sea_orm::{ActiveModelTrait as _, QuerySelect as _, sea_query::Expr};
        if rows.is_empty() {
            return Ok(());
        }
        let mut max_id = 0_i64;
        let mut task_rooms: std::collections::BTreeMap<i64, i64> =
            std::collections::BTreeMap::new();

        for row in rows {
            max_id = max_id.max(row.id);
            let existing_room: Option<i64> = room::Entity::find()
                .select_only()
                .column(room::Column::Id)
                .filter(room::Column::Task.eq(row.id))
                .into_tuple()
                .one(&self.txn)
                .await?;
            let room_id = if let Some(rid) = existing_room {
                room::Entity::update_many()
                    .col_expr(room::Column::Name, Expr::value(row.title.clone()))
                    .col_expr(room::Column::CreatedAt, Expr::value(row.created))
                    .filter(room::Column::Id.eq(rid))
                    .exec(&self.txn)
                    .await?;
                rid
            } else {
                let parent_room = row.room.unwrap_or(1);
                let space_id = room::Entity::find_by_id(parent_room)
                    .one(&self.txn)
                    .await?
                    .map_or(opensecond_core::SpaceId::PERSONAL.get(), |r| r.space_id);
                let inserted = room::ActiveModel {
                    name: Set(row.title.clone()),
                    created_at: Set(row.created),
                    seen_at: Set(None),
                    seen_through: Set(None),
                    project_id: Set(row.pid),
                    parent: Set(Some(parent_room)),
                    task: Set(Some(row.id)),
                    anchor: Set(None),
                    archived_at: Set(None),
                    space_id: Set(space_id),
                    visibility: Set("public".to_owned()),
                    kind: Set("bounded".to_owned()),
                    ..Default::default()
                }
                .insert(&self.txn)
                .await?;
                inserted.id
            };
            task_rooms.insert(row.id, room_id);
            let last_ask = match row.last_ask {
                Some(ev) => event_message_id(&self.txn, ev).await?.or(Some(ev)),
                None => None,
            };
            let assignee = if row.owner == "assistant" {
                opensecond_core::task::ThreadAssignee::Agent(opensecond_core::agents::AgentId::MAIN)
            } else {
                opensecond_core::task::ThreadAssignee::Human
            };
            let mapped_work_status = match row.status.as_str() {
                "working" | "waiting" => "working",
                "done" => "done",
                "canceled" => "canceled",
                _ => "todo",
            };
            let mapped_work_kind = if row.kind.as_deref() == Some("finding") {
                "finding"
            } else if row.parent.is_some() {
                "subtask"
            } else if row.owner == "assistant" {
                "issue"
            } else {
                "personal_todo"
            };
            let mapped_first_done =
                (mapped_work_status == "done").then_some(row.done_at.unwrap_or(row.updated));
            let mapped_closure_kind = (mapped_work_status == "done").then(|| "manual".to_owned());
            thread_work::Entity::insert(thread_work::ActiveModel {
                room_id: Set(room_id),
                task_id: Set(row.id),
                body: Set(row.body.clone()),
                owner: Set(assignee.legacy_owner().as_str().to_owned()),
                status: Set(row.status.clone()),
                goal: Set(row.goal),
                project: Set(row.project.clone()),
                pid: Set(row.pid),
                hard: Set(row.hard),
                size: Set(row.size.clone()),
                priority: Set(row.priority),
                due: Set(row.due.clone()),
                today: Set(row.today),
                parked_until: Set(row.parked_until.clone()),
                decide_by: Set(row.decide_by.clone()),
                decision: Set(row.decision.clone()),
                last_ask: Set(last_ask),
                action: Set(row.action.clone()),
                updated: Set(row.updated),
                done_at: Set(row.done_at),
                last_note: Set(row.last_note.clone()),
                parent_thread_id: Set(None),
                progress: Set(row.progress),
                total: Set(row.total),
                count_unit: Set(row.count_unit.clone()),
                tracked: Set(row.tracked),
                eta: Set(row.eta.clone()),
                ultra: Set(row.ultra),
                ultra_parallel: Set(row.ultra_parallel),
                ultra_budget: Set(row.ultra_budget),
                model: Set(row.model.clone()),
                area: Set(row.area),
                kind: Set(row.kind.clone()),
                landed: Set(row.landed.clone()),
                fixed_by_thread_id: Set(None),
                runner: Set(row.runner.clone()),
                next: Set(row.next.clone()),
                unit: Set(row.unit.clone()),
                session: Set(row.session.clone()),
                requested: Set(row.requested.clone()),
                origin_room: Set(row.room),
                ultra_run: Set(row.ultra_run.clone()),
                turn_file: Set(row.turn_file.clone()),
                requested_by: Set(row.requested_by.clone()),
                verified_requester: Set(None),
                plan_updated: Set(None),
                plan_last_step: Set(None),
                unplanned_turn: Set(None),
                made_for_session: Set(None),
                assignee_kind: Set(assignee.kind_str().to_owned()),
                assignee_agent_id: Set(assignee.agent_id().map(|a| a.as_str().to_owned())),
                delegated_by_agent_id: Set(None),
                root_thread_id: Set(Some(room_id)),
                delegation_depth: Set(0),
                delegation_state: Set(None),
                fanout_group_id: Set(None),
                rollup_policy: Set("on_all_siblings_terminal".to_owned()),
                child_rollup_notified_at: Set(None),
                budget_allocated_cents: Set(None),
                budget_spent_cents: Set(0),
                fence_token: Set(1),
                work_status: Set(Some(mapped_work_status.to_owned())),
                first_done_at: Set(mapped_first_done),
                child_required: Set(true),
                work_kind: Set(mapped_work_kind.to_owned()),
                closure_kind: Set(mapped_closure_kind),
            })
            .on_conflict(
                OnConflict::column(thread_work::Column::RoomId)
                    .update_columns([
                        thread_work::Column::TaskId,
                        thread_work::Column::Body,
                        thread_work::Column::Owner,
                        thread_work::Column::AssigneeKind,
                        thread_work::Column::AssigneeAgentId,
                        thread_work::Column::Status,
                        thread_work::Column::WorkStatus,
                        thread_work::Column::FirstDoneAt,
                        thread_work::Column::ChildRequired,
                        thread_work::Column::WorkKind,
                        thread_work::Column::ClosureKind,
                        thread_work::Column::Goal,
                        thread_work::Column::Project,
                        thread_work::Column::Pid,
                        thread_work::Column::Hard,
                        thread_work::Column::Size,
                        thread_work::Column::Priority,
                        thread_work::Column::Due,
                        thread_work::Column::Today,
                        thread_work::Column::ParkedUntil,
                        thread_work::Column::DecideBy,
                        thread_work::Column::Decision,
                        thread_work::Column::LastAsk,
                        thread_work::Column::Action,
                        thread_work::Column::Updated,
                        thread_work::Column::DoneAt,
                        thread_work::Column::LastNote,
                        thread_work::Column::Progress,
                        thread_work::Column::Total,
                        thread_work::Column::CountUnit,
                        thread_work::Column::Tracked,
                        thread_work::Column::Eta,
                        thread_work::Column::Ultra,
                        thread_work::Column::UltraParallel,
                        thread_work::Column::UltraBudget,
                        thread_work::Column::Model,
                        thread_work::Column::Area,
                        thread_work::Column::Kind,
                        thread_work::Column::Landed,
                        thread_work::Column::Runner,
                        thread_work::Column::Next,
                        thread_work::Column::Unit,
                        thread_work::Column::Session,
                        thread_work::Column::Requested,
                        thread_work::Column::OriginRoom,
                        thread_work::Column::UltraRun,
                        thread_work::Column::TurnFile,
                        thread_work::Column::RequestedBy,
                    ])
                    .to_owned(),
            )
            .exec(&self.txn)
            .await?;
        }

        // Resolve parent_thread_id and fixed_by_thread_id after all rows exist.
        for row in rows {
            if row.parent.is_some() || row.fixed_by.is_some() {
                let Some(&rid) = task_rooms.get(&row.id) else {
                    continue;
                };
                let parent_rid = match row.parent {
                    Some(p) => match task_rooms.get(&p).copied() {
                        Some(v) => Some(v),
                        None => task_room_id(&self.txn, p).await?,
                    },
                    None => None,
                };
                let fixed_rid = match row.fixed_by {
                    Some(f) => match task_rooms.get(&f).copied() {
                        Some(v) => Some(v),
                        None => task_room_id(&self.txn, f).await?,
                    },
                    None => None,
                };
                thread_work::Entity::update_many()
                    .col_expr(thread_work::Column::ParentThreadId, Expr::value(parent_rid))
                    .col_expr(thread_work::Column::FixedByThreadId, Expr::value(fixed_rid))
                    .filter(thread_work::Column::RoomId.eq(rid))
                    .exec(&self.txn)
                    .await?;
            }
        }

        // Bump monotonic sequence.
        let min_next = max_id.saturating_add(1).max(1);
        let existing_seq = thread_work_seq::Entity::find_by_id(1)
            .one(&self.txn)
            .await?;
        match existing_seq {
            Some(seq) => {
                if min_next > seq.next_task_id {
                    thread_work_seq::Entity::update_many()
                        .col_expr(thread_work_seq::Column::NextTaskId, Expr::value(min_next))
                        .filter(thread_work_seq::Column::Id.eq(1))
                        .exec(&self.txn)
                        .await?;
                }
            }
            None => {
                thread_work_seq::Entity::insert(thread_work_seq::ActiveModel {
                    id: Set(1),
                    next_task_id: Set(min_next),
                })
                .exec(&self.txn)
                .await?;
            }
        }
        Ok(())
    }

    /// Reads imported tasks back by `task_id`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    #[expect(
        clippy::too_many_lines,
        reason = "joins thread_work with rooms and converts all task columns in one pass"
    )]
    pub async fn tasks_by_id(&self, ids: &[i64]) -> Result<Vec<ImportedTask>, DbError> {
        use sea_orm::QuerySelect as _;
        let mut found = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(KEYS) {
            let tw_rows = thread_work::Entity::find()
                .filter(thread_work::Column::TaskId.is_in(chunk.iter().copied()))
                .all(&self.txn)
                .await?;
            if tw_rows.is_empty() {
                continue;
            }
            let mut room_ids: Vec<i64> = tw_rows.iter().map(|r| r.room_id).collect();
            for r in &tw_rows {
                if let Some(p) = r.parent_thread_id {
                    room_ids.push(p);
                }
                if let Some(f) = r.fixed_by_thread_id {
                    room_ids.push(f);
                }
            }
            room_ids.sort_unstable();
            room_ids.dedup();
            let room_meta: std::collections::HashMap<i64, (String, i64)> = room::Entity::find()
                .select_only()
                .columns([
                    room::Column::Id,
                    room::Column::Name,
                    room::Column::CreatedAt,
                ])
                .filter(room::Column::Id.is_in(room_ids.clone()))
                .into_tuple::<(i64, String, i64)>()
                .all(&self.txn)
                .await?
                .into_iter()
                .map(|(id, name, created)| (id, (name, created)))
                .collect();
            let room_task: std::collections::HashMap<i64, i64> = thread_work::Entity::find()
                .select_only()
                .columns([thread_work::Column::RoomId, thread_work::Column::TaskId])
                .filter(thread_work::Column::RoomId.is_in(room_ids))
                .into_tuple::<(i64, i64)>()
                .all(&self.txn)
                .await?
                .into_iter()
                .collect();
            for r in tw_rows {
                let (title, created) = room_meta.get(&r.room_id).cloned().unwrap_or_default();
                let last_ask = match r.last_ask {
                    Some(mid) => message::Entity::find_by_id(mid)
                        .one(&self.txn)
                        .await?
                        .and_then(|m| m.legacy_event_id)
                        .or(Some(mid)),
                    None => None,
                };
                found.push(ImportedTask {
                    id: r.task_id,
                    title,
                    body: r.body,
                    owner: r.owner,
                    status: r.status,
                    goal: r.goal,
                    project: r.project,
                    pid: r.pid,
                    hard: r.hard,
                    size: r.size,
                    priority: r.priority,
                    due: r.due,
                    today: r.today,
                    parked_until: r.parked_until,
                    decide_by: r.decide_by,
                    decision: r.decision,
                    last_ask,
                    action: r.action,
                    created,
                    updated: r.updated,
                    done_at: r.done_at,
                    last_note: r.last_note,
                    parent: r
                        .parent_thread_id
                        .and_then(|rid| room_task.get(&rid).copied()),
                    progress: r.progress,
                    total: r.total,
                    count_unit: r.count_unit,
                    tracked: r.tracked,
                    eta: r.eta,
                    ultra: r.ultra,
                    ultra_parallel: r.ultra_parallel,
                    ultra_budget: r.ultra_budget,
                    model: r.model,
                    area: r.area,
                    kind: r.kind,
                    landed: r.landed,
                    fixed_by: r
                        .fixed_by_thread_id
                        .and_then(|rid| room_task.get(&rid).copied()),
                    runner: r.runner,
                    next: r.next,
                    unit: r.unit,
                    session: r.session,
                    requested: r.requested,
                    room: r.origin_room,
                    ultra_run: r.ultra_run,
                    turn_file: r.turn_file,
                    requested_by: r.requested_by,
                });
            }
        }
        Ok(found)
    }

    /// Inserts imported task history lines into unified `messages`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn insert_task_events(&self, rows: &[ImportedTaskEvent]) -> Result<(), DbError> {
        use sea_orm::sea_query::Expr;
        for row in rows {
            let room_id = task_room_id(&self.txn, row.issue).await?.ok_or_else(|| {
                DbError::Query(sea_orm::DbErr::RecordNotFound(format!(
                    "no thread room for task {}",
                    row.issue
                )))
            })?;
            let author = if row.who == "person" {
                message::Author::User
            } else if row.text == "Created" || row.text == "Created by the assistant" {
                message::Author::Event
            } else {
                message::Author::Assistant
            };
            message::Entity::insert(message::ActiveModel {
                room_id: Set(room_id),
                author: Set(author),
                text: Set(row.text.clone()),
                created_at: Set(row.at),
                reply_to_id: Set(None),
                turn: Set(None),
                event_kind: Set(None),
                event_who: Set(Some(row.who.clone())),
                event_answers: Set(row.answers),
                event_round: Set(None),
                legacy_event_id: Set(Some(row.id)),
                ..Default::default()
            })
            .exec(&self.txn)
            .await?;
        }
        for row in rows {
            if let Some(ans) = row.answers
                && let Some(target_mid) = event_message_id(&self.txn, ans).await?
            {
                message::Entity::update_many()
                    .col_expr(message::Column::EventAnswers, Expr::value(target_mid))
                    .filter(message::Column::LegacyEventId.eq(row.id))
                    .exec(&self.txn)
                    .await?;
            }
        }
        Ok(())
    }

    /// Reads imported task history lines back by legacy event id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn task_events_by_id(&self, ids: &[i64]) -> Result<Vec<ImportedTaskEvent>, DbError> {
        use sea_orm::QuerySelect as _;
        let mut found = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(KEYS) {
            let msgs = message::Entity::find()
                .filter(message::Column::LegacyEventId.is_in(chunk.iter().copied()))
                .all(&self.txn)
                .await?;
            if msgs.is_empty() {
                continue;
            }
            let room_ids: Vec<i64> = msgs.iter().map(|m| m.room_id).collect();
            let room_task: std::collections::HashMap<i64, i64> = thread_work::Entity::find()
                .select_only()
                .columns([thread_work::Column::RoomId, thread_work::Column::TaskId])
                .filter(thread_work::Column::RoomId.is_in(room_ids))
                .into_tuple::<(i64, i64)>()
                .all(&self.txn)
                .await?
                .into_iter()
                .collect();
            for m in msgs {
                let answers = match m.event_answers {
                    Some(mid) => message::Entity::find_by_id(mid)
                        .one(&self.txn)
                        .await?
                        .and_then(|t| t.legacy_event_id)
                        .or(Some(mid)),
                    None => None,
                };
                found.push(ImportedTaskEvent {
                    id: m.legacy_event_id.unwrap_or(m.id),
                    issue: room_task.get(&m.room_id).copied().unwrap_or(0),
                    at: m.created_at,
                    who: m.event_who.unwrap_or_default(),
                    text: m.text,
                    answers,
                });
            }
        }
        Ok(found)
    }

    /// Inserts imported artifacts keyed to their task's Thread room.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn insert_artifacts(&self, rows: &[ImportedArtifact]) -> Result<(), DbError> {
        for row in rows {
            let thread_id = task_room_id(&self.txn, row.issue).await?.ok_or_else(|| {
                DbError::Query(sea_orm::DbErr::RecordNotFound(format!(
                    "no thread room for task {}",
                    row.issue
                )))
            })?;
            artifact::Entity::insert(artifact::ActiveModel {
                id: Set(row.id),
                thread_id: Set(thread_id),
                issue: Set(row.issue),
                reference: Set(row.reference.clone()),
                kind: Set(row.kind.clone()),
                caption: Set(row.caption.clone()),
                at: Set(row.at),
                data: Set(row.data.clone()),
                round: NotSet,
                round_label: NotSet,
                position: NotSet,
            })
            .exec(&self.txn)
            .await?;
        }
        Ok(())
    }

    /// Reads imported artifacts back by id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn artifacts_by_id(&self, ids: &[i64]) -> Result<Vec<ImportedArtifact>, DbError> {
        let mut found = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(KEYS) {
            found.extend(
                artifact::Entity::find()
                    .filter(artifact::Column::Id.is_in(chunk.iter().copied()))
                    .all(&self.txn)
                    .await?
                    .into_iter()
                    .map(|row| ImportedArtifact {
                        id: row.id,
                        issue: row.issue,
                        reference: row.reference,
                        kind: row.kind,
                        caption: row.caption,
                        at: row.at,
                        data: row.data,
                    }),
            );
        }
        Ok(found)
    }

    /// Inserts imported links keyed to their task's Thread room.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn insert_links(&self, rows: &[ImportedLink]) -> Result<(), DbError> {
        for row in rows {
            let thread_id = task_room_id(&self.txn, row.issue).await?.ok_or_else(|| {
                DbError::Query(sea_orm::DbErr::RecordNotFound(format!(
                    "no thread room for task {}",
                    row.issue
                )))
            })?;
            link::Entity::insert(link::ActiveModel {
                thread_id: Set(thread_id),
                issue: Set(Some(row.issue)),
                kind: Set(row.kind.clone()),
                reference: Set(row.reference.clone()),
                machine: Set(row.machine.clone()),
            })
            .exec(&self.txn)
            .await?;
        }
        Ok(())
    }

    /// Reads imported links back by task id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn links_by_task(&self, ids: &[i64]) -> Result<Vec<ImportedLink>, DbError> {
        let mut found = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(KEYS) {
            found.extend(
                link::Entity::find()
                    .filter(link::Column::Issue.is_in(chunk.iter().copied()))
                    .all(&self.txn)
                    .await?
                    .into_iter()
                    .filter_map(|row| {
                        Some(ImportedLink {
                            issue: row.issue?,
                            kind: row.kind,
                            reference: row.reference,
                            machine: row.machine,
                        })
                    }),
            );
        }
        Ok(found)
    }

    /// Inserts imported runs linked to their task's Thread room when present.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn insert_runs(&self, rows: &[ImportedRun]) -> Result<(), DbError> {
        for row in rows {
            let thread_id = match row.task {
                Some(t) => task_room_id(&self.txn, t).await?,
                None => None,
            };
            run::Entity::insert(run::ActiveModel {
                id: Set(row.id),
                thread_id: Set(thread_id),
                task: Set(row.task),
                machine: Set(row.machine.clone()),
                thread: Set(row.thread.clone()),
                turn: Set(row.turn.clone()),
                kind: Set(row.kind.clone()),
                asked: Set(row.asked.clone()),
                requested: Set(row.requested),
                started: Set(row.started),
                ended: Set(row.ended),
                outcome: Set(row.outcome.clone()),
                last: Set(row.last.clone()),
                status_line: Set(row.status_line.clone()),
                inferred: Set(row.inferred),
                applied: Set(row.applied),
                agent_id: NotSet,
                runtime_kind: NotSet,
                fence_token: NotSet,
            })
            .exec(&self.txn)
            .await?;
        }
        Ok(())
    }

    /// Reads imported runs back by id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn runs_by_id(&self, ids: &[i64]) -> Result<Vec<ImportedRun>, DbError> {
        let mut found = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(KEYS) {
            found.extend(
                run::Entity::find()
                    .filter(run::Column::Id.is_in(chunk.iter().copied()))
                    .all(&self.txn)
                    .await?
                    .into_iter()
                    .map(|row| ImportedRun {
                        id: row.id,
                        task: row.task,
                        machine: row.machine,
                        thread: row.thread,
                        turn: row.turn,
                        kind: row.kind,
                        asked: row.asked,
                        requested: row.requested,
                        started: row.started,
                        ended: row.ended,
                        outcome: row.outcome,
                        last: row.last,
                        status_line: row.status_line,
                        inferred: row.inferred,
                        applied: row.applied,
                    }),
            );
        }
        Ok(found)
    }
}

pub(super) async fn task_room_id(
    conn: &impl sea_orm::ConnectionTrait,
    task_id: i64,
) -> Result<Option<i64>, DbError> {
    use sea_orm::QuerySelect as _;
    thread_work::Entity::find()
        .select_only()
        .column(thread_work::Column::RoomId)
        .filter(thread_work::Column::TaskId.eq(task_id))
        .into_tuple::<i64>()
        .one(conn)
        .await
        .map_err(Into::into)
}

pub(super) async fn event_message_id(
    conn: &impl sea_orm::ConnectionTrait,
    legacy_event_id: i64,
) -> Result<Option<i64>, DbError> {
    use sea_orm::QuerySelect as _;
    message::Entity::find()
        .select_only()
        .column(message::Column::Id)
        .filter(message::Column::LegacyEventId.eq(legacy_event_id))
        .into_tuple::<i64>()
        .one(conn)
        .await
        .map_err(Into::into)
}
