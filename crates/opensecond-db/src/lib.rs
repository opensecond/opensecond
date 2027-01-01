//! The OpenSecond server's database: SQLite through `SeaORM`.
//!
//! This is the only crate that knows the schema. Its tables are `SeaORM` entities, its schema
//! is made by migrations (the only SQL in the project, besides the backup's `VACUUM INTO` and
//! recall's full-text search), and
//! the server reaches it through stores ([`SessionStore`], [`PairingStore`], [`RoomStore`],
//! [`MessageStore`], [`SnapshotStore`], [`SettingStore`], [`LogStore`], [`EventStore`],
//! [`FileStore`], [`PushStore`], [`SecretLinkStore`], [`BuildStore`], [`BackupStore`],
//! [`NoteStore`], [`CorrectionStore`], [`RecallStore`], [`ConversationStore`], [`AgentStore`],
//! [`ApprovalStore`]) that take
//! and return `opensecond-core`'s types. Every operation that changes more than one row runs in one
//! transaction, and the app state is read in one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sea_orm::sqlx::sqlite::{SqliteJournalMode, SqliteSynchronous};
use sea_orm::{
    ConnectOptions, ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr,
    RuntimeErr, SqliteTransactionMode, Statement, TransactionOptions, TransactionTrait,
};
use sea_orm_migration::MigratorTrait;

mod accounts;
mod agents;
mod approvals;
mod archive_imports;
mod areas;
mod artifacts;
mod backup;
mod budget_ledger;
mod builds;
mod calendar;
mod calls;
mod chrome;
mod compute;
mod connections;
mod connectors;
mod conversation;
mod corrections;
mod dark;
mod delegation;
mod dependencies;
mod device_keys;
mod entity;
mod events;
mod external_plugins;
mod family;
mod files;
mod goal_links;
mod health_data;
#[cfg(feature = "legacy-import")]
pub mod import;
mod inbound;
mod lab;
mod links;
mod live_activities;
mod log_lines;
mod machines;
mod message_blocks;
mod message_proposals;
mod message_refs;
mod message_suggested_replies;
mod message_traces;
mod messages;
pub mod messaging;
mod migration;
mod notes;
mod paired_runners;
mod pairing;
mod pinned_messages;
pub mod plugin_sockets;
mod plugins;
mod pools;
mod prefix_ledger;
mod projects;
mod pulls;
mod push;
mod queued_messages;
mod recall;
mod release_builds;
mod room_cards;
mod room_context;
mod room_links;
mod room_notifications;
mod rooms;
mod runs;
mod scheduled_messages;
mod scopes;
mod secret_links;
mod sessions;
mod settings;
mod snapshot;
mod spaces;
mod sync_changes;
mod task_views;
mod tasks;
mod threads;
mod time;
mod token_leases;
mod turn_usage;
mod url;
mod vectors;
mod work_items;
mod workers;

pub use accounts::UsageStore;
pub use agents::{AgentStore, AgentStoreError, AgentThread, ThreadPlace};
pub use approvals::{
    ApprovalFilter, ApprovalStore, ApprovalStoreError, DecisionMade, OverCap, StepToUse,
    UNANSWERED, UNUSED,
};
pub use archive_imports::{
    ArchiveImportsError, ArchiveImportsOptions, ArchiveImportsSummary, archive_imports,
};
pub use areas::{AreaChange, AreaStore, AreaStoreError};
pub use artifacts::{ArtifactStore, AttachedBatch, NewArtifact, StoredArtifact, X_REPLY, is_media};
pub use backup::{BackupStore, verify_sqlite_integrity};
pub use budget_ledger::{
    BudgetLedgerError, BudgetLedgerStore, ReleasedBudgetReservation, ReservationKind,
    ReserveTurnRequest, SettledBudgetReservation, StoredBudgetReservation, StoredBudgetSnapshot,
    period_month,
};
pub use builds::BuildStore;
pub use calendar::{CalendarStore, DayEvent};
pub use calls::{CallStore, LiveCall};
pub use chrome::{ChromeAbout, ChromeProfileRow, ChromeStore};
pub use compute::{ComputeStore, StoredComputePolicy};
pub use connections::{
    ConnectionStore, LedgerCounts, LedgerEntry, LedgerRow, StoredConnectionState,
    StoredConnectorRouting, StoredPolicy,
};
pub use connectors::{ConnectorStore, StoredConnector};
pub use conversation::{ConversationStore, Said};
pub use corrections::{CorrectionStore, TrialEnd};
pub use dark::{DARK_FILE, DarkLine, DarkStore};
pub use delegation::{
    CancelDelegationDbResult, ClaimSlotOutcome, ClaimedRollupWake, ClaimedThread,
    CreateDelegationBatch, CreatedDelegationBatch, CreatedDelegationChild,
    DELEGATION_GROUP_BLOCK_KIND, DEPENDS_ON_LINK_KIND, DelegationDbError, DelegationStore,
    GroupTerminalCounts, NewDelegationChild, RecoverySweepData, RevokedThreadRecord,
    StoredDelegationGroup, StoredGroupChild, ThreadDelegationMeta, TransitionResult,
};
pub use dependencies::{
    ConnectionOutage, DependencyLink, DependencyStore, LinkOrigin, SubjectKind,
};
pub use device_keys::{DeviceKeyStore, KeyChange};
pub use events::EventStore;
pub use external_plugins::{
    ExternalPluginProbeUpdate, ExternalPluginStore, ExternalPluginStoreError, NewExternalPlugin,
    StoredExternalPlugin,
};
pub use family::{FamilyStore, HOME_ROOM};
pub use files::FileStore;
pub use goal_links::GoalLinkStore;
pub use health_data::HealthStore;
pub use inbound::{
    ConnectorRequest, ConnectorRequestStore, InboundClient, InboundClientStore,
    NewConnectorRequest, NewInboundClient, REQUEST_STATUSES,
};
pub use lab::{LabLabel, LabStore, MAX_LAB_LABELS, WakeCounts};
pub use links::{Link, LinkStore};
pub use live_activities::{LiveActivityDevice, LiveActivityStore};
pub use log_lines::LogStore;
pub use machines::{MachineStore, StoredSample};
pub use message_blocks::{MessageBlockStore, NewMessageBlock, StoredMessageBlock};
pub use message_proposals::{MessageProposalStore, StoredProposal};
pub use message_refs::MessageRefStore;
pub use message_suggested_replies::SuggestedReplyStore;
pub use message_traces::{MessageTraceStore, StoredTrace};
pub use messages::{AroundPage, MessageStore, TurnMark};
pub use messaging::{MailStore, SlackStore, VoiceNoteStore, WhatsAppStore};
pub use notes::{NoteStore, OwnerNote};
pub use paired_runners::{PairedRunner, PairedRunnerStore, RunnerPairing, RunnerRedemption};
pub use pairing::{PairingStore, Redemption};
pub use pinned_messages::{PinError, PinnedMessageStore};
pub use plugin_sockets::{
    RoomBadgeRow, RoomBadgeStore, SearchDocHit, SearchDocQuery, SearchDocRow, SearchDocStore,
};
pub use plugins::{
    AppliedPluginMigration, PluginMigrationInput, PluginStore, PluginStoreError, SettingNamespace,
    SqlValue, validate_plugin_sql,
};
pub use pools::{FailoverEventStore, FailoverQuery, PoolStore, StoredPool};
pub use prefix_ledger::{PrefixLedgerRow, PrefixLedgerStore, prefix_sha256};
pub use projects::{ProjectStore, ProjectStoreError};
pub use pulls::{PullStore, RemoteFile};
pub use push::PushStore;
pub use queued_messages::{HeldMessage, QueuedMessageStore};
pub use recall::{IndexBatch, RecallStore, TranscriptOffset};
pub use release_builds::{
    RecordBuildProvenanceInput, RecordBuildProvenanceOutcome, ReleaseBuildPlatform,
    ReleaseBuildStore, ReleaseBuildStoreError, StoredReleaseBuild, normalize_commit_sha,
};
pub use room_cards::{RoomCardStore, StoredRoomCard};
pub use room_context::RoomContextStore;
pub use room_links::{RoomLinkStore, StoredRoomLink};
pub use room_notifications::{RoomNotificationStore, StoredRoomNotificationPrefs};
pub use rooms::{
    DeletedRoom, NewBoundedThread, NewThreadRoom, RoomOwnerUpdate, RoomStore, RoomStoreError,
    ThreadStats,
};
pub use runs::{RunForensics, RunStore};
pub use scheduled_messages::{NewScheduledMessage, ScheduledMessageStore, StoredScheduledMessage};
pub use scopes::{NewChannel, NewExternal, ScopeStore, ScopeStoreError};
pub use secret_links::SecretLinkStore;
pub use sessions::SessionStore;
pub use settings::{
    EXTERNAL_MEMORY_SHARING, LEGACY_MODE_POLICY, LEGACY_REMOVED_AGENT_ACCOUNTS, MACHINE_ID,
    MODE_POLICY, OWNER_NAME, PRIMARY_MACHINE_ID, REMOVED_AGENT_ACCOUNTS, SettingKey, SettingStore,
    StoredExternalMemorySettings, WORKSPACE_ROLE, agent_session_key, hut_unattended_key,
    room_target_key, space_target_key,
};
pub use snapshot::{HistoryPage, RoomLine, Snapshot, SnapshotStore};
pub use spaces::{NewSpace, SpaceChange, SpaceRemoval, SpaceStore};
pub use sync_changes::{
    NewSyncChange, PruneOutcome, StoredSyncChange, SyncChangeStore, SyncMetadata,
};
pub use task_views::{StoredView, TaskViewStore, ViewChange};
pub use tasks::{
    AskHydrationRow, HistoryLine, LineKind, NewTask, NewTaskThread, StoredPlan, TaskLine,
    TaskStore, TaskStoreError, TrackedSessionCreated, TrackedSessionTask,
};
pub use threads::{Recorded, ThreadStore};
pub use token_leases::{
    DEFAULT_PRUNE_BATCH_SIZE, ExecutionTokenLeaseStore, LEASE_RETENTION_MS, TokenLeaseRecord,
};
pub use turn_usage::{TurnUsageRow, TurnUsageStore};
pub use url::{DatabaseUrl, InvalidDatabaseUrl};
pub use vectors::{
    VECS_FILE, VecDatabase, VecMigrationReport, migrate_legacy_vecs, vecs_path_for,
    verify_and_clear_legacy_vecs,
};
pub use work_items::{
    ActivePrBinding, AddRelationInput, LinkPrBindingInput, LinkPrBindingOutcome, NewWorkCheck,
    NewWorkEvent, OwnerAcceptInput, OwnerAcceptOutcome, RecordEvidenceInput, RecordEvidenceOutcome,
    ResolveDoneInput, ResolveDoneOutcome, RevertBeforeShipInput, RevertBeforeShipOutcome,
    StoredWorkAssignment, StoredWorkCheck, StoredWorkEvent, StoredWorkEvidence, StoredWorkItem,
    StoredWorkRelation, TransitionStageInput, TransitionStageOutcome, UpdateWorkCheck,
    UpsertAssignmentInput, WorkItemBoardData, WorkItemBoardQuery, WorkItemChildSnapshot,
    WorkItemDetailRecord, WorkItemSnapshot, WorkItemStore, WorkItemStoreError,
};
pub use workers::{Agent, AgentSeen, StreamPlace, WorkerStore, WorkingUnit};

/// Connections in the writer pool. SQLite runs one writer at a time; reads use the dedicated
/// read-only pool (`read_conn`) so burst reads do not queue behind writers.
const MAX_CONNECTIONS: u32 = 4;

/// Connections in the dedicated read-only WAL pool.
const READ_MAX_CONNECTIONS: u32 = 12;

/// SQLite `PRAGMA mmap_size`: 1 GiB so larger databases stay memory-mapped without page-fault churn.
const MMAP_SIZE: &str = "1073741824";

/// How long the database waits for other processes, at start-up and per statement.
#[derive(Clone, Copy, Debug)]
struct Timing {
    /// How long a statement waits for another connection's write before it fails.
    busy: Duration,
    /// How long opening and migrating wait, all told, for another process setting the same
    /// file up. Much longer than `busy`: a first start's migration is a one-off that may take
    /// a while on a slow or loaded disk, and the second start has nothing to do until it ends.
    startup: Duration,
}

impl Timing {
    /// What the server runs with.
    const SERVER: Self = Self {
        busy: Duration::from_secs(5),
        startup: Duration::from_secs(60),
    };
}

/// A statement slower than this is logged as a warning.
const SLOW_STATEMENT: Duration = Duration::from_secs(1);

/// Why the database could not do what was asked.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DbError {
    /// The database could not be opened.
    #[error("could not open the database")]
    Connect(#[source] DbErr),
    /// The schema could not be brought up to date.
    #[error("could not migrate the database")]
    Migrate(#[source] DbErr),
    /// There is no database file where one was expected.
    #[error("there is no database at {}", .0.display())]
    Missing(PathBuf),
    /// The file is a SQLite database, but not one this program made.
    #[error("{} is not an OpenSecond database", .0.display())]
    NotOpenSecond(PathBuf),
    /// The database's schema is older than this program's (only [`Database::open_existing`]
    /// refuses it; [`Database::connect`] brings it up to date).
    #[error("the database needs {0} migration(s) that the server applies when it starts")]
    Outdated(usize),
    /// A query failed.
    #[error("database query failed")]
    Query(#[from] DbErr),
    /// A stored hash is not 32 bytes long.
    #[error("stored hash is not 32 bytes long")]
    CorruptHash,
    /// A stored value is not one its column takes (a row changed by hand, or by a newer
    /// build).
    #[error("stored {column} is not one: {value:?}")]
    CorruptValue {
        /// The table and column, `table.column`.
        column: &'static str,
        /// The value as stored.
        value: String,
    },
    /// A stored instant is outside the range the server can work with.
    #[error("stored instant out of range: {0} ms since the epoch")]
    InstantOutOfRange(i64),
    /// An archived row is not in the archive's format.
    #[cfg(feature = "legacy-import")]
    #[error(transparent)]
    RowFormat(#[from] import::RowFormatError),
    /// An import's target is there already: an import builds a new file only.
    #[cfg(feature = "legacy-import")]
    #[error("{} is there already; an import makes a new database only", .0.display())]
    TargetExists(PathBuf),
    /// An archived row to replace is not in the archive.
    #[cfg(feature = "legacy-import")]
    #[error("no row of {database}.{table} is archived at {ordinal}")]
    NotArchived {
        /// The source database.
        database: String,
        /// The source table.
        table: String,
        /// The row's place.
        ordinal: i64,
    },
    /// The database is in use already (it has devices or browser profiles), where an unused one
    /// was expected.
    #[cfg(feature = "legacy-import")]
    #[error("{} is in use already (it has devices or browser profiles)", .0.display())]
    NotUnused(PathBuf),
    /// The database was served as another machine than the one a copy carries.
    #[cfg(feature = "legacy-import")]
    #[error("{} was served as machine {found}, not {carried}", .path.display())]
    OtherMachine {
        /// The database.
        path: PathBuf,
        /// The machine it was served as.
        found: String,
        /// The machine the copy carries.
        carried: String,
    },
    /// A copy did not end with the rows it started with.
    #[error("copied {expected} row(s) of {table} but found {found}")]
    CopyMismatch {
        /// The table.
        table: &'static str,
        /// The rows copied.
        expected: u64,
        /// The rows found after the copy.
        found: u64,
    },
    /// A setting's value is not JSON of its key's type (or could not be written as JSON).
    #[error("the setting {key} is not of its type")]
    Setting {
        /// The setting's key.
        key: String,
        /// Why not.
        #[source]
        source: serde_json::Error,
    },
    /// An assistant message was written without an explicit `author_agent_id`.
    #[error("assistant messages require an author_agent_id")]
    MissingAssistantAttribution,
}

/// Tracks database writes via SQLite's `PRAGMA data_version` on a dedicated read-only
/// connection that never performs writes.
///
/// Any commit that modifies database pages — whether from another connection in this process's
/// pool or from an external process — changes the value reported by SQLite. Reads stay in RAM
/// against the WAL-index header and do not advance for zero-row no-op transactions.
#[derive(Clone, Debug)]
pub struct DbVersionProbe {
    inner: Arc<DbVersionProbeInner>,
}

#[derive(Debug)]
struct DbVersionProbeInner {
    conn: DatabaseConnection,
    state: tokio::sync::Mutex<ProbeState>,
}

#[derive(Debug)]
struct ProbeState {
    last_raw: Option<i64>,
    monotonic: u64,
}

impl DbVersionProbe {
    fn new(conn: DatabaseConnection) -> Self {
        Self {
            inner: Arc::new(DbVersionProbeInner {
                conn,
                state: tokio::sync::Mutex::new(ProbeState {
                    last_raw: None,
                    monotonic: 1,
                }),
            }),
        }
    }

    /// Returns a monotonically increasing version number that advances whenever another
    /// connection commits a write modifying database pages.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] if `PRAGMA data_version` fails or returns an unexpected row.
    pub async fn data_version(&self) -> Result<u64, DbError> {
        let mut state = self.inner.state.lock().await;
        let row = self
            .inner
            .conn
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "PRAGMA data_version",
            ))
            .await?;
        let raw = row
            .ok_or_else(|| DbErr::Custom("PRAGMA data_version returned no row".to_owned()))?
            .try_get_by_index::<i64>(0)?;
        if state.last_raw != Some(raw) {
            if state.last_raw.is_some() {
                state.monotonic = state.monotonic.wrapping_add(1);
            }
            state.last_raw = Some(raw);
        }
        Ok(state.monotonic)
    }

    /// Returns a handle to the dedicated connection that detects committed writes via SQLite's
    /// `PRAGMA data_version` (and hosts silent telemetry writes that must not bust state caches).
    pub(crate) fn silent_writer(&self) -> DatabaseConnection {
        self.inner.conn.clone()
    }

    async fn close(&self) -> Result<(), DbError> {
        Ok(self.inner.conn.clone().close().await?)
    }
}

/// The database: a pool of connections with its schema up to date. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Database {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
    probe: DbVersionProbe,
    vecs: vectors::VecsHandle,
    /// The database's file.
    path: PathBuf,
}

impl Database {
    /// Opens the database at `url`, making the file if it is not there, and applies the
    /// migrations it lacks, all in one transaction: a failed or interrupted migration leaves
    /// the file as it was, and of two processes starting at once the second waits for the
    /// first and then finds nothing to do.
    ///
    /// Every connection enforces foreign keys, uses the write-ahead log (readers do not wait
    /// for the writer) and waits up to a few seconds for another connection's write.
    ///
    /// # Errors
    ///
    /// [`DbError::Connect`] or [`DbError::Migrate`].
    pub async fn connect(url: &DatabaseUrl) -> Result<Self, DbError> {
        let timing = Timing::SERVER;
        let started = tokio::time::Instant::now();
        let conn = open(url, true, timing).await?;
        migrate::<migration::Migrator>(&conn, started + timing.startup)
            .await
            .map_err(DbError::Migrate)?;
        let vecs = vectors::VecsHandle::new_on_disk(vecs_path_for(url.path()));
        if vectors::has_legacy_vecs(&conn).await? {
            let vecs_db = vecs.get_or_open().await?;
            let report = migrate_legacy_vecs(
                &conn,
                vecs_db,
                opensecond_core::memory::recall::DEFAULT_VECTOR_ENCODING,
            )
            .await?;
            log::info!(
                "migrated {} legacy vectors to {} ({} newly copied, {} cleared from main DB)",
                report.verified_rows,
                vecs_db
                    .path()
                    .map_or_else(|| VECS_FILE.to_owned(), |path| path.display().to_string(),),
                report.copied_rows,
                report.cleared_legacy_rows
            );
        }
        let read_conn = sea_orm::Database::connect(read_options(url, timing))
            .await
            .map_err(DbError::Connect)?;
        let probe_conn = sea_orm::Database::connect(version_probe_options(url))
            .await
            .map_err(DbError::Connect)?;
        Ok(Self {
            conn,
            read_conn,
            probe: DbVersionProbe::new(probe_conn),
            vecs,
            path: url.path().to_path_buf(),
        })
    }

    /// Opens the database at `url` only if it is there, is opensecond's, and its schema is up to
    /// date. For tools that work on the server's database beside it, such as
    /// `opensecond-server pair`: they must neither make a second, empty database nor change the
    /// schema under a running server, and must leave a file that is not opensecond's as it was.
    ///
    /// The file is first opened read-only, with no settings that persist in it (such as the
    /// journal mode), and its migrations are read without creating their table. Only a
    /// database that passes is opened for writing.
    ///
    /// # Errors
    ///
    /// [`DbError::Missing`] when there is no file, [`DbError::NotOpenSecond`] when the file is some
    /// other SQLite database, [`DbError::Outdated`] when migrations are pending, and
    /// [`DbError::Connect`] or [`DbError::Query`] otherwise.
    pub async fn open_existing(url: &DatabaseUrl) -> Result<Self, DbError> {
        if !url.path().is_file() {
            return Err(DbError::Missing(url.path().to_path_buf()));
        }
        let probe = sea_orm::Database::connect(probe_options(url))
            .await
            .map_err(DbError::Connect)?;
        let checked = check_schema::<migration::Migrator>(&probe, url).await;
        probe.close().await?;
        checked?;
        let conn = open(url, false, Timing::SERVER).await?;
        let read_conn = sea_orm::Database::connect(read_options(url, Timing::SERVER))
            .await
            .map_err(DbError::Connect)?;
        let probe_conn = sea_orm::Database::connect(version_probe_options(url))
            .await
            .map_err(DbError::Connect)?;
        let vecs = vectors::VecsHandle::new_on_disk(vecs_path_for(url.path()));
        Ok(Self {
            conn,
            read_conn,
            probe: DbVersionProbe::new(probe_conn),
            vecs,
            path: url.path().to_path_buf(),
        })
    }

    /// Returns a handle to the dedicated connection that detects committed writes via
    /// SQLite's `PRAGMA data_version`.
    #[must_use]
    pub fn version_probe(&self) -> DbVersionProbe {
        self.probe.clone()
    }

    /// The store of devices and their sessions.
    #[must_use]
    pub fn sessions(&self) -> SessionStore {
        SessionStore::new(
            self.conn.clone(),
            self.read_conn.clone(),
            self.probe.silent_writer(),
        )
    }

    /// The store of devices' identity keys and relay tickets.
    #[must_use]
    pub fn device_keys(&self) -> DeviceKeyStore {
        DeviceKeyStore::new(self.conn.clone())
    }

    /// The store of pairing codes.
    #[must_use]
    pub fn pairing(&self) -> PairingStore {
        PairingStore::new(self.conn.clone())
    }

    /// The store of rooms.
    #[must_use]
    pub fn rooms(&self) -> RoomStore {
        RoomStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The monotonic delta-sync change log and retention metadata store.
    #[must_use]
    pub fn sync_changes(&self) -> SyncChangeStore {
        SyncChangeStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The store of messages.
    #[must_use]
    pub fn messages(&self) -> MessageStore {
        MessageStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The store of pinned messages.
    #[must_use]
    pub fn pinned_messages(&self) -> PinnedMessageStore {
        PinnedMessageStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The store of the person's messages held back behind a running turn.
    #[must_use]
    pub fn queued_messages(&self) -> QueuedMessageStore {
        QueuedMessageStore::new(self.conn.clone())
    }

    /// The store of messages scheduled for future delivery.
    #[must_use]
    pub fn scheduled_messages(&self) -> ScheduledMessageStore {
        ScheduledMessageStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The store of settings.
    #[must_use]
    pub fn settings(&self) -> SettingStore {
        SettingStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The prefix ledger: each live agent session's frozen system prompt and what it has seen.
    #[must_use]
    pub fn prefix_ledger(&self) -> PrefixLedgerStore {
        PrefixLedgerStore::new(self.conn.clone())
    }

    /// The activity log.
    #[must_use]
    pub fn log(&self) -> LogStore {
        LogStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The store of events.
    #[must_use]
    pub fn events(&self) -> EventStore {
        EventStore::new(self.conn.clone())
    }

    /// The store of the phones' push addresses.
    #[must_use]
    pub fn push(&self) -> PushStore {
        PushStore::new(self.conn.clone())
    }

    /// The phones' live activities.
    #[must_use]
    pub fn live_activities(&self) -> LiveActivityStore {
        LiveActivityStore::new(self.conn.clone())
    }

    /// The store of one-time secret links.
    #[must_use]
    pub fn secret_links(&self) -> SecretLinkStore {
        SecretLinkStore::new(self.conn.clone())
    }

    /// The store of task views.
    #[must_use]
    pub fn task_views(&self) -> TaskViewStore {
        TaskViewStore::new(self.conn.clone())
    }

    /// The reader of the app state's snapshots.
    #[must_use]
    pub fn snapshots(&self) -> SnapshotStore {
        SnapshotStore::new(self.read_conn.clone())
    }

    /// The store of the chat's files.
    #[must_use]
    pub fn files(&self) -> FileStore {
        FileStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The database file's path: the server keeps the chat's files beside it.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The newest builds of the app.
    #[must_use]
    pub fn builds(&self) -> BuildStore {
        BuildStore::new(self.conn.clone())
    }

    /// Repository- and commit-scoped release build provenance records (`release_builds`,
    /// `release_build_commits`).
    #[must_use]
    pub fn release_builds(&self) -> ReleaseBuildStore {
        ReleaseBuildStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The maker of consistent copies of the database, for backups.
    #[must_use]
    pub fn backups(&self) -> BackupStore {
        BackupStore::new(self.conn.clone(), self.path.clone())
    }

    /// The store of tasks and their history.
    #[must_use]
    pub fn tasks(&self) -> TaskStore {
        TaskStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The store of projects.
    #[must_use]
    pub fn projects(&self) -> ProjectStore {
        ProjectStore::new(self.conn.clone())
    }

    /// The store of projects' areas.
    #[must_use]
    pub fn areas(&self) -> AreaStore {
        AreaStore::new(self.conn.clone())
    }

    /// The store of what tasks produced.
    #[must_use]
    pub fn artifacts(&self) -> ArtifactStore {
        ArtifactStore::new(self.conn.clone())
    }

    /// The store of the work linked to tasks.
    #[must_use]
    pub fn links(&self) -> LinkStore {
        LinkStore::new(self.conn.clone())
    }

    /// The store of every turn of work on a task.
    #[must_use]
    pub fn runs(&self) -> RunStore {
        RunStore::new(self.conn.clone())
    }

    /// The tasks the assistant proposed with its answers.
    #[must_use]
    pub fn message_proposals(&self) -> MessageProposalStore {
        MessageProposalStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// Structured interactive blocks attached to chat messages.
    #[must_use]
    pub fn message_blocks(&self) -> MessageBlockStore {
        MessageBlockStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The one-tap answers the assistant offered with its latest answers.
    #[must_use]
    pub fn suggested_replies(&self) -> SuggestedReplyStore {
        SuggestedReplyStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The assistant's answers' chips.
    #[must_use]
    pub fn message_refs(&self) -> MessageRefStore {
        MessageRefStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The Lab's reads of the gates' receipts, and its labels (developer mode).
    #[must_use]
    pub fn lab(&self) -> LabStore {
        LabStore::new(self.conn.clone())
    }

    /// The answers' tool traces.
    #[must_use]
    pub fn message_traces(&self) -> MessageTraceStore {
        MessageTraceStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// Spaces (`spaces`): the Personal Space, with Main as its home Channel, and any others.
    #[must_use]
    pub fn spaces(&self) -> SpaceStore {
        SpaceStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// Goal links (`goal_links`): the Spaces, Channels and task subtrees serving each goal.
    #[must_use]
    pub fn goal_links(&self) -> GoalLinkStore {
        GoalLinkStore::new(self.conn.clone())
    }

    /// Persisted compute policies, Space compute configurations/grants, Agent Brains, and target
    /// hysteresis state (`compute_policies`, `space_compute_configs`, `space_compute_grants`,
    /// `agent_brains`, `compute_target_health`).
    #[must_use]
    pub fn compute(&self) -> ComputeStore {
        ComputeStore::new(self.conn.clone())
    }

    /// What the server keeps of its connections (ADR 0046): Space bindings, per-group policies,
    /// lifecycles and the append-only action ledger.
    #[must_use]
    pub fn connections(&self) -> ConnectionStore {
        ConnectionStore::new(self.conn.clone())
    }

    /// The connections the connector library runs (ADR 0046): apps signed in through OAuth and
    /// MCP servers, their vault-sealed secrets and their sync cursors.
    #[must_use]
    pub fn connectors(&self) -> ConnectorStore {
        ConnectorStore::new(self.conn.clone())
    }

    /// The outside AI clients that call `/mcp/external` (ADR 0046): their revocable grants.
    #[must_use]
    pub fn inbound_clients(&self) -> InboundClientStore {
        InboundClientStore::new(self.conn.clone())
    }

    /// Requested apps and MCP servers (ADR 0046): "Requested by you".
    #[must_use]
    pub fn connector_requests(&self) -> ConnectorRequestStore {
        ConnectorRequestStore::new(self.conn.clone())
    }

    /// What waits on which connection (ADR 0046): `dependency_links`, and the outages the
    /// server acts on.
    #[must_use]
    pub fn dependencies(&self) -> DependencyStore {
        DependencyStore::new(self.conn.clone())
    }

    /// Scopes (ADR 0045): rooms as Scopes, their rosters of Agents, read cursors, stars and
    /// external connections.
    #[must_use]
    pub fn scopes(&self) -> ScopeStore {
        ScopeStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// Distilled node cards (`room_cards`).
    #[must_use]
    pub fn room_cards(&self) -> RoomCardStore {
        RoomCardStore::new(self.conn.clone())
    }

    /// Per-room conversation context window usage (`room_context_usage`).
    #[must_use]
    pub fn room_context(&self) -> RoomContextStore {
        RoomContextStore::new(self.conn.clone())
    }

    /// What each finished turn cost in tokens (`room_turn_usage`).
    #[must_use]
    pub fn turn_usage(&self) -> TurnUsageStore {
        TurnUsageStore::new(self.conn.clone())
    }

    /// Sideways links (`room_links`).
    #[must_use]
    pub fn room_links(&self) -> RoomLinkStore {
        RoomLinkStore::new(self.conn.clone())
    }

    /// Canonical work-item lifecycle store (`work_item_*` tables and `thread_work` lifecycle
    /// columns).
    #[must_use]
    pub fn work_items(&self) -> WorkItemStore {
        WorkItemStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// Per-room notification preferences (`room_notification_prefs`).
    #[must_use]
    pub fn room_notifications(&self) -> RoomNotificationStore {
        RoomNotificationStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The owner's quick notes and the assistant's diary.
    #[must_use]
    pub fn notes(&self) -> NoteStore {
        NoteStore::new(self.conn.clone())
    }

    /// What the assistant was corrected on.
    #[must_use]
    pub fn corrections(&self) -> CorrectionStore {
        CorrectionStore::new(self.conn.clone())
    }

    /// Recall's index.
    #[must_use]
    pub fn recall(&self) -> RecallStore {
        RecallStore::new(self.conn.clone(), self.vecs.clone())
    }

    /// The conversation, read back.
    #[must_use]
    pub fn conversation(&self) -> ConversationStore {
        ConversationStore::new(self.conn.clone())
    }

    /// The owner's paired Chrome profiles and the tasks' browsers.
    #[must_use]
    pub fn chrome(&self) -> ChromeStore {
        ChromeStore::new(self.conn.clone())
    }

    /// The store of coding threads and their follows.
    #[must_use]
    pub fn threads(&self) -> ThreadStore {
        ThreadStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The runner machines' samples and points.
    #[must_use]
    pub fn machines(&self) -> MachineStore {
        MachineStore::new(self.read_conn.clone(), self.probe.silent_writer())
    }

    /// The runners' accounts and their use.
    #[must_use]
    pub fn usage(&self) -> UsageStore {
        UsageStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// Unified failover pool policies (`provider_pools`).
    #[must_use]
    pub fn pools(&self) -> PoolStore {
        PoolStore::new(self.conn.clone())
    }

    /// Structured failover history timeline (`failover_events`).
    #[must_use]
    pub fn failover_events(&self) -> FailoverEventStore {
        FailoverEventStore::new(self.conn.clone())
    }

    /// The runners paired at run time, and the codes they pair with.
    #[must_use]
    pub fn paired_runners(&self) -> PairedRunnerStore {
        PairedRunnerStore::new(self.conn.clone())
    }

    /// The files already brought from runners' machines.
    #[must_use]
    pub fn pulls(&self) -> PullStore {
        PullStore::new(self.conn.clone())
    }

    /// The store of recorded and shared calls.
    #[must_use]
    pub fn calls(&self) -> CallStore {
        CallStore::new(self.conn.clone())
    }

    /// The store of durable SHA-256 execution token leases.
    #[must_use]
    pub fn token_leases(&self) -> ExecutionTokenLeaseStore {
        ExecutionTokenLeaseStore::new(self.conn.clone())
    }

    /// The store of USD LLM execution and delegation budget reservations.
    #[must_use]
    pub fn budget_ledger(&self) -> BudgetLedgerStore {
        BudgetLedgerStore::new(self.conn.clone())
    }

    /// The transactional 8-state delegation engine store.
    #[must_use]
    pub fn delegation(&self) -> DelegationStore {
        DelegationStore::new(self.conn.clone())
    }

    /// The store of the calendar's days.
    #[must_use]
    pub fn calendar(&self) -> CalendarStore {
        CalendarStore::new(self.conn.clone())
    }

    /// The store of health and screen-time days.
    #[must_use]
    pub fn health_data(&self) -> HealthStore {
        HealthStore::new(self.conn.clone())
    }

    /// The owner's Slack messages.
    #[must_use]
    pub fn slack(&self) -> SlackStore {
        SlackStore::new(self.conn.clone())
    }

    /// The owner's mail.
    #[must_use]
    pub fn mail(&self) -> MailStore {
        MailStore::new(self.conn.clone())
    }

    /// Voice notes and what they said.
    #[must_use]
    pub fn voice_notes(&self) -> VoiceNoteStore {
        VoiceNoteStore::new(self.conn.clone())
    }

    /// The assistant's own WhatsApp number's chats, messages and log.
    #[must_use]
    pub fn whatsapp(&self) -> WhatsAppStore {
        WhatsAppStore::new(self.conn.clone())
    }

    /// The workers' and ultra runs' sub-agents, streams and runs.
    #[must_use]
    pub fn workers(&self) -> WorkerStore {
        WorkerStore::new(self.conn.clone())
    }

    /// The store of agents, their lists, approvers, policies, trusted requesters and threads.
    #[must_use]
    pub fn agents(&self) -> AgentStore {
        AgentStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The store of approval requests.
    #[must_use]
    pub fn approvals(&self) -> ApprovalStore {
        ApprovalStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// The store of family members' rooms and phones.
    #[must_use]
    pub fn family(&self) -> FamilyStore {
        FamilyStore::new(self.conn.clone())
    }

    /// Namespace-isolated SQL and settings store bound to `plugin_id`'s `plugin_<id>_*` tables.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError::InvalidPluginId`] when `plugin_id` violates `[a-z0-9][a-z0-9_-]*`.
    pub fn plugin_store(&self, plugin_id: &str) -> Result<PluginStore, PluginStoreError> {
        PluginStore::new(self.conn.clone(), plugin_id)
    }

    /// Generic plugin-owned FTS5 document store (`search_docs` / `search_docs_fts`).
    #[must_use]
    pub fn search_docs(&self) -> SearchDocStore {
        SearchDocStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// Generic room badge store (`room_badges`).
    #[must_use]
    pub fn room_badges(&self) -> RoomBadgeStore {
        RoomBadgeStore::new(self.conn.clone(), self.read_conn.clone())
    }

    /// Store of installed out-of-process external plugins and explicit capability approvals.
    #[must_use]
    pub fn external_plugins(&self) -> ExternalPluginStore {
        ExternalPluginStore::new(self.conn.clone())
    }

    /// Reclaims freed pages in the main database file (`VACUUM`).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn vacuum(&self) -> Result<(), DbError> {
        self.conn.execute_unprepared("VACUUM").await?;
        Ok(())
    }

    /// Closes every connection, after the ones in use are returned.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] when the pool cannot be closed cleanly.
    pub async fn close(self) -> Result<(), DbError> {
        let vecs_res = self.vecs.close_if_open().await;
        let probe_res = self.probe.close().await;
        let read_res = self.read_conn.close().await;
        let conn_res = self.conn.close().await;
        vecs_res?;
        probe_res?;
        read_res?;
        Ok(conn_res?)
    }
}

/// Test helper: migrates `url` to the exact schema immediately preceding the Phase 4 storage
/// unification migration.
///
/// # Errors
///
/// [`DbError`].
#[doc(hidden)]
pub async fn migrate_pre_phase4_for_test(url: &DatabaseUrl) -> Result<(), DbError> {
    let conn = open(url, true, Timing::SERVER).await?;
    let txn = begin_write(&conn).await.map_err(DbError::Migrate)?;
    migration::Migrator::up(&txn, None)
        .await
        .map_err(DbError::Migrate)?;
    migration::Migrator::down(&txn, Some(20))
        .await
        .map_err(DbError::Migrate)?;
    txn.commit().await.map_err(DbError::Migrate)?;
    conn.close().await.map_err(DbError::Query)
}

/// Test helper: migrates `url` to the exact schema immediately preceding the agent-first
/// architecture migration.
///
/// # Errors
///
/// [`DbError`].
#[doc(hidden)]
pub async fn migrate_pre_agent_first_for_test(url: &DatabaseUrl) -> Result<(), DbError> {
    let conn = open(url, true, Timing::SERVER).await?;
    let txn = begin_write(&conn).await.map_err(DbError::Migrate)?;
    migration::Migrator::up(&txn, None)
        .await
        .map_err(DbError::Migrate)?;
    migration::Migrator::down(&txn, Some(19))
        .await
        .map_err(DbError::Migrate)?;
    txn.commit().await.map_err(DbError::Migrate)?;
    conn.close().await.map_err(DbError::Query)
}

/// Test helper: migrates `url` to the exact schema immediately preceding dropping the
/// `configured_agents.project_id -> projects` foreign key.
///
/// # Errors
///
/// [`DbError`].
#[doc(hidden)]
pub async fn migrate_pre_drop_agent_project_fk_for_test(url: &DatabaseUrl) -> Result<(), DbError> {
    let conn = open(url, true, Timing::SERVER).await?;
    let txn = begin_write(&conn).await.map_err(DbError::Migrate)?;
    migration::Migrator::up(&txn, None)
        .await
        .map_err(DbError::Migrate)?;
    migration::Migrator::down(&txn, Some(5))
        .await
        .map_err(DbError::Migrate)?;
    txn.commit().await.map_err(DbError::Migrate)?;
    conn.close().await.map_err(DbError::Query)
}

/// Test helper: invokes the agent-first architecture migration `up()` directly on `url`
/// to verify idempotency on an already-migrated database.
///
/// # Errors
///
/// [`DbError`].
#[doc(hidden)]
pub async fn run_agent_first_up_again_for_test(url: &DatabaseUrl) -> Result<(), DbError> {
    let conn = open(url, true, Timing::SERVER).await?;
    let txn = begin_write(&conn).await.map_err(DbError::Migrate)?;
    migration::run_agent_first_up(&txn)
        .await
        .map_err(DbError::Migrate)?;
    txn.commit().await.map_err(DbError::Migrate)?;
    conn.close().await.map_err(DbError::Query)
}

/// Test helper: rolls back the room-space-consistency, drop-obsolete-tables, attribution-backfill, index-hygiene, perf-index, and agent-first architecture migrations on `url`.
///
/// # Errors
///
/// [`DbError`].
#[doc(hidden)]
pub async fn run_agent_first_down_for_test(url: &DatabaseUrl) -> Result<(), DbError> {
    let conn = open(url, true, Timing::SERVER).await?;
    let txn = begin_write(&conn).await.map_err(DbError::Migrate)?;
    migration::Migrator::down(&txn, Some(19))
        .await
        .map_err(DbError::Migrate)?;
    txn.commit().await.map_err(DbError::Migrate)?;
    conn.close().await.map_err(DbError::Query)
}

/// Test helper: invokes the Phase 4 storage unification migration `up()` directly on `url`
/// to verify idempotency on an already-migrated database.
///
/// # Errors
///
/// [`DbError`].
#[doc(hidden)]
pub async fn run_phase4_up_again_for_test(url: &DatabaseUrl) -> Result<(), DbError> {
    let conn = open(url, false, Timing::SERVER).await?;
    let txn = begin_write(&conn).await.map_err(DbError::Migrate)?;
    migration::run_phase4_up(&txn)
        .await
        .map_err(DbError::Migrate)?;
    txn.commit().await.map_err(DbError::Migrate)?;
    conn.close().await.map_err(DbError::Query)
}

/// A pool on `url`, making the file when `create` is set.
///
/// Opening a new file can find it locked: a connection switches the file to the write-ahead
/// log, and SQLite refuses that at once, without waiting, while another process is setting the
/// same file up. So a locked open is tried again, for up to the start-up wait.
async fn open(
    url: &DatabaseUrl,
    create: bool,
    timing: Timing,
) -> Result<DatabaseConnection, DbError> {
    let deadline = tokio::time::Instant::now() + timing.startup;
    loop {
        match sea_orm::Database::connect(connect_options(url, create, timing)).await {
            Err(error) if is_busy(&error) && tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(RETRY_OPEN_AFTER).await;
            }
            result => return result.map_err(DbError::Connect),
        }
    }
}

/// How long to wait before opening, or starting to migrate, a locked file again.
const RETRY_OPEN_AFTER: Duration = Duration::from_millis(50);

fn connect_options(url: &DatabaseUrl, create: bool, timing: Timing) -> ConnectOptions {
    let mut options = ConnectOptions::new(url.as_str());
    options
        .max_connections(MAX_CONNECTIONS)
        // Statements go to `log` (bridged into the server's tracing) at debug, slow ones as
        // warnings.
        .sqlx_logging(true)
        .sqlx_logging_level(log::LevelFilter::Debug)
        .sqlx_slow_statements_logging_settings(log::LevelFilter::Warn, SLOW_STATEMENT)
        .map_sqlx_sqlite_opts(move |sqlite| {
            sqlite
                .create_if_missing(create)
                .foreign_keys(true)
                .journal_mode(SqliteJournalMode::Wal)
                .synchronous(SqliteSynchronous::Normal)
                // A deleted row's bytes are overwritten, not left in free pages: what the
                // owner forgets is gone from the file (ADR 0034).
                .pragma("secure_delete", "on")
                .pragma("cache_size", "-16384")
                .pragma("temp_store", "memory")
                .pragma("mmap_size", MMAP_SIZE)
                .busy_timeout(timing.busy)
        });
    options
}

/// Dedicated read-only WAL connection pool for concurrent state and detail queries.
fn read_options(url: &DatabaseUrl, timing: Timing) -> ConnectOptions {
    let mut options = ConnectOptions::new(url.as_str());
    options
        .max_connections(READ_MAX_CONNECTIONS)
        .sqlx_logging(true)
        .sqlx_logging_level(log::LevelFilter::Debug)
        .sqlx_slow_statements_logging_settings(log::LevelFilter::Warn, SLOW_STATEMENT)
        .map_sqlx_sqlite_opts(move |sqlite| {
            sqlite
                .create_if_missing(false)
                .read_only(true)
                .pragma("cache_size", "-16384")
                .pragma("temp_store", "memory")
                .pragma("mmap_size", MMAP_SIZE)
                .busy_timeout(timing.busy)
        });
    options
}

/// A single read-only connection to `url` that changes nothing in the file.
fn probe_options(url: &DatabaseUrl) -> ConnectOptions {
    let mut options = ConnectOptions::new(url.as_str());
    options
        .max_connections(1)
        .sqlx_logging(true)
        .sqlx_logging_level(log::LevelFilter::Debug)
        .map_sqlx_sqlite_opts(|sqlite| {
            sqlite
                .create_if_missing(false)
                .read_only(true)
                .busy_timeout(Timing::SERVER.busy)
        });
    options
}

/// A persistent single connection used for `PRAGMA data_version` probes and silent telemetry
/// writes. SQLite advances `data_version` only when a *different* connection commits, so telemetry
/// writes executed here never invalidate cached state while normal and external commits still do.
fn version_probe_options(url: &DatabaseUrl) -> ConnectOptions {
    let mut options = ConnectOptions::new(url.as_str());
    options
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .sqlx_logging(false)
        .map_sqlx_sqlite_opts(|sqlite| {
            sqlite
                .create_if_missing(false)
                .foreign_keys(true)
                .synchronous(SqliteSynchronous::Normal)
                .busy_timeout(Timing::SERVER.busy)
        });
    options
}

/// Whether the database on `conn` is OpenSecond's (its first migration is recorded) and up to date,
/// read without writing anything.
async fn check_schema<M: MigratorTrait>(
    conn: &DatabaseConnection,
    url: &DatabaseUrl,
) -> Result<(), DbError> {
    let applied = M::get_applied_migrations_read_only(conn).await?;
    let first = M::migrations().first().map(|first| first.name().to_owned());
    if !applied
        .iter()
        .any(|done| Some(done.name()) == first.as_deref())
    {
        return Err(DbError::NotOpenSecond(url.path().to_path_buf()));
    }
    let pending = M::get_pending_migrations_read_only(conn).await?;
    if pending.is_empty() {
        Ok(())
    } else {
        Err(DbError::Outdated(pending.len()))
    }
}

/// Whether `error` is SQLite's `SQLITE_BUSY` (any of its extended codes).
fn is_busy(error: &DbErr) -> bool {
    let (DbErr::Conn(RuntimeErr::SqlxError(error))
    | DbErr::Exec(RuntimeErr::SqlxError(error))
    | DbErr::Query(RuntimeErr::SqlxError(error))) = error
    else {
        return false;
    };
    error
        .as_database_error()
        .and_then(sea_orm::sqlx::error::DatabaseError::code)
        .and_then(|code| code.parse::<u32>().ok())
        .is_some_and(|code| code & 0xff == SQLITE_BUSY)
}

/// SQLite's primary result code for "the database file is locked".
const SQLITE_BUSY: u32 = 5;

/// Applies `M`'s pending migrations in one write transaction.
///
/// `sea-orm-migration` wraps a migration in a transaction only on Postgres; on SQLite each
/// statement would otherwise commit on its own, and a migration that stopped half-way would
/// leave tables behind that the next start trips over.
///
/// The transaction's `BEGIN` waits for another process's migration of the same file. That one
/// can hold the write lock for longer than a statement's busy timeout (a loaded disk), and the
/// answer then is to wait for it, not to fail the start: a locked `BEGIN` is tried again until
/// `deadline`.
async fn migrate<M: MigratorTrait>(
    conn: &DatabaseConnection,
    deadline: tokio::time::Instant,
) -> Result<(), DbErr> {
    let txn = loop {
        match begin_write(conn).await {
            Err(error) if is_busy(&error) && tokio::time::Instant::now() < deadline => {
                log::info!("another process is setting the database up; waiting for it");
                tokio::time::sleep(RETRY_OPEN_AFTER).await;
            }
            begun => break begun?,
        }
    };
    M::up(&txn, None).await?;
    txn.commit().await
}

/// Starts a transaction that writes.
///
/// It takes SQLite's write lock at `BEGIN`, so a second writer waits for the first (up to the
/// busy timeout) rather than failing when its read turns into a write halfway through.
async fn begin_write(conn: &DatabaseConnection) -> Result<DatabaseTransaction, DbErr> {
    conn.begin_with_options(TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use sea_orm::{ConnectionTrait, Statement};
    use sea_orm_migration::SchemaManager;
    use sea_orm_migration::async_trait::async_trait;
    use sea_orm_migration::prelude::*;
    use tempfile::TempDir;

    use super::*;

    /// A start-up deadline far enough ahead for any test.
    fn later() -> tokio::time::Instant {
        tokio::time::Instant::now() + Timing::SERVER.startup
    }

    /// A second start waits out a first start's migration that holds the write lock for longer
    /// than a statement's busy timeout (what a loaded disk does to it), instead of failing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_second_start_waits_out_a_long_first_migration() {
        let dir = tempfile::tempdir().unwrap();
        let url = url_in(&dir);
        let short = Timing {
            busy: Duration::from_millis(100),
            startup: Duration::from_secs(30),
        };
        let first = open(&url, true, short).await.unwrap();
        let second = open(&url, true, short).await.unwrap();
        let holding = begin_write(&first).await.unwrap();
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            holding.commit().await.unwrap();
        });
        let deadline = tokio::time::Instant::now() + short.startup;
        migrate::<migration::Migrator>(&second, deadline)
            .await
            .unwrap();
        release.await.unwrap();

        // Without the wait, the same lock fails the start after the busy timeout.
        let holding = begin_write(&first).await.unwrap();
        let no_wait = tokio::time::Instant::now();
        assert!(
            migrate::<migration::Migrator>(&second, no_wait)
                .await
                .is_err()
        );
        holding.rollback().await.unwrap();
    }

    fn url_in(dir: &TempDir) -> DatabaseUrl {
        DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap()
    }

    /// The real migrations, then one that fails half-way.
    struct Failing;

    #[async_trait]
    impl MigratorTrait for Failing {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            let mut all = migration::Migrator::migrations();
            all.push(Box::new(HalfWay));
            all
        }
    }

    #[derive(DeriveMigrationName)]
    struct HalfWay;

    #[async_trait]
    #[expect(
        elided_lifetimes_in_paths,
        reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
    )]
    impl MigrationTrait for HalfWay {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            manager
                .create_table(
                    Table::create()
                        .table("half_way")
                        .col(ColumnDef::new("id").integer().primary_key())
                        .to_owned(),
                )
                .await?;
            Err(DbErr::Migration("stopped half-way".to_owned()))
        }
    }

    #[tokio::test]
    async fn a_failed_migration_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let url = url_in(&dir);
        let conn = open(&url, true, Timing::SERVER).await.unwrap();
        assert!(migrate::<Failing>(&conn, later()).await.is_err());

        let manager = SchemaManager::new(&conn);
        for table in ["devices", "rooms", "half_way"] {
            assert!(!manager.has_table(table).await.unwrap(), "{table} was left");
        }
        // And the real migrations then run on the same file.
        migrate::<migration::Migrator>(&conn, later())
            .await
            .unwrap();
        assert!(manager.has_table("devices").await.unwrap());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_processes_starting_on_a_new_file_both_start() {
        let dir = tempfile::tempdir().unwrap();
        let url = url_in(&dir);
        let (a, b) = tokio::join!(Database::connect(&url), Database::connect(&url));
        a.unwrap();
        b.unwrap();
    }

    #[tokio::test]
    async fn open_existing_neither_makes_nor_migrates_a_database() {
        let dir = tempfile::tempdir().unwrap();
        let url = url_in(&dir);
        assert!(matches!(
            Database::open_existing(&url).await,
            Err(DbError::Missing(_))
        ));
        assert!(!url.path().exists(), "no file was made");

        let db = Database::connect(&url).await.unwrap();
        db.close().await.unwrap();
        // Closed, as when the server is stopped: still opened, read-only first.
        Database::open_existing(&url).await.unwrap();
    }

    #[tokio::test]
    async fn a_program_newer_than_the_database_finds_it_outdated() {
        let dir = tempfile::tempdir().unwrap();
        let url = url_in(&dir);
        Database::connect(&url)
            .await
            .unwrap()
            .close()
            .await
            .unwrap();
        let probe = sea_orm::Database::connect(probe_options(&url))
            .await
            .unwrap();
        // `Failing` is the real migrations plus one more, as a newer program would have.
        assert!(matches!(
            check_schema::<Failing>(&probe, &url).await,
            Err(DbError::Outdated(1))
        ));
        assert!(
            check_schema::<migration::Migrator>(&probe, &url)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn open_existing_leaves_another_program_s_database_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("other.db");
        let other = sea_orm::Database::connect(format!(
            "{}?mode=rwc",
            DatabaseUrl::from_path(&path).unwrap()
        ))
        .await
        .unwrap();
        SchemaManager::new(&other)
            .create_table(
                Table::create()
                    .table("notes")
                    .col(ColumnDef::new("id").integer().primary_key())
                    .to_owned(),
            )
            .await
            .unwrap();
        other.close().await.unwrap();
        let before = std::fs::read(&path).unwrap();

        let url: DatabaseUrl = DatabaseUrl::from_path(&path).unwrap();
        assert!(matches!(
            Database::open_existing(&url).await,
            Err(DbError::NotOpenSecond(_))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before, "not a byte changed");
        assert!(
            !dir.path().join("other.db-wal").exists(),
            "not switched to the write-ahead log"
        );
    }

    /// A test reads the effective settings back; no application code runs SQL.
    #[tokio::test]
    async fn every_connection_has_the_settings_it_was_given() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::connect(&url_in(&dir)).await.unwrap();
        for (pragma, expected) in [
            ("journal_mode", "wal"),
            ("synchronous", "1"),
            ("foreign_keys", "1"),
            ("busy_timeout", "5000"),
            ("secure_delete", "1"),
        ] {
            let row = db
                .conn
                .query_one_raw(Statement::from_string(
                    db.conn.get_database_backend(),
                    format!("PRAGMA {pragma}"),
                ))
                .await
                .unwrap()
                .unwrap();
            let value = row
                .try_get_by_index::<String>(0)
                .or_else(|_| row.try_get_by_index::<i64>(0).map(|n| n.to_string()))
                .unwrap();
            assert_eq!(value, expected, "{pragma}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_second_writer_waits_for_the_first_instead_of_failing() {
        let dir = tempfile::tempdir().unwrap();
        let url = url_in(&dir);
        let first = Database::connect(&url).await.unwrap();
        let second = Database::connect(&url).await.unwrap();

        let holding = begin_write(&first.conn).await.unwrap();
        let started = Instant::now();
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            holding.commit().await.unwrap();
        });
        let now = jiff::Timestamp::now();
        second
            .rooms()
            .mark_seen(opensecond_core::RoomId::MAIN, now)
            .await
            .unwrap();
        assert!(started.elapsed() >= Duration::from_millis(250));
        release.await.unwrap();
    }

    #[tokio::test]
    async fn version_probe_advances_on_same_pool_and_external_writes() {
        use opensecond_core::RoomId;
        use opensecond_core::message::{Author, NewMessage};

        let dir = tempfile::tempdir().unwrap();
        let url = url_in(&dir);
        let db = Database::connect(&url).await.unwrap();
        let probe = db.version_probe();
        let now = jiff::Timestamp::from_second(1_800_000_000).unwrap();

        let v1 = probe.data_version().await.unwrap();
        let v1_again = probe.data_version().await.unwrap();
        assert_eq!(v1_again, v1);

        let msg = db
            .messages()
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "first".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        let v2 = probe.data_version().await.unwrap();
        assert!(v2 > v1, "same-pool write must advance data_version");

        let ext = Database::open_existing(&url).await.unwrap();
        ext.messages()
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "external".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        let v3 = probe.data_version().await.unwrap();
        assert!(
            v3 > v2,
            "external connection write must advance data_version"
        );
        ext.close().await.unwrap();

        db.pinned_messages().pin(msg.id, now).await.unwrap();
        let v4 = probe.data_version().await.unwrap();
        assert!(v4 > v3, "pinning must advance data_version");

        // Re-pinning an already-pinned message performs no row writes.
        db.pinned_messages().pin(msg.id, now).await.unwrap();
        let v5 = probe.data_version().await.unwrap();
        assert_eq!(v5, v4, "idempotent no-op txn must not advance data_version");

        db.close().await.unwrap();
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies mmap_size, silent telemetry writes, real/external write detection, and concurrent WAL reads together"
    )]
    async fn silent_telemetry_writes_do_not_advance_data_version_and_mmap_is_1gib() {
        use opensecond_core::message::{Author, NewMessage};
        use opensecond_core::session::IssuedTokens;
        use opensecond_core::{DeviceDetails, OsRandom, RoomId};

        let dir = tempfile::tempdir().unwrap();
        let url = url_in(&dir);
        let db = Database::connect(&url).await.unwrap();
        let probe = db.version_probe();
        let now = jiff::Timestamp::from_second(1_800_000_000).unwrap();

        // Check configured PRAGMA mmap_size on both writer and reader pools.
        let mmap_row = db
            .conn
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "PRAGMA mmap_size",
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(mmap_row.try_get_by_index::<i64>(0).unwrap(), 1_073_741_824);
        let read_mmap_row = db
            .read_conn
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "PRAGMA mmap_size",
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            read_mmap_row.try_get_by_index::<i64>(0).unwrap(),
            1_073_741_824
        );

        let tokens = IssuedTokens::issue(&OsRandom, now).unwrap();
        let device = db
            .sessions()
            .open(
                &DeviceDetails::new(Some("phone"), Some("test"), None),
                &tokens,
                now,
            )
            .await
            .unwrap();

        let v0 = probe.data_version().await.unwrap();

        // MachineStore::take writes on silent_writer -> data_version stays unchanged.
        let sample = StoredSample {
            machine: "box-1".to_owned(),
            at: now,
            data: r#"{"machine":"box-1"}"#.to_owned(),
        };
        db.machines()
            .take(&sample, 1_800_000_000_000, |_| "{}".to_owned(), None)
            .await
            .unwrap();
        assert_eq!(probe.data_version().await.unwrap(), v0);
        assert_eq!(db.machines().latest().await.unwrap().len(), 1);

        // mark_seen_silent writes on silent_writer -> data_version stays unchanged.
        let later = now + jiff::SignedDuration::from_secs(61);
        db.sessions().mark_seen_silent(device, later).await.unwrap();
        assert_eq!(probe.data_version().await.unwrap(), v0);

        // Normal write on main pool followed immediately by silent telemetry MUST still advance.
        db.messages()
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "real write".to_owned(),
                    reply_to: None,
                },
                later,
            )
            .await
            .unwrap();
        db.machines()
            .take(&sample, 1_800_000_000_000, |_| "{}".to_owned(), None)
            .await
            .unwrap();
        let v1 = probe.data_version().await.unwrap();
        assert!(
            v1 > v0,
            "normal write followed by silent write must advance"
        );

        // External process write followed immediately by silent telemetry MUST still advance.
        let ext = Database::open_existing(&url).await.unwrap();
        ext.messages()
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "external write".to_owned(),
                    reply_to: None,
                },
                later,
            )
            .await
            .unwrap();
        ext.close().await.unwrap();
        db.sessions().mark_seen_silent(device, later).await.unwrap();
        let v2 = probe.data_version().await.unwrap();
        assert!(
            v2 > v1,
            "external write followed by silent write must advance"
        );

        // Concurrent read via SnapshotStore succeeds while a write txn is held on conn.
        let txn = begin_write(&db.conn).await.unwrap();
        let snap = db.snapshots().read(RoomId::MAIN).await.unwrap();
        assert_ne!(snap.chat, [] as [opensecond_core::message::Message; 0]);
        txn.commit().await.unwrap();

        db.close().await.unwrap();
    }
}
