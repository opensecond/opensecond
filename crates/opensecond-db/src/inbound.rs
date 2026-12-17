//! The inbound MCP gateway's client grants (`inbound_mcp_clients`) and the owner's connector
//! requests (`connector_requests`), ADR 0046 Server PR 4.
//!
//! A grant keeps only the SHA-256 of its bearer token: the token itself is shown to the owner
//! once, when the grant is made, and is never stored. Revoking a grant keeps its row (with
//! `revoked_at`), so the ledger rows it wrote still name a client; a revoked grant's token
//! never matches again.

use jiff::Timestamp;
use sea_orm::ActiveValue::{NotSet, Set};
use sea_orm::{
    ActiveModelTrait as _, ColumnTrait as _, DatabaseConnection, EntityTrait, QueryFilter as _,
    QueryOrder as _,
};

use crate::DbError;
use crate::entity::{connector_request, inbound_mcp_client};
use crate::time::{instant, millis};

/// A new grant, as it is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewInboundClient {
    /// The owner's name for the client.
    pub name: String,
    /// Its public id.
    pub client_id: String,
    /// The Spaces it may act in.
    pub spaces: Vec<i64>,
    /// What it may do (`mcp:read`, `mcp:tools`).
    pub scopes: Vec<String>,
    /// The SHA-256 of its bearer token, hex.
    pub token_hash: String,
}

/// One grant, as it is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundClient {
    /// Its id.
    pub id: i64,
    /// The owner's name for the client.
    pub name: String,
    /// Its public id.
    pub client_id: String,
    /// The Spaces it may act in.
    pub spaces: Vec<i64>,
    /// What it may do.
    pub scopes: Vec<String>,
    /// When it was made.
    pub created_at: Timestamp,
    /// When it last called.
    pub last_used_at: Option<Timestamp>,
    /// When the owner revoked it.
    pub revoked_at: Option<Timestamp>,
}

impl InboundClient {
    /// Whether it may still call.
    #[must_use]
    pub const fn active(&self) -> bool {
        self.revoked_at.is_none()
    }
}

/// Reads and writes the inbound clients' grants.
#[derive(Clone, Debug)]
pub struct InboundClientStore {
    conn: DatabaseConnection,
}

impl InboundClientStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Writes `new` at `at`; the grant as it is now.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] (a client id or token hash already taken, too).
    pub async fn create(
        &self,
        new: &NewInboundClient,
        at: Timestamp,
    ) -> Result<InboundClient, DbError> {
        let row = inbound_mcp_client::ActiveModel {
            id: NotSet,
            name: Set(new.name.clone()),
            client_id: Set(new.client_id.clone()),
            space_ids_json: Set(json_of(&new.spaces)),
            scopes_json: Set(json_of(&new.scopes)),
            token_hash: Set(new.token_hash.clone()),
            created_at_ms: Set(millis(at)),
            last_used_at_ms: Set(None),
            revoked_at_ms: Set(None),
        }
        .insert(&self.conn)
        .await?;
        client_of(row)
    }

    /// Every grant, revoked ones too, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn list(&self) -> Result<Vec<InboundClient>, DbError> {
        inbound_mcp_client::Entity::find()
            .order_by_asc(inbound_mcp_client::Column::Id)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(client_of)
            .collect()
    }

    /// The grant whose token hashes to `token_hash`, revoked or not.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn by_token_hash(&self, token_hash: &str) -> Result<Option<InboundClient>, DbError> {
        inbound_mcp_client::Entity::find()
            .filter(inbound_mcp_client::Column::TokenHash.eq(token_hash))
            .one(&self.conn)
            .await?
            .map(client_of)
            .transpose()
    }

    /// Notes that the grant `id` called at `at`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn touch(&self, id: i64, at: Timestamp) -> Result<(), DbError> {
        inbound_mcp_client::Entity::update_many()
            .col_expr(
                inbound_mcp_client::Column::LastUsedAtMs,
                sea_orm::sea_query::Expr::value(millis(at)),
            )
            .filter(inbound_mcp_client::Column::Id.eq(id))
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// Revokes the grant `id` at `at` (a grant already revoked keeps its first instant);
    /// whether there is such a grant.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn revoke(&self, id: i64, at: Timestamp) -> Result<bool, DbError> {
        let Some(row) = inbound_mcp_client::Entity::find_by_id(id)
            .one(&self.conn)
            .await?
        else {
            return Ok(false);
        };
        if row.revoked_at_ms.is_none() {
            let mut active: inbound_mcp_client::ActiveModel = row.into();
            active.revoked_at_ms = Set(Some(millis(at)));
            active.update(&self.conn).await?;
        }
        Ok(true)
    }
}

/// A connector request's status.
pub const REQUEST_STATUSES: [&str; 4] = ["requested", "planned", "available", "declined"];

/// A new connector request, as it is written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewConnectorRequest {
    /// What it is called.
    pub name: String,
    /// Where it lives.
    pub url: Option<String>,
    /// Intended use or details.
    pub notes: Option<String>,
    /// The catalog category it would go in.
    pub category: Option<String>,
}

/// One connector request, as it is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorRequest {
    /// Its id.
    pub id: i64,
    /// What it is called.
    pub name: String,
    /// Where it lives.
    pub url: Option<String>,
    /// Intended use or details.
    pub notes: Option<String>,
    /// The catalog category it would go in.
    pub category: Option<String>,
    /// One of [`REQUEST_STATUSES`].
    pub status: String,
    /// When it was asked for.
    pub created_at: Timestamp,
    /// When it last changed.
    pub updated_at: Timestamp,
}

/// Reads and writes the owner's connector requests.
#[derive(Clone, Debug)]
pub struct ConnectorRequestStore {
    conn: DatabaseConnection,
}

impl ConnectorRequestStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Writes `new` at `at`, `requested`; the request as it is now.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn create(
        &self,
        new: &NewConnectorRequest,
        at: Timestamp,
    ) -> Result<ConnectorRequest, DbError> {
        let row = connector_request::ActiveModel {
            id: NotSet,
            name: Set(new.name.clone()),
            url: Set(new.url.clone()),
            notes: Set(new.notes.clone()),
            category: Set(new.category.clone()),
            status: Set(REQUEST_STATUSES[0].to_owned()),
            created_at_ms: Set(millis(at)),
            updated_at_ms: Set(millis(at)),
        }
        .insert(&self.conn)
        .await?;
        request_of(row)
    }

    /// Every request, newest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn list(&self) -> Result<Vec<ConnectorRequest>, DbError> {
        connector_request::Entity::find()
            .order_by_desc(connector_request::Column::Id)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(request_of)
            .collect()
    }

    /// Deletes the request `id`; whether there was one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete(&self, id: i64) -> Result<bool, DbError> {
        let deleted = connector_request::Entity::delete_by_id(id)
            .exec(&self.conn)
            .await?;
        Ok(deleted.rows_affected > 0)
    }
}

fn json_of<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "[]".to_owned())
}

fn client_of(row: inbound_mcp_client::Model) -> Result<InboundClient, DbError> {
    let spaces = serde_json::from_str(&row.space_ids_json).map_err(|_| DbError::CorruptValue {
        column: "inbound_mcp_clients.space_ids_json",
        value: row.space_ids_json.clone(),
    })?;
    let scopes = serde_json::from_str(&row.scopes_json).map_err(|_| DbError::CorruptValue {
        column: "inbound_mcp_clients.scopes_json",
        value: row.scopes_json.clone(),
    })?;
    Ok(InboundClient {
        id: row.id,
        name: row.name,
        client_id: row.client_id,
        spaces,
        scopes,
        created_at: instant(row.created_at_ms)?,
        last_used_at: row.last_used_at_ms.map(instant).transpose()?,
        revoked_at: row.revoked_at_ms.map(instant).transpose()?,
    })
}

fn request_of(row: connector_request::Model) -> Result<ConnectorRequest, DbError> {
    Ok(ConnectorRequest {
        id: row.id,
        name: row.name,
        url: row.url,
        notes: row.notes,
        category: row.category,
        status: row.status,
        created_at: instant(row.created_at_ms)?,
        updated_at: instant(row.updated_at_ms)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Database, DatabaseUrl};

    async fn db() -> (tempfile::TempDir, Database) {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("inbound.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        (dir, db)
    }

    #[tokio::test]
    async fn a_grant_is_found_by_its_token_hash_used_and_revoked_once() {
        let (_dir, db) = db().await;
        let store = db.inbound_clients();
        let at = Timestamp::from_second(1_000).unwrap();
        let made = store
            .create(
                &NewInboundClient {
                    name: "Desk assistant".to_owned(),
                    client_id: "ic_1".to_owned(),
                    spaces: vec![1, 2],
                    scopes: vec!["mcp:read".to_owned()],
                    token_hash: "aa".to_owned(),
                },
                at,
            )
            .await
            .unwrap();
        assert!(made.active());
        assert_eq!(made.spaces, [1, 2]);
        assert_eq!(store.by_token_hash("bb").await.unwrap(), None);
        let found = store.by_token_hash("aa").await.unwrap().unwrap();
        assert_eq!(found.client_id, "ic_1");
        let later = Timestamp::from_second(2_000).unwrap();
        store.touch(made.id, later).await.unwrap();
        assert!(store.revoke(made.id, later).await.unwrap());
        assert!(
            store
                .revoke(made.id, Timestamp::from_second(3_000).unwrap())
                .await
                .unwrap()
        );
        assert!(!store.revoke(99, later).await.unwrap());
        let listed = store.list().await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].last_used_at, Some(later));
        assert_eq!(
            listed[0].revoked_at,
            Some(later),
            "the first revocation stays"
        );
        assert!(!listed[0].active());
    }

    #[tokio::test]
    async fn requests_are_listed_newest_first_and_deleted() {
        let (_dir, db) = db().await;
        let store = db.connector_requests();
        let at = Timestamp::from_second(1_000).unwrap();
        let first = store
            .create(
                &NewConnectorRequest {
                    name: "Asana".to_owned(),
                    ..NewConnectorRequest::default()
                },
                at,
            )
            .await
            .unwrap();
        let second = store
            .create(
                &NewConnectorRequest {
                    name: "Airtable".to_owned(),
                    url: Some("https://airtable.example.com".to_owned()),
                    notes: Some("Our content calendar".to_owned()),
                    category: Some("docs_storage".to_owned()),
                },
                at,
            )
            .await
            .unwrap();
        assert_eq!(second.status, "requested");
        let ids: Vec<i64> = store.list().await.unwrap().iter().map(|r| r.id).collect();
        assert_eq!(ids, [second.id, first.id]);
        assert!(store.delete(first.id).await.unwrap());
        assert!(!store.delete(first.id).await.unwrap());
        assert_eq!(store.list().await.unwrap().len(), 1);
    }
}
