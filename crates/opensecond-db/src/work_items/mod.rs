// License: PolyForm-Noncommercial-1.0.0

//! Transactional store for the canonical work-item lifecycle (`thread_work` extensions + five
//! additive `work_item_*` tables), reusing `opensecond_core::work_item` for all pure rules.

mod evidence;
mod helpers;
mod mutations;
mod queries;
mod types;

use sea_orm::DatabaseConnection;

pub(crate) use helpers::{
    append_event_in_tx, record_thread_sync_in_tx, sync_lead_assignment_in_tx,
};
pub(crate) use mutations::reconcile_parent_in_tx;
pub use types::{
    ActivePrBinding, AddRelationInput, LinkPrBindingInput, LinkPrBindingOutcome, NewWorkCheck,
    NewWorkEvent, OwnerAcceptInput, OwnerAcceptOutcome, RecordEvidenceInput, RecordEvidenceOutcome,
    ResolveDoneInput, ResolveDoneOutcome, RevertBeforeShipInput, RevertBeforeShipOutcome,
    StoredWorkAssignment, StoredWorkCheck, StoredWorkEvent, StoredWorkEvidence, StoredWorkItem,
    StoredWorkRelation, TransitionStageInput, TransitionStageOutcome, UpdateWorkCheck,
    UpsertAssignmentInput, WorkItemBoardData, WorkItemBoardQuery, WorkItemChildSnapshot,
    WorkItemDetailRecord, WorkItemSnapshot, WorkItemStoreError,
};

/// Reads and writes canonical work-item lifecycle records, Definition-of-Done checks, verified
/// evidence, role assignments, directed relations, and immutable audit events.
#[derive(Clone, Debug)]
pub struct WorkItemStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl WorkItemStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }
}
