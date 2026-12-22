//! Goal links (`goal_links`): which Spaces, Channels and task subtrees serve each goal. The
//! goals themselves are kept in `settings`; a link outlives nothing it points at (a Space's
//! deletion and a goal's removal take theirs away).

use jiff::Timestamp;
use opensecond_core::task::GoalId;
use opensecond_core::task::compass::{GoalLink, LinkKind};
use sea_orm::ActiveValue::Set;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ColumnTrait as _, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter as _,
    QueryOrder as _, TransactionTrait as _,
};

use crate::DbError;
use crate::entity::{goal_link, thread_work};
use crate::time::millis;

/// Reads and writes goal links.
#[derive(Clone, Debug)]
pub struct GoalLinkStore {
    conn: DatabaseConnection,
}

fn from_row(row: &goal_link::Model) -> Option<GoalLink> {
    Some(GoalLink {
        goal: GoalId::new(row.goal_id),
        kind: LinkKind::parse(&row.target_kind)?,
        target: row.target_id.parse().ok()?,
    })
}

async fn insert(
    conn: &impl ConnectionTrait,
    link: GoalLink,
    at: Timestamp,
) -> Result<bool, DbError> {
    use sea_orm::QuerySelect as _;
    let thread_id = match link.kind {
        LinkKind::Task => {
            thread_work::Entity::find()
                .select_only()
                .column(thread_work::Column::RoomId)
                .filter(thread_work::Column::TaskId.eq(link.target))
                .into_tuple::<i64>()
                .one(conn)
                .await?
        }
        LinkKind::Space | LinkKind::Channel => None,
    };
    let done = goal_link::Entity::insert(goal_link::ActiveModel {
        goal_id: Set(link.goal.get()),
        target_kind: Set(link.kind.as_str().to_owned()),
        target_id: Set(link.target.to_string()),
        thread_id: Set(thread_id),
        created_at_ms: Set(millis(at)),
    })
    .on_conflict(
        OnConflict::columns([
            goal_link::Column::GoalId,
            goal_link::Column::TargetKind,
            goal_link::Column::TargetId,
        ])
        .do_nothing()
        .to_owned(),
    )
    .exec_without_returning(conn)
    .await?;
    Ok(done > 0)
}

impl GoalLinkStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Every link, by goal, then kind, then target.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn all(&self) -> Result<Vec<GoalLink>, DbError> {
        let mut links: Vec<GoalLink> = goal_link::Entity::find()
            .order_by_asc(goal_link::Column::GoalId)
            .all(&self.conn)
            .await?
            .into_iter()
            .filter_map(|row| from_row(&row))
            .collect();
        links.sort();
        Ok(links)
    }

    /// The links of `goal`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn of_goal(&self, goal: GoalId) -> Result<Vec<GoalLink>, DbError> {
        let mut links: Vec<GoalLink> = goal_link::Entity::find()
            .filter(goal_link::Column::GoalId.eq(goal.get()))
            .all(&self.conn)
            .await?
            .into_iter()
            .filter_map(|row| from_row(&row))
            .collect();
        links.sort();
        Ok(links)
    }

    /// Links a goal; `false` when it already was.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn add(&self, link: GoalLink, at: Timestamp) -> Result<bool, DbError> {
        insert(&self.conn, link, at).await
    }

    /// Unlinks a goal; `false` when it wasn't linked.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn remove(&self, link: GoalLink) -> Result<bool, DbError> {
        Ok(goal_link::Entity::delete_many()
            .filter(goal_link::Column::GoalId.eq(link.goal.get()))
            .filter(goal_link::Column::TargetKind.eq(link.kind.as_str()))
            .filter(goal_link::Column::TargetId.eq(link.target.to_string()))
            .exec(&self.conn)
            .await?
            .rows_affected
            > 0)
    }

    /// Replaces every link of `goal` with `links`, in one transaction.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn replace(
        &self,
        goal: GoalId,
        links: &[GoalLink],
        at: Timestamp,
    ) -> Result<(), DbError> {
        let txn = self.conn.begin().await?;
        goal_link::Entity::delete_many()
            .filter(goal_link::Column::GoalId.eq(goal.get()))
            .exec(&txn)
            .await?;
        for link in links {
            insert(&txn, GoalLink { goal, ..*link }, at).await?;
        }
        txn.commit().await?;
        Ok(())
    }

    /// Removes every link of `goal` (the goal is gone).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn drop_goal(&self, goal: GoalId) -> Result<u64, DbError> {
        Ok(goal_link::Entity::delete_many()
            .filter(goal_link::Column::GoalId.eq(goal.get()))
            .exec(&self.conn)
            .await?
            .rows_affected)
    }

    /// Removes every link to `target` of `kind` (it is gone).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn drop_target(&self, kind: LinkKind, target: i64) -> Result<u64, DbError> {
        drop_target(&self.conn, kind, target).await
    }
}

/// Removes every link to `target` of `kind`, on `conn` (a transaction of a deletion).
pub(crate) async fn drop_target(
    conn: &impl ConnectionTrait,
    kind: LinkKind,
    target: i64,
) -> Result<u64, DbError> {
    Ok(goal_link::Entity::delete_many()
        .filter(goal_link::Column::TargetKind.eq(kind.as_str()))
        .filter(goal_link::Column::TargetId.eq(target.to_string()))
        .exec(conn)
        .await?
        .rows_affected)
}
