// License: PolyForm-Noncommercial-1.0.0

//! `work_item_evidence`: typed proof and provenance records attached to a work item.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One typed evidence or provenance record attached to a work item.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "work_item_evidence")]
pub(crate) struct Model {
    /// Evidence row identifier.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// Work item thread identifier (`rooms.id`).
    pub(crate) thread_id: i64,
    /// Evidence kind (`pr`, `ci_suite`, `commit`, `in_build`, `deployed`, `approval`, `artifact`).
    pub(crate) kind: String,
    /// Canonical URI identifying the proof object.
    pub(crate) external_uri: String,
    /// Optional external reference key (for example `github:owner/repo#42`).
    pub(crate) external_id: Option<String>,
    /// Optional commit SHA linked to the evidence.
    pub(crate) commit_sha: Option<String>,
    /// Observed state (`open`, `pending`, `passed`, `failed`, `merged`, `closed`, `reverted`).
    pub(crate) state: String,
    /// Trust provenance (`verified_external`, `verified_human`, `kernel_observed`, `unverified_claim`).
    pub(crate) trust_level: String,
    /// Source plugin or subsystem identifier.
    pub(crate) source_plugin: String,
    /// Structured metadata JSON payload.
    pub(crate) payload_json: String,
    /// Observation timestamp in epoch milliseconds.
    pub(crate) observed_at_ms: i64,
    /// Last update timestamp in epoch milliseconds.
    pub(crate) updated_at_ms: i64,
}

impl ActiveModelBehavior for ActiveModel {}
