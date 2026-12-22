//! Links: the work that moves a task (a thread, a ticket, a chat), so the news about that work
//! names the task.

use std::collections::BTreeMap;

use opensecond_core::task::TaskId;
use sea_orm::sea_query::{Expr, ExprTrait, Func, OnConflict};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect,
};

use crate::DbError;
use crate::entity::{link, thread_work};

/// A task's link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// The task.
    pub task: TaskId,
    /// `thread`, `ticket` or `chat`.
    pub kind: String,
    /// The thread's id, the ticket or the chat.
    pub reference: String,
    /// The machine a thread runs on.
    pub machine: Option<String>,
}

/// Reads and writes links.
#[derive(Clone, Debug)]
pub struct LinkStore {
    conn: DatabaseConnection,
}

impl LinkStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    async fn room_of(&self, task: TaskId) -> Result<i64, DbError> {
        let found: Option<i64> = thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::RoomId)
            .filter(thread_work::Column::TaskId.eq(task.get()))
            .into_tuple()
            .one(&self.conn)
            .await?;
        found.ok_or_else(|| {
            DbError::Query(sea_orm::DbErr::RecordNotFound(format!(
                "no thread_work for task {}",
                task.get()
            )))
        })
    }

    /// Links `reference` (a ticket's in capitals) to the task, replacing a link it had to it.
    ///
    /// # Errors
    ///
    /// [`DbError`], also when the task doesn't exist.
    pub async fn link(
        &self,
        task: TaskId,
        kind: &str,
        reference: &str,
        machine: Option<&str>,
    ) -> Result<(), DbError> {
        let thread_id = self.room_of(task).await?;
        let reference = if kind == "ticket" {
            reference.to_uppercase()
        } else {
            reference.to_owned()
        };
        link::Entity::insert(link::ActiveModel {
            thread_id: Set(thread_id),
            issue: Set(Some(task.get())),
            kind: Set(kind.to_owned()),
            reference: Set(reference),
            machine: Set(machine.map(str::to_owned)),
        })
        .on_conflict(
            OnConflict::columns([
                link::Column::ThreadId,
                link::Column::Kind,
                link::Column::Reference,
            ])
            .update_columns([link::Column::Machine, link::Column::Issue])
            .to_owned(),
        )
        .exec(&self.conn)
        .await?;
        Ok(())
    }

    /// Takes `reference` off the task, in any case; how many links went.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn unlink(&self, task: TaskId, reference: &str) -> Result<u64, DbError> {
        Ok(link::Entity::delete_many()
            .filter(link::Column::Issue.eq(task.get()))
            .filter(
                Expr::expr(Func::lower(Expr::col(link::Column::Reference)))
                    .eq(reference.to_lowercase()),
            )
            .exec(&self.conn)
            .await?
            .rows_affected)
    }

    /// The task's links, by kind and reference.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn of(&self, task: TaskId) -> Result<Vec<Link>, DbError> {
        Ok(link::Entity::find()
            .filter(link::Column::Issue.eq(task.get()))
            .order_by_asc(link::Column::Kind)
            .order_by_asc(link::Column::Reference)
            .all(&self.conn)
            .await?
            .into_iter()
            .filter_map(from_row)
            .collect())
    }

    /// The links of Thread `room`, by kind and reference.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn of_thread(&self, room: opensecond_core::RoomId) -> Result<Vec<Link>, DbError> {
        Ok(link::Entity::find()
            .filter(link::Column::ThreadId.eq(room.get()))
            .order_by_asc(link::Column::Kind)
            .order_by_asc(link::Column::Reference)
            .all(&self.conn)
            .await?
            .into_iter()
            .filter_map(from_row)
            .collect())
    }

    /// The links of each of `tasks` that has any, in one query.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn of_each(&self, tasks: &[TaskId]) -> Result<BTreeMap<TaskId, Vec<Link>>, DbError> {
        let mut by_task: BTreeMap<TaskId, Vec<Link>> = BTreeMap::new();
        if tasks.is_empty() {
            return Ok(by_task);
        }
        for row in link::Entity::find()
            .filter(link::Column::Issue.is_in(tasks.iter().map(|t| t.get())))
            .order_by_asc(link::Column::Issue)
            .order_by_asc(link::Column::Kind)
            .all(&self.conn)
            .await?
        {
            if let Some(link) = from_row(row) {
                by_task.entry(link.task).or_default().push(link);
            }
        }
        Ok(by_task)
    }

    /// The tasks linked to `reference` of `kind`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn tasks_of(&self, kind: &str, reference: &str) -> Result<Vec<TaskId>, DbError> {
        Ok(link::Entity::find()
            .filter(link::Column::Kind.eq(kind))
            .filter(link::Column::Reference.eq(reference))
            .filter(link::Column::Issue.is_not_null())
            .order_by_asc(link::Column::Issue)
            .all(&self.conn)
            .await?
            .into_iter()
            .filter_map(|row| row.issue.map(TaskId::new))
            .collect())
    }

    /// The tasks linked to each of `references` of `kind` that has any, in one query.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn tasks_of_each(
        &self,
        kind: &str,
        references: &[String],
    ) -> Result<BTreeMap<String, Vec<TaskId>>, DbError> {
        let mut by_reference: BTreeMap<String, Vec<TaskId>> = BTreeMap::new();
        if references.is_empty() {
            return Ok(by_reference);
        }
        for row in link::Entity::find()
            .filter(link::Column::Kind.eq(kind))
            .filter(link::Column::Reference.is_in(references.iter().cloned()))
            .filter(link::Column::Issue.is_not_null())
            .order_by_asc(link::Column::Issue)
            .all(&self.conn)
            .await?
        {
            if let Some(issue) = row.issue {
                by_reference
                    .entry(row.reference)
                    .or_default()
                    .push(TaskId::new(issue));
            }
        }
        Ok(by_reference)
    }
}

fn from_row(row: link::Model) -> Option<Link> {
    Some(Link {
        task: TaskId::new(row.issue?),
        kind: row.kind,
        reference: row.reference,
        machine: row.machine,
    })
}
