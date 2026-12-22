//! Typed DTOs for `/api/plugins/beliefs/*`.

use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// An ask the plugin watches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WatchedAskView {
    /// The task asking.
    pub task_id: i64,
    /// The ask's action line (or question).
    pub label: String,
    /// What it waits on: it is settled once every one of these has moved on.
    pub waits_on: Vec<String>,
}

/// What the plugin holds now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BeliefsSummary {
    /// Whether settled asks are taken down (else only receipted).
    pub close_stale_asks: bool,
    /// The asks watched, by task.
    pub watched_asks: Vec<WatchedAskView>,
    /// Facts believed from chat.
    pub chat_beliefs: usize,
    /// Claims from chat kept but not believed (an assistant's own, or an untrusted source's).
    pub held_claims: usize,
}

/// What became of one ask.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptView {
    /// The task whose ask it was.
    pub task_id: i64,
    /// `withdrawn`, `already_closed`, `settled` (closing is off) or `may_be_stale`.
    pub outcome: String,
    /// The ask's action line (or question).
    pub label: String,
    /// What settled it.
    pub note: String,
    /// When (unix seconds).
    pub at: i64,
}

/// The latest receipts, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptsResponse {
    /// The receipts.
    pub receipts: Vec<ReceiptView>,
}

/// Query for `GET /api/plugins/beliefs/receipts`.
#[derive(Clone, Debug, Default, Deserialize, IntoParams, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptsQuery {
    /// How many (1 to 200, 50 when left out).
    pub limit: Option<u64>,
}

/// Body of `POST /api/plugins/beliefs/sweep`.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SweepRequest {
    /// Only say what would be settled; change nothing.
    #[serde(default)]
    pub dry_run: bool,
}

/// An ask a sweep found settled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettledView {
    /// The task asking.
    pub task_id: i64,
    /// The ask's action line (or question).
    pub label: String,
    /// What became of each thing it waited on.
    pub reasons: Vec<String>,
    /// Every one fell to a structured fact, so it may be taken down.
    pub structured: bool,
}

/// What a sweep came to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SweepResponse {
    /// Asks waiting on the person.
    pub waiting: usize,
    /// Of those, the ones watched.
    pub watched: usize,
    /// Asks found settled.
    pub settled: Vec<SettledView>,
    /// Asks taken down (none on a dry run).
    pub withdrawn: usize,
}

/// Body of `POST /api/plugins/beliefs/config`.
#[derive(Clone, Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BeliefsConfigRequest {
    /// Take settled asks down (else only receipt them).
    pub close_stale_asks: bool,
}
