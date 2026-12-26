//! Adding a later import to a database in use (a catch-up): numbering the rows whose own id is
//! taken, finding the rows that hold a name already (a file's path, a note's `uid`), replacing a
//! task and an archived row that changed in the source since, and reading what earlier imports
//! recorded (the files they copied and their runs).

use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityName, EntityTrait, QueryFilter, QueryOrder, Statement,
};

use super::{
    ArchivedRow, FileRecord, ImportStore, ImportedFile, ImportedNote, ImportedTask, RunRecord,
    ident,
};
use crate::DbError;
use crate::entity::{
    call_hint, call_line, file, import_file, import_row, import_run, message, note, room,
    thread_work, thread_work_seq,
};
use crate::time::instant;

/// Names per read.
const KEYS: usize = 500;

/// A table whose rows are numbered (`AUTOINCREMENT`): an imported row whose id is taken in it
/// is given the next free one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Numbered {
    /// `messages`.
    Messages,
    /// `files`.
    Files,
    /// `issues`, the tasks.
    Tasks,
    /// `issue_events`, the tasks' history.
    TaskEvents,
    /// `notes`.
    Notes,
    /// `call_lines`.
    CallLines,
    /// `call_hints`.
    CallHints,
}

impl Numbered {
    fn table(self) -> &'static str {
        match self {
            Self::Messages | Self::TaskEvents => message::Entity.table_name(),
            Self::Files => file::Entity.table_name(),
            Self::Tasks => thread_work::Entity.table_name(),
            Self::Notes => note::Entity.table_name(),
            Self::CallLines => call_line::Entity.table_name(),
            Self::CallHints => call_hint::Entity.table_name(),
        }
    }
}

impl ImportStore {
    /// The id the table's next row would get: above every id it holds and every id it ever
    /// gave (a deleted row's id is not given again).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn next_id(&self, table: Numbered) -> Result<i64, DbError> {
        if table == Numbered::Tasks {
            use sea_orm::QuerySelect as _;
            let seq = thread_work_seq::Entity::find_by_id(1)
                .one(&self.txn)
                .await?
                .map_or(1, |row| row.next_task_id);
            let max_task = thread_work::Entity::find()
                .select_only()
                .column_as(thread_work::Column::TaskId.max(), "max_id")
                .into_tuple::<Option<i64>>()
                .one(&self.txn)
                .await?
                .flatten()
                .unwrap_or(0)
                .saturating_add(1);
            return Ok(seq.max(max_task).max(1));
        }
        let name = table.table();
        let backend = self.txn.get_database_backend();
        let row = self
            .txn
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                format!(
                    "SELECT max(coalesce((SELECT seq FROM sqlite_sequence WHERE name = ?), 0), \
                     coalesce((SELECT max(id) FROM {}), 0)) + 1",
                    ident(name)
                ),
                [name.into()],
            ))
            .await?;
        Ok(match row {
            Some(row) => row.try_get_by_index::<i64>(0)?,
            None => 1,
        })
    }

    /// Replaces tasks by their id, every column.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], for one when a task is not there.
    #[expect(
        clippy::too_many_lines,
        reason = "maps every legacy task column and work-item lifecycle column into thread_work"
    )]
    pub async fn update_tasks(&self, rows: &[ImportedTask]) -> Result<(), DbError> {
        use sea_orm::{ActiveModelTrait as _, ActiveValue::Set, sea_query::Expr};
        for row in rows {
            let existing = thread_work::Entity::find()
                .filter(thread_work::Column::TaskId.eq(row.id))
                .one(&self.txn)
                .await?
                .ok_or_else(|| {
                    DbError::Query(sea_orm::DbErr::RecordNotFound(format!(
                        "task {} not found",
                        row.id
                    )))
                })?;
            room::Entity::update_many()
                .col_expr(room::Column::Name, Expr::value(row.title.clone()))
                .col_expr(room::Column::CreatedAt, Expr::value(row.created))
                .filter(room::Column::Id.eq(existing.room_id))
                .exec(&self.txn)
                .await?;
            let parent_thread_id = match row.parent {
                Some(p) => super::rows::task_room_id(&self.txn, p).await?,
                None => None,
            };
            let fixed_by_thread_id = match row.fixed_by {
                Some(f) => super::rows::task_room_id(&self.txn, f).await?,
                None => None,
            };
            let last_ask = match row.last_ask {
                Some(ev) => super::rows::event_message_id(&self.txn, ev)
                    .await?
                    .or(Some(ev)),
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
            } else if parent_thread_id.is_some() {
                "subtask"
            } else if row.owner == "assistant" {
                "issue"
            } else {
                "personal_todo"
            };
            let mapped_first_done =
                (mapped_work_status == "done").then_some(row.done_at.unwrap_or(row.updated));
            let mapped_closure_kind = (mapped_work_status == "done").then(|| "manual".to_owned());
            thread_work::ActiveModel {
                room_id: Set(existing.room_id),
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
                parent_thread_id: Set(parent_thread_id),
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
                fixed_by_thread_id: Set(fixed_by_thread_id),
                runner: Set(row.runner.clone()),
                next: Set(row.next.clone()),
                unit: Set(row.unit.clone()),
                session: Set(row.session.clone()),
                requested: Set(row.requested.clone()),
                origin_room: Set(row.room),
                ultra_run: Set(row.ultra_run.clone()),
                turn_file: Set(row.turn_file.clone()),
                requested_by: Set(row.requested_by.clone()),
                assignee_kind: Set(assignee.kind_str().to_owned()),
                assignee_agent_id: Set(assignee.agent_id().map(|a| a.as_str().to_owned())),
                work_status: Set(Some(mapped_work_status.to_owned())),
                first_done_at: Set(mapped_first_done),
                child_required: Set(true),
                work_kind: Set(mapped_work_kind.to_owned()),
                closure_kind: Set(mapped_closure_kind),
                ..Default::default()
            }
            .update(&self.txn)
            .await?;
        }
        Ok(())
    }

    /// Replaces archived rows: each row of `table` of the database `source` at the ordinal and
    /// rowid given takes the given key and values (the source's row as it is now).
    ///
    /// # Errors
    ///
    /// [`DbError::NotArchived`] when no row is archived there (nothing is then replaced), and
    /// [`DbError::Query`].
    pub async fn rearchive(
        &self,
        source: &str,
        table: &str,
        rows: &[ArchivedRow],
    ) -> Result<(), DbError> {
        for row in rows {
            let done = import_row::Entity::update_many()
                .col_expr(import_row::Column::Key, Expr::value(row.key.clone()))
                .col_expr(import_row::Column::Row, Expr::value(row.json().to_owned()))
                .filter(import_row::Column::Source.eq(source))
                .filter(import_row::Column::Tbl.eq(table))
                .filter(import_row::Column::Ordinal.eq(row.ordinal))
                .filter(import_row::Column::Rowid.eq(row.rowid))
                .exec(&self.txn)
                .await?;
            if done.rows_affected != 1 {
                return Err(DbError::NotArchived {
                    database: source.to_owned(),
                    table: table.to_owned(),
                    ordinal: row.ordinal,
                });
            }
        }
        Ok(())
    }

    /// The files of the chat whose path in the uploads folder is one of `names`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn files_by_stored_name(
        &self,
        names: &[String],
    ) -> Result<Vec<ImportedFile>, DbError> {
        let mut found = Vec::with_capacity(names.len());
        for chunk in names.chunks(KEYS) {
            let ids: Vec<i64> = file::Entity::find()
                .filter(file::Column::StoredName.is_in(chunk.iter().cloned()))
                .all(&self.txn)
                .await?
                .into_iter()
                .map(|row| row.id)
                .collect();
            found.extend(self.files_by_id(&ids).await?);
        }
        Ok(found)
    }

    /// The notes whose `uid` is one of `uids`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn notes_by_uid(&self, uids: &[String]) -> Result<Vec<ImportedNote>, DbError> {
        let mut found = Vec::with_capacity(uids.len());
        for chunk in uids.chunks(KEYS) {
            let ids: Vec<i64> = note::Entity::find()
                .filter(note::Column::Uid.is_in(chunk.iter().cloned()))
                .all(&self.txn)
                .await?
                .into_iter()
                .map(|row| row.id)
                .collect();
            found.extend(self.notes_by_id(&ids).await?);
        }
        Ok(found)
    }

    /// Every file an import recorded, by tree and path.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn recorded_files(&self) -> Result<Vec<FileRecord>, DbError> {
        Ok(import_file::Entity::find()
            .order_by_asc(import_file::Column::Tree)
            .order_by_asc(import_file::Column::Path)
            .all(&self.txn)
            .await?
            .into_iter()
            .map(|row| FileRecord {
                tree: row.tree,
                path: row.path,
                bytes: u64::try_from(row.bytes).unwrap_or(0),
                sha256: row.sha256,
            })
            .collect())
    }

    /// Every import recorded, in the order they ran.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], and [`DbError::InstantOutOfRange`] for a time that is not one.
    pub async fn runs(&self) -> Result<Vec<RunRecord>, DbError> {
        import_run::Entity::find()
            .order_by_asc(import_run::Column::Id)
            .all(&self.txn)
            .await?
            .into_iter()
            .map(|row| {
                Ok(RunRecord {
                    ran_at: instant(row.ran_at)?,
                    version: row.version,
                    input: row.input,
                    sources: row.sources,
                    report: row.report,
                })
            })
            .collect()
    }
}
