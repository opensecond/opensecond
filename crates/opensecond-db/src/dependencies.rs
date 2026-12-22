//! What waits on which connection (ADR 0046 Section 4): `dependency_links`, one row per task,
//! plan step or routine and the connection and capability it needs; and `connection_outages`,
//! each connection the server last saw out, so the lifecycle acts on each change once.
//!
//! A link is `observed` when the gate let a call through for a task (and the step it was on),
//! or `declared` by a routine from what it reads. Declared links are kept in step with the
//! connections there are: [`DependencyStore::declare`] replaces a subject's declared links
//! with exactly the ones given, and never touches an observed one.

use std::collections::BTreeSet;

use jiff::Timestamp;
use sea_orm::ActiveValue::Set;
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ColumnTrait as _, DatabaseConnection, EntityTrait, QueryFilter as _, QueryOrder as _,
    TransactionTrait as _,
};

use crate::DbError;
use crate::entity::{connection_outage, dependency_link, thread_work};
use crate::time::{instant, millis};

/// What needs a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SubjectKind {
    /// A task (its id: `42`).
    Task,
    /// One step of a task's plan (its id: `42:3`).
    PlanStep,
    /// A routine (its id: `morning_brief`).
    Routine,
}

impl SubjectKind {
    /// Its word, as stored and sent.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::PlanStep => "plan_step",
            Self::Routine => "routine",
        }
    }

    /// The kind `word` names, if any.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        [Self::Task, Self::PlanStep, Self::Routine]
            .into_iter()
            .find(|kind| kind.as_str() == word)
    }
}

/// How a link came to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LinkOrigin {
    /// A routine said it reads through the connection.
    Declared,
    /// The gate saw a call for the subject go through it.
    Observed,
}

impl LinkOrigin {
    /// Its word, as stored and sent.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Declared => "declared",
            Self::Observed => "observed",
        }
    }

    fn parse(word: &str) -> Option<Self> {
        match word {
            "declared" => Some(Self::Declared),
            "observed" => Some(Self::Observed),
            _ => None,
        }
    }
}

/// One subject's need of one connection's capability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyLink {
    /// What needs it.
    pub subject_kind: SubjectKind,
    /// Its id (`42`, `42:3`, `morning_brief`).
    pub subject_id: String,
    /// The connection.
    pub connection_id: String,
    /// An action group or a plugin capability (`read`, `read_calendar`).
    pub capability: String,
    /// Declared or observed.
    pub origin: LinkOrigin,
    /// When it was first recorded.
    pub created_at: Timestamp,
    /// When a call last used it.
    pub last_used_at: Option<Timestamp>,
}

/// A connection the server last saw out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionOutage {
    /// The connection.
    pub connection_id: String,
    /// `auth_expired`, `paused` or `down`.
    pub reason: String,
    /// Its name when it went out.
    pub label: String,
    /// When it went out.
    pub since: Timestamp,
    /// Its Needs-you task, for a sign-in that expired.
    pub alert_task: Option<i64>,
    /// That task is out of sight while the owner's snooze lasts.
    pub alert_snoozed: bool,
}

/// Reads and writes what waits on which connection.
#[derive(Clone, Debug)]
pub struct DependencyStore {
    conn: DatabaseConnection,
}

impl DependencyStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    // ── Links ──

    /// Records that a call for `subject` used `connection_id`'s `capability` at `at`: a new
    /// observed link, or the link it already has (declared ones stay declared) used again.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn observe(
        &self,
        subject_kind: SubjectKind,
        subject_id: &str,
        connection_id: &str,
        capability: &str,
        at: Timestamp,
    ) -> Result<(), DbError> {
        let thread_id = resolve_dep_thread_id(&self.conn, subject_kind, subject_id).await?;
        dependency_link::Entity::insert(dependency_link::ActiveModel {
            subject_kind: Set(subject_kind.as_str().to_owned()),
            subject_id: Set(subject_id.to_owned()),
            connection_id: Set(connection_id.to_owned()),
            capability: Set(capability.to_owned()),
            origin: Set(LinkOrigin::Observed.as_str().to_owned()),
            thread_id: Set(thread_id),
            created_at_ms: Set(millis(at)),
            last_used_at_ms: Set(Some(millis(at))),
        })
        .on_conflict(
            OnConflict::columns([
                dependency_link::Column::SubjectKind,
                dependency_link::Column::SubjectId,
                dependency_link::Column::ConnectionId,
                dependency_link::Column::Capability,
            ])
            .update_column(dependency_link::Column::LastUsedAtMs)
            .to_owned(),
        )
        .exec_without_returning(&self.conn)
        .await?;
        Ok(())
    }

    /// Makes `subject`'s declared links exactly `wanted` (`(connection, capability)` pairs) at
    /// `at`: the ones it had and still wants keep their dates, the others go; observed links
    /// are left alone. Whether anything changed.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn declare(
        &self,
        subject_kind: SubjectKind,
        subject_id: &str,
        wanted: &BTreeSet<(String, String)>,
        at: Timestamp,
    ) -> Result<bool, DbError> {
        let txn = self.conn.begin().await?;
        let had: BTreeSet<(String, String)> = dependency_link::Entity::find()
            .filter(dependency_link::Column::SubjectKind.eq(subject_kind.as_str()))
            .filter(dependency_link::Column::SubjectId.eq(subject_id))
            .filter(dependency_link::Column::Origin.eq(LinkOrigin::Declared.as_str()))
            .all(&txn)
            .await?
            .into_iter()
            .map(|row| (row.connection_id, row.capability))
            .collect();
        let mut changed = false;
        for (connection, capability) in had.difference(wanted) {
            dependency_link::Entity::delete_many()
                .filter(dependency_link::Column::SubjectKind.eq(subject_kind.as_str()))
                .filter(dependency_link::Column::SubjectId.eq(subject_id))
                .filter(dependency_link::Column::ConnectionId.eq(connection.as_str()))
                .filter(dependency_link::Column::Capability.eq(capability.as_str()))
                .filter(dependency_link::Column::Origin.eq(LinkOrigin::Declared.as_str()))
                .exec(&txn)
                .await?;
            changed = true;
        }
        let thread_id = resolve_dep_thread_id(&txn, subject_kind, subject_id).await?;
        for (connection, capability) in wanted.difference(&had) {
            // An observed link of the same key becomes declared: the routine says so now.
            dependency_link::Entity::insert(dependency_link::ActiveModel {
                subject_kind: Set(subject_kind.as_str().to_owned()),
                subject_id: Set(subject_id.to_owned()),
                connection_id: Set(connection.clone()),
                capability: Set(capability.clone()),
                origin: Set(LinkOrigin::Declared.as_str().to_owned()),
                thread_id: Set(thread_id),
                created_at_ms: Set(millis(at)),
                last_used_at_ms: Set(None),
            })
            .on_conflict(
                OnConflict::columns([
                    dependency_link::Column::SubjectKind,
                    dependency_link::Column::SubjectId,
                    dependency_link::Column::ConnectionId,
                    dependency_link::Column::Capability,
                ])
                .update_column(dependency_link::Column::Origin)
                .to_owned(),
            )
            .exec_without_returning(&txn)
            .await?;
            changed = true;
        }
        txn.commit().await?;
        Ok(changed)
    }

    /// Every link, by connection, then subject.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`] or [`DbError::InstantOutOfRange`].
    pub async fn links(&self) -> Result<Vec<DependencyLink>, DbError> {
        dependency_link::Entity::find()
            .order_by_asc(dependency_link::Column::ConnectionId)
            .order_by_asc(dependency_link::Column::SubjectKind)
            .order_by_asc(dependency_link::Column::SubjectId)
            .order_by_asc(dependency_link::Column::Capability)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(link_from_row)
            .collect()
    }

    /// The links to `connection_id`, by subject.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`] or [`DbError::InstantOutOfRange`].
    pub async fn links_to(&self, connection_id: &str) -> Result<Vec<DependencyLink>, DbError> {
        dependency_link::Entity::find()
            .filter(dependency_link::Column::ConnectionId.eq(connection_id))
            .order_by_asc(dependency_link::Column::SubjectKind)
            .order_by_asc(dependency_link::Column::SubjectId)
            .order_by_asc(dependency_link::Column::Capability)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(link_from_row)
            .collect()
    }

    /// Forgets every link to `connection_id` (it was disconnected).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn forget_connection(&self, connection_id: &str) -> Result<(), DbError> {
        dependency_link::Entity::delete_many()
            .filter(dependency_link::Column::ConnectionId.eq(connection_id))
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    // ── Outages ──

    /// Every connection the server last saw out.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn outages(&self) -> Result<Vec<ConnectionOutage>, DbError> {
        connection_outage::Entity::find()
            .order_by_asc(connection_outage::Column::ConnectionId)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(outage_from_row)
            .collect()
    }

    /// The outage of `connection_id`, if it is out.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn outage(&self, connection_id: &str) -> Result<Option<ConnectionOutage>, DbError> {
        connection_outage::Entity::find_by_id(connection_id.to_owned())
            .one(&self.conn)
            .await?
            .map(outage_from_row)
            .transpose()
    }

    /// Writes `outage`, over the one the connection had.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] (a reason the table doesn't take, too).
    pub async fn put_outage(&self, outage: &ConnectionOutage) -> Result<(), DbError> {
        use sea_orm::QuerySelect as _;
        let alert_thread_id = match outage.alert_task {
            Some(task_id) => {
                thread_work::Entity::find()
                    .select_only()
                    .column(thread_work::Column::RoomId)
                    .filter(thread_work::Column::TaskId.eq(task_id))
                    .into_tuple::<i64>()
                    .one(&self.conn)
                    .await?
            }
            None => None,
        };
        connection_outage::Entity::insert(connection_outage::ActiveModel {
            connection_id: Set(outage.connection_id.clone()),
            reason: Set(outage.reason.clone()),
            label: Set(outage.label.clone()),
            since_ms: Set(millis(outage.since)),
            alert_task: Set(outage.alert_task),
            alert_thread_id: Set(alert_thread_id),
            alert_snoozed: Set(i32::from(outage.alert_snoozed)),
        })
        .on_conflict(
            OnConflict::column(connection_outage::Column::ConnectionId)
                .update_columns([
                    connection_outage::Column::Reason,
                    connection_outage::Column::Label,
                    connection_outage::Column::SinceMs,
                    connection_outage::Column::AlertTask,
                    connection_outage::Column::AlertThreadId,
                    connection_outage::Column::AlertSnoozed,
                ])
                .to_owned(),
        )
        .exec_without_returning(&self.conn)
        .await?;
        Ok(())
    }

    /// Ends the outage of `connection_id`; whether it had one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn end_outage(&self, connection_id: &str) -> Result<bool, DbError> {
        Ok(
            connection_outage::Entity::delete_by_id(connection_id.to_owned())
                .exec(&self.conn)
                .await?
                .rows_affected
                > 0,
        )
    }

    /// What the routine `routine` reads through a connection that is out: each declared or
    /// observed link of it to an outage, as `(connection, capability, label, reason)`, by
    /// connection.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn skipped_by(
        &self,
        routine: &str,
    ) -> Result<Vec<(String, String, String, String)>, DbError> {
        let outages = self.outages().await?;
        if outages.is_empty() {
            return Ok(Vec::new());
        }
        let links = dependency_link::Entity::find()
            .filter(dependency_link::Column::SubjectKind.eq(SubjectKind::Routine.as_str()))
            .filter(dependency_link::Column::SubjectId.eq(routine))
            .filter(
                dependency_link::Column::ConnectionId
                    .is_in(outages.iter().map(|o| o.connection_id.clone())),
            )
            .order_by_asc(dependency_link::Column::ConnectionId)
            .order_by_asc(dependency_link::Column::Capability)
            .all(&self.conn)
            .await?;
        Ok(links
            .into_iter()
            .filter_map(|link| {
                let outage = outages
                    .iter()
                    .find(|o| o.connection_id == link.connection_id)?;
                Some((
                    link.connection_id,
                    link.capability,
                    outage.label.clone(),
                    outage.reason.clone(),
                ))
            })
            .collect())
    }

    /// Marks the outage of `connection_id`'s Needs-you task snoozed or not.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set_alert_snoozed(
        &self,
        connection_id: &str,
        snoozed: bool,
    ) -> Result<(), DbError> {
        connection_outage::Entity::update_many()
            .col_expr(
                connection_outage::Column::AlertSnoozed,
                Expr::value(i32::from(snoozed)),
            )
            .filter(connection_outage::Column::ConnectionId.eq(connection_id))
            .exec(&self.conn)
            .await?;
        Ok(())
    }
}

async fn resolve_dep_thread_id(
    conn: &impl sea_orm::ConnectionTrait,
    subject_kind: SubjectKind,
    subject_id: &str,
) -> Result<Option<i64>, DbError> {
    use sea_orm::QuerySelect as _;
    let task_id: Option<i64> = match subject_kind {
        SubjectKind::Task => subject_id.parse().ok(),
        SubjectKind::PlanStep => subject_id
            .split(':')
            .next()
            .and_then(|head| head.parse().ok()),
        SubjectKind::Routine => None,
    };
    match task_id {
        Some(tid) => thread_work::Entity::find()
            .select_only()
            .column(thread_work::Column::RoomId)
            .filter(thread_work::Column::TaskId.eq(tid))
            .into_tuple::<i64>()
            .one(conn)
            .await
            .map_err(Into::into),
        None => Ok(None),
    }
}

fn link_from_row(row: dependency_link::Model) -> Result<DependencyLink, DbError> {
    Ok(DependencyLink {
        subject_kind: SubjectKind::parse(&row.subject_kind).ok_or_else(|| {
            DbError::CorruptValue {
                column: "dependency_links.subject_kind",
                value: row.subject_kind.clone(),
            }
        })?,
        origin: LinkOrigin::parse(&row.origin).ok_or_else(|| DbError::CorruptValue {
            column: "dependency_links.origin",
            value: row.origin.clone(),
        })?,
        subject_id: row.subject_id,
        connection_id: row.connection_id,
        capability: row.capability,
        created_at: instant(row.created_at_ms)?,
        last_used_at: row.last_used_at_ms.map(instant).transpose()?,
    })
}

fn outage_from_row(row: connection_outage::Model) -> Result<ConnectionOutage, DbError> {
    Ok(ConnectionOutage {
        connection_id: row.connection_id,
        reason: row.reason,
        label: row.label,
        since: instant(row.since_ms)?,
        alert_task: row.alert_task,
        alert_snoozed: row.alert_snoozed != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Database, DatabaseUrl};

    async fn store() -> (tempfile::TempDir, DependencyStore) {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("links.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        (dir, db.dependencies())
    }

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + seconds).unwrap()
    }

    fn pairs(items: &[(&str, &str)]) -> BTreeSet<(String, String)> {
        items
            .iter()
            .map(|(c, k)| ((*c).to_owned(), (*k).to_owned()))
            .collect()
    }

    #[tokio::test]
    async fn observed_links_are_kept_once_and_used_again() {
        let (_dir, store) = store().await;
        store
            .observe(SubjectKind::Task, "7", "gmail:work", "read", at(1))
            .await
            .unwrap();
        store
            .observe(SubjectKind::Task, "7", "gmail:work", "read", at(5))
            .await
            .unwrap();
        store
            .observe(SubjectKind::PlanStep, "7:2", "gmail:work", "read", at(5))
            .await
            .unwrap();
        let links = store.links_to("gmail:work").await.unwrap();
        assert_eq!(links.len(), 2);
        let task = links
            .iter()
            .find(|l| l.subject_kind == SubjectKind::Task)
            .unwrap();
        assert_eq!(task.origin, LinkOrigin::Observed);
        assert_eq!(task.created_at, at(1), "first seen");
        assert_eq!(task.last_used_at, Some(at(5)), "used again");
        store.forget_connection("gmail:work").await.unwrap();
        assert_eq!(store.links().await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn declared_links_follow_what_the_routine_reads_and_leave_observed_ones() {
        let (_dir, store) = store().await;
        store
            .observe(
                SubjectKind::Routine,
                "morning_brief",
                "slack:acme",
                "read",
                at(1),
            )
            .await
            .unwrap();
        let wanted = pairs(&[
            ("google-calendar:work", "read_calendar"),
            ("hands", "read_calendar"),
        ]);
        assert!(
            store
                .declare(SubjectKind::Routine, "morning_brief", &wanted, at(2))
                .await
                .unwrap()
        );
        assert!(
            !store
                .declare(SubjectKind::Routine, "morning_brief", &wanted, at(3))
                .await
                .unwrap(),
            "nothing changed"
        );
        // The Mac is unbound from the Space: its link goes, the observed one stays.
        let fewer = pairs(&[("google-calendar:work", "read_calendar")]);
        store
            .declare(SubjectKind::Routine, "morning_brief", &fewer, at(4))
            .await
            .unwrap();
        let links = store.links().await.unwrap();
        let keys: Vec<(&str, LinkOrigin)> = links
            .iter()
            .map(|l| (l.connection_id.as_str(), l.origin))
            .collect();
        assert_eq!(
            keys,
            [
                ("google-calendar:work", LinkOrigin::Declared),
                ("slack:acme", LinkOrigin::Observed)
            ]
        );
        assert_eq!(links[0].created_at, at(2), "kept its date");
    }

    #[tokio::test]
    async fn outages_are_kept_ended_and_read_as_what_a_routine_skips() {
        let (_dir, store) = store().await;
        store
            .declare(
                SubjectKind::Routine,
                "morning_brief",
                &pairs(&[
                    ("google-calendar:work", "read_calendar"),
                    ("slack:acme", "read_messages"),
                ]),
                at(1),
            )
            .await
            .unwrap();
        assert_eq!(store.skipped_by("morning_brief").await.unwrap().len(), 0);
        let outage = ConnectionOutage {
            connection_id: "google-calendar:work".to_owned(),
            reason: "auth_expired".to_owned(),
            label: "Google Calendar".to_owned(),
            since: at(2),
            alert_task: Some(9),
            alert_snoozed: false,
        };
        store.put_outage(&outage).await.unwrap();
        store
            .set_alert_snoozed("google-calendar:work", true)
            .await
            .unwrap();
        let kept = store.outage("google-calendar:work").await.unwrap().unwrap();
        assert!(kept.alert_snoozed);
        assert_eq!(kept.alert_task, Some(9));
        assert_eq!(
            store.skipped_by("morning_brief").await.unwrap(),
            [(
                "google-calendar:work".to_owned(),
                "read_calendar".to_owned(),
                "Google Calendar".to_owned(),
                "auth_expired".to_owned()
            )]
        );
        assert!(
            store
                .put_outage(&ConnectionOutage {
                    reason: "gone".to_owned(),
                    ..outage
                })
                .await
                .is_err()
        );
        assert!(store.end_outage("google-calendar:work").await.unwrap());
        assert!(!store.end_outage("google-calendar:work").await.unwrap());
        assert_eq!(store.outages().await.unwrap().len(), 0);
    }
}
