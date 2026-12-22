//! Artifacts: what a task produced, for the person's eyes: files on this machine (pictures,
//! videos, PDFs, documents, notes, reports), links, and X posts with the replies suggested for
//! them (`data`). A file is kept by its path and served only through its id.

use std::collections::BTreeMap;

use jiff::Timestamp;
use opensecond_core::task::{ArtifactId, TaskId};
use sea_orm::sea_query::{NullOrdering, OnConflict};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, IntoActiveModel, Order, QueryFilter, QueryOrder, QuerySelect,
};

use crate::entity::{artifact, thread_work};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

/// Something a task produced, as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredArtifact {
    /// Its id.
    pub id: ArtifactId,
    /// Its task.
    pub task: TaskId,
    /// The file's path, or the link (an X reply's: its post's address).
    pub reference: String,
    /// `image`, `video`, `pdf`, `md`, `html`, `doc`, `link` or `x_reply`.
    pub kind: String,
    /// A line about it.
    pub caption: Option<String>,
    /// When it was attached.
    pub at: Timestamp,
    /// An X reply's post and replies, as JSON.
    pub data: Option<String>,
    /// The result round it came in, from 1; none for one attached before rounds, or outside a
    /// batch with pictures or videos.
    pub round: Option<i64>,
    /// A short name for its round.
    pub round_label: Option<String>,
    /// Its place in its batch, from 0, in the order the work gave them.
    pub position: i32,
}

/// One result of a batch to attach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewArtifact {
    /// The file's path, or the link.
    pub reference: String,
    /// `image`, `video`, `pdf`, `md`, `html`, `doc` or `link`.
    pub kind: String,
    /// A line about it.
    pub caption: Option<String>,
}

/// What attaching a batch made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachedBatch {
    /// The results the batch added, in its order (those the task had already are left out).
    pub added: Vec<StoredArtifact>,
    /// The round they came in; none when nothing new was a picture or a video (or nothing was
    /// new at all).
    pub round: Option<i64>,
}

/// Whether results of `kind` are shown in rounds: pictures and videos.
#[must_use]
pub fn is_media(kind: &str) -> bool {
    kind == "image" || kind == "video"
}

/// Reads and writes artifacts.
#[derive(Clone, Debug)]
pub struct ArtifactStore {
    conn: DatabaseConnection,
}

impl ArtifactStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Attaches `reference` (of `kind`) to the task, once; a caption given replaces the one it
    /// had. Returns the artifact.
    ///
    /// # Errors
    ///
    /// [`DbError`], also when the task doesn't exist.
    pub async fn attach(
        &self,
        task: TaskId,
        reference: &str,
        kind: &str,
        caption: Option<&str>,
        now: Timestamp,
    ) -> Result<StoredArtifact, DbError> {
        let thread_id = thread_room_of(&self.conn, task).await?;
        let row = artifact::ActiveModel {
            thread_id: Set(thread_id),
            issue: Set(task.get()),
            reference: Set(reference.to_owned()),
            kind: Set(kind.to_owned()),
            caption: Set(caption.map(str::to_owned)),
            at: Set(millis(now)),
            data: Set(None),
            ..Default::default()
        };
        artifact::Entity::insert(row)
            .on_conflict_do_nothing_on([artifact::Column::ThreadId, artifact::Column::Reference])
            .exec(&self.conn)
            .await?;
        let found = self.find(task, reference).await?.ok_or(DbError::Query(
            sea_orm::DbErr::RecordNotFound("the artifact just attached".to_owned()),
        ))?;
        if let Some(caption) = caption.filter(|c| !c.is_empty())
            && found.caption.as_deref() != Some(caption)
        {
            let mut active = artifact::Entity::find_by_id(found.id.get())
                .one(&self.conn)
                .await?
                .ok_or(DbError::Query(sea_orm::DbErr::RecordNotFound(
                    "artifact".to_owned(),
                )))?
                .into_active_model();
            active.caption = Set(Some(caption.to_owned()));
            return from_row(active.update(&self.conn).await?);
        }
        Ok(found)
    }

    /// Attaches a batch of results to the task, in the caller's order: each `reference` the task
    /// has already is left as it is (no second row, its caption kept unless a new one is given).
    /// When something new is a picture or a video, the new results form a round: `round` when
    /// given (they go after what that round holds), else the task's next one (its highest + 1,
    /// from 1). Each new result gets its place in the batch (`position` 0, 1, 2, ...).
    ///
    /// # Errors
    ///
    /// [`DbError`], also when the task doesn't exist.
    pub async fn attach_batch(
        &self,
        task: TaskId,
        items: &[NewArtifact],
        round: Option<i64>,
        round_label: Option<&str>,
        now: Timestamp,
    ) -> Result<AttachedBatch, DbError> {
        let txn = begin_write(&self.conn).await?;
        let mut fresh: Vec<&NewArtifact> = Vec::new();
        for item in items {
            if fresh.iter().any(|f| f.reference == item.reference) {
                continue;
            }
            let had = artifact::Entity::find()
                .filter(artifact::Column::Issue.eq(task.get()))
                .filter(artifact::Column::Reference.eq(item.reference.as_str()))
                .one(&txn)
                .await?;
            match had {
                Some(row) => {
                    if let Some(caption) = item.caption.as_deref().filter(|c| !c.is_empty())
                        && row.caption.as_deref() != Some(caption)
                    {
                        let mut active = row.into_active_model();
                        active.caption = Set(Some(caption.to_owned()));
                        active.update(&txn).await?;
                    }
                }
                None => fresh.push(item),
            }
        }
        let round = if fresh.iter().any(|f| is_media(&f.kind)) {
            Some(match round {
                Some(round) => round.max(1),
                None => next_round(&txn, task).await?,
            })
        } else {
            None
        };
        let start = match round {
            Some(round) => artifact::Entity::find()
                .filter(artifact::Column::Issue.eq(task.get()))
                .filter(artifact::Column::Round.eq(round))
                .select_only()
                .column_as(artifact::Column::Position.max(), "position")
                .into_tuple::<Option<i32>>()
                .one(&txn)
                .await?
                .flatten()
                .map_or(0, |max| max + 1),
            None => 0,
        };
        let label = round_label
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned);
        let thread_id = thread_room_of(&txn, task).await?;
        let mut added = Vec::with_capacity(fresh.len());
        for (place, item) in (start..).zip(fresh) {
            let row = artifact::ActiveModel {
                thread_id: Set(thread_id),
                issue: Set(task.get()),
                reference: Set(item.reference.clone()),
                kind: Set(item.kind.clone()),
                caption: Set(item.caption.clone().filter(|c| !c.is_empty())),
                at: Set(millis(now)),
                data: Set(None),
                round: Set(round),
                round_label: Set(round.and(label.clone())),
                position: Set(place),
                ..Default::default()
            }
            .insert(&txn)
            .await?;
            added.push(from_row(row)?);
        }
        txn.commit().await?;
        Ok(AttachedBatch { added, round })
    }

    /// Keeps an X post's suggestions on the task, under the post's address: sent again, they
    /// are replaced in place (the caller keeps what was posted).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn put_reply(
        &self,
        task: TaskId,
        post_url: &str,
        data: &str,
        now: Timestamp,
    ) -> Result<StoredArtifact, DbError> {
        let thread_id = thread_room_of(&self.conn, task).await?;
        let row = artifact::ActiveModel {
            thread_id: Set(thread_id),
            issue: Set(task.get()),
            reference: Set(post_url.to_owned()),
            kind: Set(X_REPLY.to_owned()),
            caption: Set(None),
            at: Set(millis(now)),
            data: Set(Some(data.to_owned())),
            ..Default::default()
        };
        artifact::Entity::insert(row)
            .on_conflict(
                OnConflict::columns([artifact::Column::ThreadId, artifact::Column::Reference])
                    .update_column(artifact::Column::Data)
                    .to_owned(),
            )
            .exec(&self.conn)
            .await?;
        self.find(task, post_url)
            .await?
            .ok_or(DbError::Query(sea_orm::DbErr::RecordNotFound(
                "the reply just kept".to_owned(),
            )))
    }

    /// Replaces an artifact's data.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn set_data(&self, id: ArtifactId, data: &str) -> Result<bool, DbError> {
        let Some(row) = artifact::Entity::find_by_id(id.get())
            .one(&self.conn)
            .await?
        else {
            return Ok(false);
        };
        let mut active = row.into_active_model();
        active.data = Set(Some(data.to_owned()));
        active.update(&self.conn).await?;
        Ok(true)
    }

    /// The artifact `id`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn get(&self, id: ArtifactId) -> Result<Option<StoredArtifact>, DbError> {
        artifact::Entity::find_by_id(id.get())
            .one(&self.conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// The task's artifact for `reference`, if it has one.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn find(
        &self,
        task: TaskId,
        reference: &str,
    ) -> Result<Option<StoredArtifact>, DbError> {
        artifact::Entity::find()
            .filter(artifact::Column::Issue.eq(task.get()))
            .filter(artifact::Column::Reference.eq(reference))
            .one(&self.conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// The artifacts of each of `tasks`: the latest round first, each round in its own order
    /// (01 to n), and the results attached before rounds last, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn of(
        &self,
        tasks: &[TaskId],
    ) -> Result<BTreeMap<TaskId, Vec<StoredArtifact>>, DbError> {
        let mut by_task: BTreeMap<TaskId, Vec<StoredArtifact>> = BTreeMap::new();
        if tasks.is_empty() {
            return Ok(by_task);
        }
        for row in artifact::Entity::find()
            .filter(artifact::Column::Issue.is_in(tasks.iter().map(|t| t.get())))
            .order_by_with_nulls(artifact::Column::Round, Order::Desc, NullOrdering::Last)
            .order_by_asc(artifact::Column::Position)
            .order_by_asc(artifact::Column::Id)
            .all(&self.conn)
            .await?
        {
            let stored = from_row(row)?;
            by_task.entry(stored.task).or_default().push(stored);
        }
        Ok(by_task)
    }
}

/// The task's next result round: its highest + 1, from 1.
async fn next_round(conn: &impl ConnectionTrait, task: TaskId) -> Result<i64, DbError> {
    let highest = artifact::Entity::find()
        .filter(artifact::Column::Issue.eq(task.get()))
        .select_only()
        .column_as(artifact::Column::Round.max(), "round")
        .into_tuple::<Option<i64>>()
        .one(conn)
        .await?
        .flatten();
    Ok(highest.unwrap_or(0) + 1)
}

async fn thread_room_of(conn: &impl ConnectionTrait, task: TaskId) -> Result<i64, DbError> {
    let found: Option<i64> = thread_work::Entity::find()
        .select_only()
        .column(thread_work::Column::RoomId)
        .filter(thread_work::Column::TaskId.eq(task.get()))
        .into_tuple()
        .one(conn)
        .await?;
    found.ok_or_else(|| {
        DbError::Query(sea_orm::DbErr::RecordNotFound(format!(
            "no thread_work for task {}",
            task.get()
        )))
    })
}

/// The kind of an X post's suggestions.
pub const X_REPLY: &str = "x_reply";

fn from_row(row: artifact::Model) -> Result<StoredArtifact, DbError> {
    Ok(StoredArtifact {
        id: ArtifactId::new(row.id),
        task: TaskId::new(row.issue),
        at: instant(row.at)?,
        reference: row.reference,
        kind: row.kind,
        caption: row.caption,
        data: row.data,
        round: row.round,
        round_label: row.round_label,
        position: row.position,
    })
}
