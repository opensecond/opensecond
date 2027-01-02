//! The schema's history: every migration, in order. [`Database::connect`](crate::Database::connect)
//! applies the ones a database lacks.
//!
//! A migration is never edited once it is on `main`; a change to the schema is a new one.
//! Migrations name tables and columns with their own identifiers rather than the entities',
//! so a later change to an entity cannot rewrite history.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationTrait, MigratorTrait};

pub(crate) mod legacy_tasks_bridge;
pub(crate) mod legacy_verticals_bridge;

mod m20261125_000001_create_tables;
mod m20261126_000001_rooms_seen_through;
mod m20261126_000002_settings;
mod m20261126_000003_files;
mod m20261126_000004_push_and_secret_links;
mod m20261126_000005_builds;
mod m20261126_000006_threads;
mod m20261126_000007_tasks;
mod m20261126_000008_agent;
mod m20261126_000009_memory;
mod m20261126_000010_runners;
mod m20261126_000011_calls_calendar_health;
mod m20261126_000012_messaging;
mod m20261126_000013_workers;
mod m20261126_000014_chrome;
mod m20261126_000015_parties;
mod m20261126_000016_family;
#[expect(
    dead_code,
    reason = "dark.db ownership moved to opensecond-plugin-dark; historical migration retained"
)]
mod m20261126_000017_dark;
mod m20261126_000018_import_archive;
mod m20261126_000019_import_links;
mod m20261127_000001_agents_and_approvals;
mod m20261127_000002_agent_worker_shell;
mod m20261127_000003_correction_lesson_to_owner;
mod m20261128_000001_task_plans;
mod m20261128_000002_session_tasks;
mod m20261128_000003_paired_runners;
mod m20261128_000010_memory_trust;
mod m20261129_000001_task_views;
mod m20261129_000002_message_turns;
mod m20261129_000003_device_keys;
mod m20261130_000001_message_traces;
mod m20261130_000002_room_tree;
mod m20261130_000003_room_links_and_cards;
mod m20261130_000004_multi_approver_and_verified_requesters;
mod m20261130_000005_approval_exemptions;
mod m20261201_000001_usage_provider;
mod m20261203_000001_message_reply_quotes;
mod m20261203_000002_pinned_messages;
mod m20261203_000003_room_notification_prefs;
mod m20261203_000004_room_context_usage;
mod m20261204_000001_plan_step_hygiene;
mod m20261204_000002_message_quotes;
mod m20261205_000001_rooms_archived;
mod m20261206_000001_plugin_migrations;
mod m20261207_000001_external_plugins;
mod m20261209_000001_message_quote_comments;
mod m20261209_000002_message_proposals;
mod m20261209_000003_message_suggested_replies;
mod m20261210_000001_queued_messages;
mod m20261210_000002_lab_labels;
mod m20261210_000003_room_turn_usage;
mod m20261211_000001_provider_pools;
mod m20261215_000001_spaces;
mod m20261216_000001_prefix_ledger;
mod m20261217_000001_multi_agent_channels;
mod m20261218_000001_task_rounds_and_event_kind;
mod m20261219_000001_connections;
mod m20261220_000001_connectors;
mod m20261221_000001_task_spaces_and_goal_links;
mod m20261222_000001_dependency_links;
mod m20261223_000001_inbound_clients_and_requests;
mod m20261224_000001_message_blocks;
mod m20261224_000002_device_platform;
mod m20261225_000001_compute_cutover;
mod m20261226_000001_space_scoped_agents;
mod m20261227_000001_connector_routing;
mod m20261228_000001_agent_work_target;
mod m20261228_000002_live_activities;
mod m20261229_000001_agent_supervision;
mod m20261230_000001_unify_threads_storage;
mod m20261231_000001_agent_first_architecture;
mod m20261231_000002_perf_hot_path_indexes;
mod m20261231_000003_index_hygiene;
mod m20261231_000004_backfill_assistant_attribution;
mod m20261231_000005_vecs_sidecar;
mod m20261231_000006_drop_obsolete_tables;
mod m20261231_000007_room_space_consistency;
mod m20261231_000008_group_and_agent_info;
mod m20261231_000009_vecs_scope_columns;
mod m20261231_000010_sync_changes;
mod m20261231_000011_file_image_metadata;
mod m20261231_000012_backfill_seen_through;
mod m20261231_000013_agent_brain_preferred_accounts;
mod m20261231_000014_work_item_lifecycle;
mod m20261231_000015_release_build_provenance;
mod m20261231_000016_generic_plugin_sockets;
mod m20261231_000017_drop_configured_agents_project_fk;
mod m20261231_000018_room_compute_overrides;
mod m20261231_000019_mentions_hatching_and_attributions;
mod m20261231_000020_scheduled_messages;
mod m20270101_000021_core_bounded_threads;

/// Every migration of the server's database.
#[derive(Debug)]
pub(crate) struct Migrator;

/// Re-runs the Phase 4 unification migration's `up` directly (for idempotency integration tests).
pub(crate) async fn run_phase4_up(
    conn: &sea_orm::DatabaseTransaction,
) -> Result<(), sea_orm::DbErr> {
    m20261230_000001_unify_threads_storage::Migration
        .up(&sea_orm_migration::SchemaManager::new(conn))
        .await
}

/// Re-runs the agent-first architecture migration's `up` directly (for idempotency tests).
pub(crate) async fn run_agent_first_up(
    conn: &sea_orm::DatabaseTransaction,
) -> Result<(), sea_orm::DbErr> {
    m20261231_000001_agent_first_architecture::Migration
        .up(&sea_orm_migration::SchemaManager::new(conn))
        .await
}

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261125_000001_create_tables::Migration),
            Box::new(m20261126_000001_rooms_seen_through::Migration),
            Box::new(m20261126_000002_settings::Migration),
            Box::new(m20261126_000003_files::Migration),
            Box::new(m20261126_000004_push_and_secret_links::Migration),
            Box::new(m20261126_000005_builds::Migration),
            Box::new(m20261126_000006_threads::Migration),
            Box::new(m20261126_000007_tasks::Migration),
            Box::new(m20261126_000008_agent::Migration),
            Box::new(m20261126_000009_memory::Migration),
            Box::new(m20261126_000010_runners::Migration),
            Box::new(m20261126_000011_calls_calendar_health::Migration),
            Box::new(m20261126_000012_messaging::Migration),
            Box::new(m20261126_000013_workers::Migration),
            Box::new(m20261126_000014_chrome::Migration),
            Box::new(m20261126_000015_parties::Migration),
            Box::new(m20261126_000016_family::Migration),
            Box::new(m20261126_000018_import_archive::Migration),
            Box::new(m20261126_000019_import_links::Migration),
            Box::new(m20261127_000001_agents_and_approvals::Migration),
            Box::new(m20261127_000002_agent_worker_shell::Migration),
            Box::new(m20261127_000003_correction_lesson_to_owner::Migration),
            Box::new(m20261128_000001_task_plans::Migration),
            Box::new(m20261128_000002_session_tasks::Migration),
            Box::new(m20261128_000003_paired_runners::Migration),
            Box::new(m20261128_000010_memory_trust::Migration),
            Box::new(m20261129_000001_task_views::Migration),
            Box::new(m20261129_000002_message_turns::Migration),
            Box::new(m20261129_000003_device_keys::Migration),
            Box::new(m20261130_000001_message_traces::Migration),
            Box::new(m20261130_000002_room_tree::Migration),
            Box::new(m20261130_000003_room_links_and_cards::Migration),
            Box::new(m20261130_000004_multi_approver_and_verified_requesters::Migration),
            Box::new(m20261130_000005_approval_exemptions::Migration),
            Box::new(m20261201_000001_usage_provider::Migration),
            Box::new(m20261203_000001_message_reply_quotes::Migration),
            Box::new(m20261203_000002_pinned_messages::Migration),
            Box::new(m20261203_000003_room_notification_prefs::Migration),
            Box::new(m20261203_000004_room_context_usage::Migration),
            Box::new(m20261204_000001_plan_step_hygiene::Migration),
            Box::new(m20261204_000002_message_quotes::Migration),
            Box::new(m20261205_000001_rooms_archived::Migration),
            Box::new(m20261206_000001_plugin_migrations::Migration),
            Box::new(m20261207_000001_external_plugins::Migration),
            Box::new(m20261209_000001_message_quote_comments::Migration),
            Box::new(m20261209_000002_message_proposals::Migration),
            Box::new(m20261209_000003_message_suggested_replies::Migration),
            Box::new(m20261210_000001_queued_messages::Migration),
            Box::new(m20261210_000002_lab_labels::Migration),
            Box::new(m20261210_000003_room_turn_usage::Migration),
            Box::new(m20261211_000001_provider_pools::Migration),
            Box::new(m20261215_000001_spaces::Migration),
            Box::new(m20261216_000001_prefix_ledger::Migration),
            Box::new(m20261217_000001_multi_agent_channels::Migration),
            Box::new(m20261218_000001_task_rounds_and_event_kind::Migration),
            Box::new(m20261219_000001_connections::Migration),
            Box::new(m20261220_000001_connectors::Migration),
            Box::new(m20261221_000001_task_spaces_and_goal_links::Migration),
            Box::new(m20261222_000001_dependency_links::Migration),
            Box::new(m20261223_000001_inbound_clients_and_requests::Migration),
            Box::new(m20261224_000001_message_blocks::Migration),
            Box::new(m20261224_000002_device_platform::Migration),
            Box::new(m20261225_000001_compute_cutover::Migration),
            Box::new(m20261226_000001_space_scoped_agents::Migration),
            Box::new(m20261227_000001_connector_routing::Migration),
            Box::new(m20261228_000001_agent_work_target::Migration),
            Box::new(m20261228_000002_live_activities::Migration),
            Box::new(m20261229_000001_agent_supervision::Migration),
            Box::new(m20261230_000001_unify_threads_storage::Migration),
            Box::new(m20261231_000001_agent_first_architecture::Migration),
            Box::new(m20261231_000002_perf_hot_path_indexes::Migration),
            Box::new(m20261231_000003_index_hygiene::Migration),
            Box::new(m20261231_000004_backfill_assistant_attribution::Migration),
            Box::new(m20261231_000006_drop_obsolete_tables::Migration),
            Box::new(m20261231_000007_room_space_consistency::Migration),
            Box::new(m20261231_000008_group_and_agent_info::Migration),
            Box::new(m20261231_000010_sync_changes::Migration),
            Box::new(m20261231_000011_file_image_metadata::Migration),
            Box::new(m20261231_000012_backfill_seen_through::Migration),
            Box::new(m20261231_000013_agent_brain_preferred_accounts::Migration),
            Box::new(m20261231_000014_work_item_lifecycle::Migration),
            Box::new(m20261231_000015_release_build_provenance::Migration),
            Box::new(m20261231_000016_generic_plugin_sockets::Migration),
            Box::new(m20261231_000017_drop_configured_agents_project_fk::Migration),
            Box::new(m20261231_000018_room_compute_overrides::Migration),
            Box::new(m20261231_000019_mentions_hatching_and_attributions::Migration),
            Box::new(m20261231_000020_scheduled_messages::Migration),
            Box::new(m20270101_000021_core_bounded_threads::Migration),
        ]
    }
}

/// The off-the-record room's own database: its one table, in a file of its own.
#[expect(
    dead_code,
    reason = "dark.db ownership moved to opensecond-plugin-dark; historical migration retained"
)]
#[derive(Debug)]
pub(crate) struct DarkMigrator;

#[async_trait]
impl MigratorTrait for DarkMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(m20261126_000017_dark::Migration)]
    }
}

/// The vector sidecar database (`vecs.db`): its `vecs` table and covering id index.
#[derive(Debug)]
pub(crate) struct VecsMigrator;

#[async_trait]
impl MigratorTrait for VecsMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261231_000005_vecs_sidecar::Migration),
            Box::new(m20261231_000009_vecs_scope_columns::Migration),
        ]
    }
}

#[cfg(test)]
mod tests {
    use sea_orm_migration::prelude::*;

    use super::*;

    /// The first migration only, as a database made before the second.
    struct FirstOnly;

    #[async_trait]
    impl MigratorTrait for FirstOnly {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            vec![Box::new(m20261125_000001_create_tables::Migration)]
        }
    }

    #[derive(DeriveIden)]
    enum Rooms {
        Table,
        Id,
        SeenAt,
    }

    #[derive(DeriveIden)]
    enum Messages {
        Table,
        RoomId,
        Author,
        Text,
        CreatedAt,
    }

    #[tokio::test]
    async fn the_upgrade_keeps_what_was_seen_seen() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        FirstOnly::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        // Three messages in Main at 10, 20 and 30 ms; Main seen at 25 ms.
        for at in [10_i64, 20, 30] {
            manager
                .exec_stmt(
                    Query::insert()
                        .into_table(Messages::Table)
                        .columns([
                            Messages::RoomId,
                            Messages::Author,
                            Messages::Text,
                            Messages::CreatedAt,
                        ])
                        .values([1.into(), "assistant".into(), "hi".into(), at.into()])
                        .unwrap()
                        .to_owned(),
                )
                .await
                .unwrap();
        }
        manager
            .exec_stmt(
                Query::update()
                    .table(Rooms::Table)
                    .value(Rooms::SeenAt, 25_i64)
                    .and_where(Expr::col(Rooms::Id).eq(1))
                    .to_owned(),
            )
            .await
            .unwrap();

        Migrator::up(&conn, None).await.unwrap();
        let seen_through = <crate::entity::room::Entity as sea_orm::EntityTrait>::find_by_id(1_i64)
            .one(&conn)
            .await
            .unwrap()
            .unwrap()
            .seen_through;
        assert_eq!(
            seen_through,
            Some(2),
            "the newest message at or before 25 ms"
        );
    }

    /// Every migration before the paired runners', as a database made before them.
    struct BeforePairedRunners;

    #[async_trait]
    impl MigratorTrait for BeforePairedRunners {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            Migrator::migrations()
                .into_iter()
                .take_while(|migration| migration.name() != "m20261128_000003_paired_runners")
                .collect()
        }
    }

    #[derive(DeriveIden)]
    enum PairingCodes {
        Table,
        CodeHash,
        CreatedAt,
        ExpiresAt,
    }

    #[tokio::test]
    async fn the_upgrade_adds_the_paired_runners_and_keeps_the_device_codes() {
        use sea_orm::{EntityTrait as _, PaginatorTrait as _};

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        BeforePairedRunners::up(&conn, None).await.unwrap();
        // The paired runners' migration is the first one pending; later ones may follow it.
        assert_eq!(
            Migrator::get_pending_migrations(&conn).await.unwrap().len(),
            Migrator::migrations().len() - BeforePairedRunners::migrations().len()
        );
        SchemaManager::new(&conn)
            .exec_stmt(
                Query::insert()
                    .into_table(PairingCodes::Table)
                    .columns([
                        PairingCodes::CodeHash,
                        PairingCodes::CreatedAt,
                        PairingCodes::ExpiresAt,
                    ])
                    .values([vec![7_u8; 32].into(), 10_i64.into(), 20_i64.into()])
                    .unwrap()
                    .to_owned(),
            )
            .await
            .unwrap();

        Migrator::up(&conn, None).await.unwrap();
        assert_eq!(
            crate::entity::pairing_code::Entity::find()
                .count(&conn)
                .await
                .unwrap(),
            1,
            "a device's code stays"
        );
        assert_eq!(
            crate::entity::paired_runner::Entity::find()
                .count(&conn)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            crate::entity::runner_code::Entity::find()
                .count(&conn)
                .await
                .unwrap(),
            0
        );
    }

    struct BeforeMessageQuotes;

    #[async_trait]
    impl MigratorTrait for BeforeMessageQuotes {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            Migrator::migrations()
                .into_iter()
                .take_while(|migration| migration.name() != "m20261204_000002_message_quotes")
                .collect()
        }
    }

    #[derive(DeriveIden)]
    enum LegacyMessages {
        #[sea_orm(iden = "messages")]
        Table,
        Id,
        RoomId,
        Author,
        Text,
        CreatedAt,
        ReplyToId,
    }

    #[derive(DeriveIden)]
    enum MessageReplyQuotes {
        Table,
        MessageId,
        QuoteText,
    }

    #[tokio::test]
    async fn message_quotes_migration_backfills_legacy_replies_and_excerpts() {
        use sea_orm::{EntityTrait as _, QueryOrder as _};

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        BeforeMessageQuotes::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        manager
            .exec_stmt(
                Query::insert()
                    .into_table(LegacyMessages::Table)
                    .columns([
                        LegacyMessages::Id,
                        LegacyMessages::RoomId,
                        LegacyMessages::Author,
                        LegacyMessages::Text,
                        LegacyMessages::CreatedAt,
                        LegacyMessages::ReplyToId,
                    ])
                    .values([
                        1_i64.into(),
                        1_i64.into(),
                        "user".into(),
                        "Original parent message".into(),
                        10_i64.into(),
                        Option::<i64>::None.into(),
                    ])
                    .unwrap()
                    .values([
                        2_i64.into(),
                        1_i64.into(),
                        "assistant".into(),
                        "Plain reply".into(),
                        20_i64.into(),
                        Some(1_i64).into(),
                    ])
                    .unwrap()
                    .values([
                        3_i64.into(),
                        1_i64.into(),
                        "user".into(),
                        "Excerpt reply".into(),
                        30_i64.into(),
                        Some(1_i64).into(),
                    ])
                    .unwrap()
                    .to_owned(),
            )
            .await
            .unwrap();
        manager
            .exec_stmt(
                Query::insert()
                    .into_table(MessageReplyQuotes::Table)
                    .columns([MessageReplyQuotes::MessageId, MessageReplyQuotes::QuoteText])
                    .values([3_i64.into(), "parent message".into()])
                    .unwrap()
                    .to_owned(),
            )
            .await
            .unwrap();

        Migrator::up(&conn, None).await.unwrap();
        let rows = crate::entity::message_quote::Entity::find()
            .order_by_asc(crate::entity::message_quote::Column::MessageId)
            .order_by_asc(crate::entity::message_quote::Column::Seq)
            .all(&conn)
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].message_id, 2);
        assert_eq!(rows[0].seq, 0);
        assert_eq!(rows[0].target_message_id, 1);
        assert_eq!(rows[0].excerpt, None);
        assert_eq!(rows[1].message_id, 3);
        assert_eq!(rows[1].seq, 0);
        assert_eq!(rows[1].target_message_id, 1);
        assert_eq!(rows[1].excerpt.as_deref(), Some("parent message"));
    }

    #[tokio::test]
    async fn every_migration_goes_down_and_up_again() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        assert!(
            Migrator::get_pending_migrations(&conn)
                .await
                .unwrap()
                .is_empty()
        );
        Migrator::down(&conn, None).await.unwrap();
        assert_eq!(
            Migrator::get_pending_migrations(&conn).await.unwrap().len(),
            Migrator::migrations().len()
        );
        Migrator::up(&conn, None).await.unwrap();
    }

    struct BeforePlanStepHygiene;

    #[async_trait]
    impl MigratorTrait for BeforePlanStepHygiene {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            Migrator::migrations()
                .into_iter()
                .take_while(|migration| migration.name() != "m20261204_000001_plan_step_hygiene")
                .collect()
        }
    }

    async fn step_snapshot(
        conn: &sea_orm::DatabaseConnection,
        issue_id: i64,
    ) -> Vec<(i32, String, Option<i64>)> {
        conn.query_all_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Sqlite,
            "SELECT step, state, finished FROM plan_steps WHERE issue = ? ORDER BY position ASC",
            vec![issue_id.into()],
        ))
        .await
        .unwrap()
        .into_iter()
        .map(|row| {
            (
                row.try_get_by_index::<i32>(0).unwrap(),
                row.try_get_by_index::<String>(1).unwrap(),
                row.try_get_by_index::<Option<i64>>(2).unwrap(),
            )
        })
        .collect()
    }

    async fn seed_hygiene_fixtures(conn: &sea_orm::DatabaseConnection) {
        let seed = [
            "INSERT INTO issues (id, title, owner, status, priority, created, updated) VALUES (1, 'Open work', 'assistant', 'working', 3, 10, 100);",
            "INSERT INTO plan_steps (issue, step, parent, position, title, state, started, finished, created, updated) VALUES
                (1, 1, NULL, 0, 'Done group', 'doing', 10, NULL, 10, 10),
                (1, 2, 1, 1, 'D1', 'done', 10, 20, 10, 20),
                (1, 3, 1, 2, 'D2', 'done', 20, 40, 10, 40),
                (1, 4, NULL, 3, 'Mixed group', 'doing', 10, NULL, 10, 10),
                (1, 5, 4, 4, 'M1', 'done', 10, 30, 10, 30),
                (1, 6, 4, 5, 'M2', 'skipped', 30, 55, 10, 55),
                (1, 7, NULL, 6, 'Skipped group', 'doing', 10, NULL, 10, 10),
                (1, 8, 7, 7, 'S1', 'skipped', 10, 25, 10, 25),
                (1, 9, 7, 8, 'S2', 'skipped', 25, 45, 10, 45),
                (1, 10, NULL, 9, 'Incomplete group', 'doing', 10, NULL, 10, 10),
                (1, 11, 10, 10, 'I1', 'done', 10, 15, 10, 15),
                (1, 12, 10, 11, 'I2', 'todo', NULL, NULL, 10, 10),
                (1, 13, NULL, 12, 'Active leaf', 'doing', 50, NULL, 10, 50);",
            "INSERT INTO issues (id, title, owner, status, priority, created, updated, done_at) VALUES (2, 'Done work', 'assistant', 'done', 3, 10, 500, 500);",
            "INSERT INTO plan_steps (issue, step, parent, position, title, state, started, finished, created, updated) VALUES
                (2, 1, NULL, 0, 'Done parent with doing child', 'doing', 10, NULL, 10, 10),
                (2, 2, 1, 1, 'Sub done', 'done', 10, 200, 10, 200),
                (2, 3, 1, 2, 'Sub doing', 'doing', 200, NULL, 10, 200),
                (2, 4, NULL, 3, 'Skipped parent', 'doing', 10, NULL, 10, 10),
                (2, 5, 4, 4, 'Sub skip 1', 'skipped', 10, 100, 10, 100),
                (2, 6, 4, 5, 'Sub skip 2', 'skipped', 100, 150, 10, 150),
                (2, 7, NULL, 6, 'Parent with todo child', 'doing', 10, NULL, 10, 10),
                (2, 8, 7, 7, 'Sub done 2', 'done', 10, 120, 10, 120),
                (2, 9, 7, 8, 'Sub todo', 'todo', NULL, NULL, 10, 10),
                (2, 10, NULL, 9, 'Leaf doing', 'doing', 250, NULL, 10, 250),
                (2, 11, NULL, 10, 'Leaf todo', 'todo', NULL, NULL, 10, 10);",
            "INSERT INTO issues (id, title, owner, status, priority, created, updated) VALUES (3, 'Canceled work', 'assistant', 'canceled', 3, 10, 600);",
            "INSERT INTO plan_steps (issue, step, parent, position, title, state, started, finished, created, updated) VALUES
                (3, 1, NULL, 0, 'All done parent', 'doing', 10, NULL, 10, 10),
                (3, 2, 1, 1, 'D1', 'done', 10, 80, 10, 80),
                (3, 3, 1, 2, 'D2', 'done', 80, 90, 10, 90),
                (3, 4, NULL, 3, 'Done+doing parent', 'doing', 10, NULL, 10, 10),
                (3, 5, 4, 4, 'DD1', 'done', 10, 110, 10, 110),
                (3, 6, 4, 5, 'DD2', 'doing', 110, NULL, 10, 110),
                (3, 7, NULL, 6, 'Skip+doing parent', 'doing', 10, NULL, 10, 10),
                (3, 8, 7, 7, 'SD1', 'skipped', 10, 130, 10, 130),
                (3, 9, 7, 8, 'SD2', 'doing', 130, NULL, 10, 130),
                (3, 10, NULL, 9, 'Todo+doing parent', 'doing', 10, NULL, 10, 10),
                (3, 11, 10, 10, 'TD1', 'todo', NULL, NULL, 10, 10),
                (3, 12, 10, 11, 'TD2', 'doing', 140, NULL, 10, 140),
                (3, 13, NULL, 12, 'Leaf doing', 'doing', 150, NULL, 10, 150);",
        ];
        for sql in seed {
            conn.execute_unprepared(sql).await.unwrap();
        }
    }

    #[tokio::test]
    async fn the_upgrade_reconciles_stale_doing_steps_and_rolls_up_parents_idempotently() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        BeforePlanStepHygiene::up(&conn, None).await.unwrap();
        seed_hygiene_fixtures(&conn).await;

        Migrator::up(&conn, None).await.unwrap();

        let open_first = step_snapshot(&conn, 1).await;
        assert_eq!(
            open_first,
            vec![
                (1, "done".to_owned(), Some(40)),
                (2, "done".to_owned(), Some(20)),
                (3, "done".to_owned(), Some(40)),
                (4, "done".to_owned(), Some(55)),
                (5, "done".to_owned(), Some(30)),
                (6, "skipped".to_owned(), Some(55)),
                (7, "skipped".to_owned(), Some(45)),
                (8, "skipped".to_owned(), Some(25)),
                (9, "skipped".to_owned(), Some(45)),
                (10, "doing".to_owned(), None),
                (11, "done".to_owned(), Some(15)),
                (12, "todo".to_owned(), None),
                (13, "doing".to_owned(), None),
            ]
        );

        let done_first = step_snapshot(&conn, 2).await;
        assert_eq!(
            done_first,
            vec![
                (1, "done".to_owned(), Some(500)),
                (2, "done".to_owned(), Some(200)),
                (3, "done".to_owned(), Some(500)),
                (4, "skipped".to_owned(), Some(150)),
                (5, "skipped".to_owned(), Some(100)),
                (6, "skipped".to_owned(), Some(150)),
                (7, "done".to_owned(), Some(500)),
                (8, "done".to_owned(), Some(120)),
                (9, "todo".to_owned(), None),
                (10, "done".to_owned(), Some(500)),
                (11, "todo".to_owned(), None),
            ]
        );

        let canceled_first = step_snapshot(&conn, 3).await;
        assert_eq!(
            canceled_first,
            vec![
                (1, "done".to_owned(), Some(90)),
                (2, "done".to_owned(), Some(80)),
                (3, "done".to_owned(), Some(90)),
                (4, "done".to_owned(), Some(600)),
                (5, "done".to_owned(), Some(110)),
                (6, "skipped".to_owned(), Some(600)),
                (7, "skipped".to_owned(), Some(600)),
                (8, "skipped".to_owned(), Some(130)),
                (9, "skipped".to_owned(), Some(600)),
                (10, "skipped".to_owned(), Some(600)),
                (11, "todo".to_owned(), None),
                (12, "skipped".to_owned(), Some(600)),
                (13, "skipped".to_owned(), Some(600)),
            ]
        );

        // Re-running the hygiene migration (on the pre-Phase-4 schema) is idempotent, and
        // migrating forward preserves every step verbatim.
        Migrator::down(&conn, Some(20)).await.unwrap();
        m20261204_000001_plan_step_hygiene::Migration
            .up(&SchemaManager::new(&conn))
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        assert_eq!(step_snapshot(&conn, 1).await, open_first);
        assert_eq!(step_snapshot(&conn, 2).await, done_first);
        assert_eq!(step_snapshot(&conn, 3).await, canceled_first);
    }

    #[tokio::test]
    async fn the_spaces_migration_seeds_the_personal_space_and_goes_down_and_up() {
        use sea_orm::EntityTrait as _;

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let personal = crate::entity::space::Entity::find_by_id(1)
            .one(&conn)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(personal.name, "Personal");
        assert_eq!(personal.kind, "personal");
        assert_eq!(
            personal.home_room_id,
            Some(opensecond_core::RoomId::MAIN.get())
        );
        assert_eq!(personal.id, opensecond_core::SpaceId::PERSONAL.get());

        // Going down past the spaces migration (and the ones after it) drops its table and
        // nothing older.
        Migrator::down(&conn, Some(37)).await.unwrap();
        let pending = Migrator::get_pending_migrations(&conn).await.unwrap();
        assert_eq!(
            pending
                .iter()
                .map(|m| m.name().to_owned())
                .collect::<Vec<_>>(),
            [
                "m20261215_000001_spaces",
                "m20261216_000001_prefix_ledger",
                "m20261217_000001_multi_agent_channels",
                "m20261218_000001_task_rounds_and_event_kind",
                "m20261219_000001_connections",
                "m20261220_000001_connectors",
                "m20261221_000001_task_spaces_and_goal_links",
                "m20261222_000001_dependency_links",
                "m20261223_000001_inbound_clients_and_requests",
                "m20261224_000001_message_blocks",
                "m20261224_000002_device_platform",
                "m20261225_000001_compute_cutover",
                "m20261226_000001_space_scoped_agents",
                "m20261227_000001_connector_routing",
                "m20261228_000001_agent_work_target",
                "m20261228_000002_live_activities",
                "m20261229_000001_agent_supervision",
                "m20261230_000001_unify_threads_storage",
                "m20261231_000001_agent_first_architecture",
                "m20261231_000002_perf_hot_path_indexes",
                "m20261231_000003_index_hygiene",
                "m20261231_000004_backfill_assistant_attribution",
                "m20261231_000006_drop_obsolete_tables",
                "m20261231_000007_room_space_consistency",
                "m20261231_000008_group_and_agent_info",
                "m20261231_000010_sync_changes",
                "m20261231_000011_file_image_metadata",
                "m20261231_000012_backfill_seen_through",
                "m20261231_000013_agent_brain_preferred_accounts",
                "m20261231_000014_work_item_lifecycle",
                "m20261231_000015_release_build_provenance",
                "m20261231_000016_generic_plugin_sockets",
                "m20261231_000017_drop_configured_agents_project_fk",
                "m20261231_000018_room_compute_overrides",
                "m20261231_000019_mentions_hatching_and_attributions",
                "m20261231_000020_scheduled_messages",
                "m20270101_000021_core_bounded_threads",
            ]
        );
        let manager = SchemaManager::new(&conn);
        assert!(!manager.has_table("spaces").await.unwrap());
        assert!(manager.has_table("rooms").await.unwrap());

        // Up again re-seeds the same row.
        Migrator::up(&conn, None).await.unwrap();
        let again = crate::entity::space::Entity::find()
            .all(&conn)
            .await
            .unwrap();
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].home_room_id, Some(1));
    }

    struct BeforeMultiAgentChannels;

    #[async_trait]
    impl MigratorTrait for BeforeMultiAgentChannels {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            Migrator::migrations()
                .into_iter()
                .take_while(|migration| migration.name() != "m20261217_000001_multi_agent_channels")
                .collect()
        }
    }

    #[tokio::test]
    async fn the_multi_agent_migration_backfills_scopes_and_goes_down_and_up() {
        use sea_orm::EntityTrait as _;

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        BeforeMultiAgentChannels::up(&conn, None).await.unwrap();
        for sql in [
            "INSERT INTO rooms (id, name, created_at, parent) VALUES (2, 'api', 10, 1)",
            "INSERT INTO rooms (id, name, created_at, parent) VALUES (3, 'Scribe', 10, 1)",
            "INSERT INTO issues (id, title, owner, status, priority, created, updated) VALUES (1, 'Ship', 'assistant', 'todo', 3, 10, 10)",
            "INSERT INTO rooms (id, name, created_at, parent, task) VALUES (4, 'Ship', 10, 2, 1)",
            "INSERT INTO configured_agents (id, name, principal, room_id, enabled, worker_shell, made_room, created_at, updated_at) VALUES ('scribe', 'Scribe', 'owner', 3, 1, 0, 1, 10, 10)",
        ] {
            conn.execute_unprepared(sql).await.unwrap();
        }

        Migrator::up(&conn, None).await.unwrap();
        let rows = crate::entity::room::Entity::find()
            .all(&conn)
            .await
            .unwrap();
        let by_id = |id: i64| rows.iter().find(|row| row.id == id).unwrap().clone();
        assert!(
            rows.iter().all(|row| row.space_id == 1),
            "every room is Personal"
        );
        assert_eq!(by_id(1).visibility, "private", "Main");
        assert_eq!(by_id(2).visibility, "public");
        assert_eq!(by_id(3).visibility, "private", "an agent's own room");
        assert_eq!(by_id(2).kind, "ongoing");
        assert_eq!(by_id(4).kind, "bounded", "a task's room");
        let agent = crate::entity::configured_agent::Entity::find_by_id("scribe".to_owned())
            .one(&conn)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(agent.session_scope, "per_channel");

        // Down (past the migrations after it too) drops exactly what it added, and nothing older.
        Migrator::down(&conn, Some(35)).await.unwrap();
        let manager = SchemaManager::new(&conn);
        for table in [
            "scope_agents",
            "agent_cursors",
            "message_hops",
            "scope_stars",
            "external_connections",
        ] {
            assert!(!manager.has_table(table).await.unwrap(), "{table}");
        }
        for column in ["space_id", "visibility", "kind"] {
            assert!(
                !manager.has_column("rooms", column).await.unwrap(),
                "{column}"
            );
        }
        assert!(
            !manager
                .has_column("configured_agents", "session_scope")
                .await
                .unwrap()
        );
        assert!(manager.has_table("prefix_ledger").await.unwrap());

        // And up again backfills the same.
        Migrator::up(&conn, None).await.unwrap();
        let again = crate::entity::room::Entity::find_by_id(4_i64)
            .one(&conn)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again.kind, "bounded");
    }

    struct BeforeTaskRounds;

    #[async_trait]
    impl MigratorTrait for BeforeTaskRounds {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            Migrator::migrations()
                .into_iter()
                .take_while(|migration| {
                    migration.name() != "m20261218_000001_task_rounds_and_event_kind"
                })
                .collect()
        }
    }

    #[tokio::test]
    async fn the_rounds_migration_keeps_old_rows_and_goes_down_and_up() {
        use sea_orm::{ColumnTrait as _, EntityTrait as _, QueryFilter as _};

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        BeforeTaskRounds::up(&conn, None).await.unwrap();
        for sql in [
            "INSERT INTO issues (id, title, owner, status, priority, created, updated) VALUES (1, 'Ship', 'assistant', 'todo', 3, 10, 10)",
            "INSERT INTO artifacts (id, issue, ref, kind, at) VALUES (1, 1, '/tmp/a.png', 'image', 10)",
            "INSERT INTO issue_events (id, issue, at, who, text) VALUES (1, 1, 10, 'assistant', 'Created')",
        ] {
            conn.execute_unprepared(sql).await.unwrap();
        }

        Migrator::up(&conn, None).await.unwrap();
        let artifact = conn
            .query_one_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Sqlite,
                "SELECT round, round_label, position FROM artifacts WHERE id = ?",
                vec![1_i64.into()],
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(artifact.try_get_by_index::<Option<i32>>(0).unwrap(), None);
        assert_eq!(
            artifact.try_get_by_index::<Option<String>>(1).unwrap(),
            None
        );
        assert_eq!(artifact.try_get_by_index::<i32>(2).unwrap(), 0);
        let line = crate::entity::message::Entity::find()
            .filter(crate::entity::message::Column::LegacyEventId.eq(1_i64))
            .one(&conn)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(line.event_kind, None);
        assert_eq!(line.event_round, None);
        assert!(
            !SchemaManager::new(&conn)
                .has_table("issue_events")
                .await
                .unwrap()
        );

        Migrator::down(&conn, Some(34)).await.unwrap();
        let manager = SchemaManager::new(&conn);
        for column in ["round", "round_label", "position"] {
            assert!(
                !manager.has_column("artifacts", column).await.unwrap(),
                "{column}"
            );
        }
        for column in ["kind", "round"] {
            assert!(
                !manager.has_column("issue_events", column).await.unwrap(),
                "{column}"
            );
        }
        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_column("artifacts", "position").await.unwrap());
    }

    #[tokio::test]
    async fn the_connections_migration_keeps_the_ledger_append_only_and_goes_down_and_up() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        for table in [
            "space_bindings",
            "connection_policies",
            "connection_states",
            "action_ledger",
        ] {
            assert!(manager.has_table(table).await.unwrap(), "{table}");
        }
        for column in ["slug", "description", "accent", "default_model"] {
            assert!(
                manager.has_column("spaces", column).await.unwrap(),
                "{column}"
            );
        }
        conn.execute_unprepared(
            "INSERT INTO action_ledger (at_ms, connection_id, kind, action_group, tool, space_id, \
             agent_id, decision) VALUES (1, 'chrome:1', 'device', 'read', 'browser_open', '1', \
             'main', 'allowed')",
        )
        .await
        .unwrap();
        for refused in [
            "UPDATE action_ledger SET decision = 'never'",
            "DELETE FROM action_ledger",
            "INSERT INTO action_ledger (at_ms, connection_id, kind, action_group, tool, space_id, \
             agent_id, decision) VALUES (1, 'x', 'printer', 'read', 't', '1', 'main', 'allowed')",
            "INSERT INTO action_ledger (at_ms, connection_id, kind, action_group, tool, space_id, \
             agent_id, decision) VALUES (1, 'x', 'app', 'read', 't', '1', 'main', 'maybe')",
        ] {
            assert!(conn.execute_unprepared(refused).await.is_err(), "{refused}");
        }

        Migrator::down(&conn, Some(33)).await.unwrap();
        assert!(!manager.has_table("action_ledger").await.unwrap());
        assert!(!manager.has_table("space_bindings").await.unwrap());
        assert!(!manager.has_column("spaces", "slug").await.unwrap());
        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_table("action_ledger").await.unwrap());
    }

    #[tokio::test]
    async fn the_connectors_migration_adds_its_three_tables_and_goes_down_and_up() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        for table in [
            "connector_connections",
            "connection_secrets",
            "connector_cursors",
        ] {
            assert!(manager.has_table(table).await.unwrap(), "{table}");
        }
        assert!(
            conn.execute_unprepared(
                "INSERT INTO connector_connections (id, connector, auth, created_at, updated_at) \
                 VALUES ('gmail:home', 'gmail', 'maybe', 1, 1)",
            )
            .await
            .is_err(),
            "an auth state the table doesn't take"
        );
        Migrator::down(&conn, Some(32)).await.unwrap();
        assert!(!manager.has_table("connector_connections").await.unwrap());
        assert!(manager.has_table("action_ledger").await.unwrap());
        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_table("connection_secrets").await.unwrap());
    }

    #[tokio::test]
    async fn tasks_get_their_space_from_their_channel_project_or_parent_and_goals_their_links() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        // Back to before tasks had Spaces, with tasks made then.
        Migrator::down(&conn, Some(31)).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(!manager.has_column("issues", "space_id").await.unwrap());
        assert!(!manager.has_table("goal_links").await.unwrap());
        for statement in [
            "INSERT INTO spaces (id, name, kind, created_at) VALUES (2, 'Office', 'shared', 1)",
            "INSERT INTO projects (id, name, created, updated) VALUES (7, 'Launch', 1, 1)",
            "INSERT INTO rooms (id, name, created_at, parent, space_id) VALUES (2, 'office', 10, 1, 2)",
            "INSERT INTO rooms (id, name, created_at, parent, space_id, project_id) \
             VALUES (3, 'launch', 10, 1, 2, 7)",
            // Made in the Office Channel.
            "INSERT INTO issues (id, title, owner, status, priority, created, updated, room) \
             VALUES (1, 'In a Channel', 'person', 'todo', 3, 10, 10, 2)",
            // In a project whose room is in the Office Space.
            "INSERT INTO issues (id, title, owner, status, priority, created, updated, pid) \
             VALUES (2, 'In a project', 'person', 'todo', 3, 10, 10, 7)",
            // Two levels under the first.
            "INSERT INTO issues (id, title, owner, status, priority, created, updated, parent) \
             VALUES (3, 'Under it', 'person', 'todo', 3, 10, 10, 1)",
            "INSERT INTO issues (id, title, owner, status, priority, created, updated, parent) \
             VALUES (4, 'Under that', 'person', 'todo', 3, 10, 10, 3)",
            // Nothing to go by.
            "INSERT INTO issues (id, title, owner, status, priority, created, updated) \
             VALUES (5, 'Loose', 'person', 'todo', 3, 10, 10)",
        ] {
            conn.execute_unprepared(statement).await.unwrap();
        }
        Migrator::up(&conn, None).await.unwrap();
        let spaces: Vec<(i64, Option<i64>)> = {
            use sea_orm::{FromQueryResult, Statement};
            #[derive(FromQueryResult)]
            struct Row {
                id: i64,
                space_id: Option<i64>,
            }
            Row::find_by_statement(Statement::from_string(
                conn.get_database_backend(),
                "SELECT tw.task_id AS id, r.space_id FROM thread_work tw \
                 JOIN rooms r ON r.id = tw.room_id ORDER BY tw.task_id",
            ))
            .all(&conn)
            .await
            .unwrap()
            .into_iter()
            .map(|row| (row.id, row.space_id))
            .collect()
        };
        assert_eq!(
            spaces,
            [
                (1, Some(2)),
                (2, Some(2)),
                (3, Some(2)),
                (4, Some(2)),
                (5, Some(1))
            ],
            "Channel, project room, parent (at any depth), else the Personal Space"
        );
        conn.execute_unprepared(
            "INSERT INTO goal_links (goal_id, target_kind, target_id, created_at_ms) \
             VALUES (1, 'space', '2', 1)",
        )
        .await
        .unwrap();
        for refused in [
            "INSERT INTO goal_links (goal_id, target_kind, target_id, created_at_ms) \
             VALUES (1, 'space', '2', 2)",
            "INSERT INTO goal_links (goal_id, target_kind, target_id, created_at_ms) \
             VALUES (1, 'project', '7', 1)",
        ] {
            assert!(conn.execute_unprepared(refused).await.is_err(), "{refused}");
        }
        Migrator::down(&conn, Some(31)).await.unwrap();
        assert!(!manager.has_table("goal_links").await.unwrap());
        assert!(
            manager.has_column("issues", "area").await.unwrap(),
            "legacy columns stay"
        );
        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_table("thread_work").await.unwrap());
        assert!(!manager.has_table("issues").await.unwrap());
    }

    #[tokio::test]
    async fn compute_cutover_migration_creates_tables_and_cleans_legacy_room_accounts() {
        use sea_orm::EntityTrait;

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        Migrator::down(&conn, Some(26)).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(!manager.has_table("compute_policies").await.unwrap());
        conn.execute_unprepared(
            "INSERT INTO settings (key, value) VALUES ('roomAccount:1', '\"a\"'), ('keepMe', '1')",
        )
        .await
        .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        for table in [
            "compute_policies",
            "space_compute_configs",
            "space_compute_grants",
            "agent_brains",
            "compute_target_health",
        ] {
            assert!(manager.has_table(table).await.unwrap(), "{table}");
        }
        let rows = crate::entity::setting::Entity::find()
            .all(&conn)
            .await
            .unwrap();
        assert!(rows.iter().all(|r| r.key != "roomAccount:1"));
        assert!(rows.iter().any(|r| r.key == "keepMe"));
        Migrator::down(&conn, Some(26)).await.unwrap();
        for table in [
            "compute_policies",
            "space_compute_configs",
            "space_compute_grants",
            "agent_brains",
            "compute_target_health",
        ] {
            assert!(!manager.has_table(table).await.unwrap(), "{table}");
        }
        Migrator::up(&conn, None).await.unwrap();
    }

    #[tokio::test]
    async fn space_scoped_agents_migration_backfills_home_space_and_goes_down_and_up() {
        use sea_orm::{EntityTrait as _, Statement};

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        Migrator::down(&conn, Some(25)).await.unwrap();
        let manager = SchemaManager::new(&conn);
        for col in ["home_space", "principal_kind"] {
            assert!(!manager.has_column("configured_agents", col).await.unwrap());
        }

        for sql in [
            "INSERT INTO spaces (id, name, kind, created_at) VALUES (2, 'Engineering', 'shared', 1)",
            "INSERT INTO spaces (id, name, kind, created_at) VALUES (3, 'Client Northwind', 'agent', 1)",
            "INSERT INTO rooms (id, name, created_at, parent, space_id) VALUES (2, 'eng-lead', 10, 1, 2)",
            "INSERT INTO rooms (id, name, created_at, parent, space_id) VALUES (3, 'northwind-liaison', 10, 1, 3)",
            "INSERT INTO rooms (id, name, created_at, parent, space_id) VALUES (4, 'personal-helper', 10, 1, 1)",
            "INSERT INTO configured_agents (id, name, principal, room_id, enabled, worker_shell, made_room, created_at, updated_at) \
             VALUES ('eng-lead', 'Engineering Lead', 'owner', 2, 1, 0, 1, 10, 10)",
            "INSERT INTO configured_agents (id, name, principal, room_id, enabled, worker_shell, made_room, created_at, updated_at) \
             VALUES ('northwind-liaison', 'Northwind Liaison', 'Northwind Corp', 3, 1, 0, 1, 10, 10)",
            "INSERT INTO configured_agents (id, name, principal, room_id, enabled, worker_shell, made_room, created_at, updated_at) \
             VALUES ('personal-helper', 'Personal Helper', 'owner', 4, 1, 0, 1, 10, 10)",
        ] {
            conn.execute_unprepared(sql).await.unwrap();
        }

        Migrator::up(&conn, None).await.unwrap();
        for col in ["home_space", "principal_kind"] {
            assert!(manager.has_column("configured_agents", col).await.unwrap());
        }
        assert!(
            manager
                .has_index("configured_agents", "idx_configured_agents_home_space")
                .await
                .unwrap()
        );

        let rows = crate::entity::configured_agent::Entity::find()
            .all(&conn)
            .await
            .unwrap();
        for (id, space, kind) in [
            ("main", 1, "internal_specialist"),
            ("eng-lead", 2, "internal_specialist"),
            ("northwind-liaison", 3, "external_principal"),
            ("personal-helper", 1, "internal_specialist"),
        ] {
            let row = rows.iter().find(|r| r.id == id).unwrap();
            assert_eq!(
                (row.home_space, row.principal_kind.as_str()),
                (space, kind),
                "{id}"
            );
        }

        // Re-running m20261226_000001 directly is idempotent against the pre-agent-first schema
        // (where configured_agents.room_id still exists).
        Migrator::down(&conn, Some(19)).await.unwrap();
        m20261226_000001_space_scoped_agents::Migration
            .up(&manager)
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();

        // Down drops index first and removes both columns cleanly.
        Migrator::down(&conn, Some(25)).await.unwrap();
        for col in ["home_space", "principal_kind"] {
            assert!(!manager.has_column("configured_agents", col).await.unwrap());
        }
        assert!(
            conn.query_one_raw(Statement::from_string(
                conn.get_database_backend(),
                "SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_configured_agents_home_space'",
            ))
            .await
            .unwrap()
            .is_none()
        );

        Migrator::up(&conn, None).await.unwrap();
        assert!(
            manager
                .has_column("configured_agents", "home_space")
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn connector_routing_migration_is_idempotent_and_reversible() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(manager.has_table("connector_routing_rules").await.unwrap());

        m20261227_000001_connector_routing::Migration
            .up(&manager)
            .await
            .unwrap();

        Migrator::down(&conn, Some(24)).await.unwrap();
        assert!(!manager.has_table("connector_routing_rules").await.unwrap());

        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_table("connector_routing_rules").await.unwrap());
    }

    #[tokio::test]
    async fn agent_work_target_migration_keeps_older_rows_and_goes_down_and_up() {
        use sea_orm::EntityTrait as _;

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        Migrator::down(&conn, Some(23)).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(
            !manager
                .has_column("agent_brains", "work_json")
                .await
                .unwrap()
        );
        assert!(
            !manager
                .has_column("agent_brains", "strict_provider")
                .await
                .unwrap()
        );
        conn.execute_unprepared(
            "INSERT INTO agent_brains (agent_id, options_json, updated_at) VALUES ('main', '{}', 1)",
        )
        .await
        .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let row = crate::entity::agent_brain::Entity::find_by_id("main")
            .one(&conn)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.work_json, None);
        assert_eq!(row.work_options_json, "{}");
        assert!(!row.low_effort_events);
        assert!(!row.strict_provider);
    }

    #[tokio::test]
    async fn live_activities_migration_is_idempotent_and_reversible() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        m20261228_000002_live_activities::Migration
            .up(&manager)
            .await
            .unwrap();
        Migrator::down(&conn, Some(22)).await.unwrap();
        for table in ["live_activities", "live_activity_start_tokens"] {
            assert!(!manager.has_table(table).await.unwrap(), "{table}");
        }
        Migrator::up(&conn, None).await.unwrap();
        for table in ["live_activities", "live_activity_start_tokens"] {
            assert!(manager.has_table(table).await.unwrap(), "{table}");
        }
    }

    #[tokio::test]
    async fn agent_supervision_migration_is_idempotent_and_reversible() {
        use sea_orm::{EntityTrait as _, Statement};

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        Migrator::down(&conn, Some(21)).await.unwrap();
        let manager = SchemaManager::new(&conn);
        for col in [
            "reports_to",
            "budget_limit_cents",
            "budget_spent_cents",
            "visibility_mode",
            "escalation_policy",
            "escalation_note",
        ] {
            assert!(!manager.has_column("configured_agents", col).await.unwrap());
        }

        Migrator::up(&conn, None).await.unwrap();
        for col in [
            "reports_to",
            "budget_limit_cents",
            "budget_spent_cents",
            "visibility_mode",
            "escalation_policy",
            "escalation_note",
        ] {
            assert!(manager.has_column("configured_agents", col).await.unwrap());
        }
        assert!(
            manager
                .has_index("configured_agents", "idx_configured_agents_reports_to")
                .await
                .unwrap()
        );

        let main = crate::entity::configured_agent::Entity::find_by_id("main".to_owned())
            .one(&conn)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(main.reports_to, None);
        assert_eq!(main.budget_limit_cents, None);
        assert_eq!(main.budget_spent_cents, 0);
        assert_eq!(main.visibility_mode, "auto");
        assert_eq!(main.escalation_policy, "one_hop");
        assert_eq!(main.escalation_note, None);

        // Re-running up is idempotent.
        m20261229_000001_agent_supervision::Migration
            .up(&manager)
            .await
            .unwrap();

        Migrator::down(&conn, Some(21)).await.unwrap();
        for col in [
            "reports_to",
            "budget_limit_cents",
            "budget_spent_cents",
            "visibility_mode",
            "escalation_policy",
            "escalation_note",
        ] {
            assert!(!manager.has_column("configured_agents", col).await.unwrap());
        }
        assert!(
            conn.query_one_raw(Statement::from_string(
                conn.get_database_backend(),
                "SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_configured_agents_reports_to'",
            ))
            .await
            .unwrap()
            .is_none()
        );

        Migrator::up(&conn, None).await.unwrap();
        assert!(
            manager
                .has_column("configured_agents", "reports_to")
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn perf_hot_path_indexes_migration_backfills_closed_threads_idempotently() {
        use sea_orm::Statement;

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        Migrator::down(&conn, Some(18)).await.unwrap();

        for sql in [
            "INSERT INTO rooms (id, name, created_at, parent, task, seen_through, space_id, visibility, kind) VALUES \
                (10, 'Done thread', 10, 1, 100, NULL, 1, 'private', 'bounded'), \
                (11, 'Open thread', 10, 1, 101, NULL, 1, 'private', 'bounded'), \
                (12, 'Canceled thread', 10, 1, 102, 5, 1, 'private', 'bounded')",
            "INSERT INTO thread_work (room_id, task_id, owner, assignee_kind, assignee_agent_id, status, updated) VALUES \
                (10, 100, 'owner', 'human', NULL, 'done', 10), \
                (11, 101, 'owner', 'human', NULL, 'working', 10), \
                (12, 102, 'owner', 'human', NULL, 'canceled', 10)",
            "INSERT INTO messages (id, room_id, author, text, created_at) VALUES \
                (1, 10, 'assistant', 'finished', 10), \
                (2, 10, 'assistant', 'summary', 20), \
                (3, 11, 'assistant', 'still working', 30), \
                (5, 12, 'assistant', 'old', 40), \
                (6, 12, 'assistant', 'later', 50)",
        ] {
            conn.execute_unprepared(sql).await.unwrap();
        }

        Migrator::up(&conn, Some(1)).await.unwrap();
        let manager = SchemaManager::new(&conn);
        for (table, index) in [
            ("messages", "idx_messages_room_author_event_id"),
            ("thread_work", "idx_thread_work_status_done_at"),
            ("thread_work", "idx_thread_work_kind_status"),
            ("runs", "idx_runs_task_ended"),
            ("rooms", "idx_rooms_task_id"),
        ] {
            assert!(
                manager.has_index(table, index).await.unwrap(),
                "{table}.{index}"
            );
        }

        let seen = |id: i64| {
            let conn = &conn;
            async move {
                let row = conn
                    .query_one_raw(Statement::from_sql_and_values(
                        conn.get_database_backend(),
                        "SELECT seen_through FROM rooms WHERE id = ?",
                        [id.into()],
                    ))
                    .await
                    .unwrap()
                    .unwrap();
                row.try_get::<Option<i64>>("", "seen_through").unwrap()
            }
        };
        assert_eq!(seen(10).await, Some(2));
        assert_eq!(seen(11).await, None, "open task stays unread");
        assert_eq!(seen(12).await, Some(5), "existing cursor untouched");

        // Re-running up is idempotent.
        m20261231_000002_perf_hot_path_indexes::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(seen(10).await, Some(2));
        assert_eq!(seen(11).await, None);
        assert_eq!(seen(12).await, Some(5));

        let fk_rows = conn
            .query_all_raw(Statement::from_string(
                conn.get_database_backend(),
                "PRAGMA foreign_key_check",
            ))
            .await
            .unwrap();
        assert!(fk_rows.is_empty());

        Migrator::down(&conn, Some(3)).await.unwrap();
        for (table, index) in [
            ("messages", "idx_messages_room_author_event_id"),
            ("thread_work", "idx_thread_work_status_done_at"),
            ("thread_work", "idx_thread_work_kind_status"),
            ("runs", "idx_runs_task_ended"),
            ("rooms", "idx_rooms_task_id"),
        ] {
            assert!(
                !manager.has_index(table, index).await.unwrap(),
                "{table}.{index} should be dropped"
            );
        }
        assert_eq!(seen(10).await, Some(2), "down preserves seen_through");

        Migrator::up(&conn, None).await.unwrap();
        assert!(
            manager
                .has_index("messages", "idx_messages_room_author_event_id")
                .await
                .unwrap()
        );
    }

    async fn explain_query_plan(conn: &sea_orm::DatabaseConnection, sql: &str) -> String {
        use sea_orm::Statement;

        let rows = conn
            .query_all_raw(Statement::from_string(
                conn.get_database_backend(),
                format!("EXPLAIN QUERY PLAN {sql}"),
            ))
            .await
            .unwrap();
        rows.into_iter()
            .map(|row| row.try_get_by_index::<String>(3).unwrap())
            .collect::<Vec<_>>()
            .join(" | ")
    }

    async fn table_count(conn: &sea_orm::DatabaseConnection, table: &str) -> i64 {
        use sea_orm::Statement;

        conn.query_one_raw(Statement::from_string(
            conn.get_database_backend(),
            format!("SELECT COUNT(*) FROM {table}"),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap()
    }

    async fn assert_sqlite_healthy(conn: &sea_orm::DatabaseConnection) {
        use sea_orm::Statement;

        let fk_rows = conn
            .query_all_raw(Statement::from_string(
                conn.get_database_backend(),
                "PRAGMA foreign_key_check",
            ))
            .await
            .unwrap();
        assert!(fk_rows.is_empty(), "PRAGMA foreign_key_check returned rows");

        let integrity: Vec<String> = conn
            .query_all_raw(Statement::from_string(
                conn.get_database_backend(),
                "PRAGMA integrity_check",
            ))
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.try_get_by_index(0).unwrap())
            .collect();
        assert_eq!(integrity, ["ok"]);
    }

    async fn seed_index_hygiene_fixtures(conn: &sea_orm::DatabaseConnection) {
        for sql in [
            "INSERT INTO rooms (id, name, created_at, parent, task, space_id, visibility, kind) VALUES \
                (10, 'Parent thread', 10, 1, 100, 1, 'private', 'bounded'), \
                (11, 'Child thread', 11, 10, 101, 1, 'private', 'bounded')",
            "INSERT INTO thread_work (room_id, task_id, owner, assignee_kind, assignee_agent_id, status, updated, parent_thread_id) VALUES \
                (10, 100, 'owner', 'human', NULL, 'todo', 10, NULL), \
                (11, 101, 'owner', 'human', NULL, 'todo', 11, 10)",
        ] {
            conn.execute_unprepared(sql).await.unwrap();
        }
        let big_steps = "x".repeat(4096);
        for i in 1..=20_i64 {
            conn.execute_unprepared(&format!(
                "INSERT INTO messages (id, room_id, author, text, created_at) VALUES ({i}, 1, 'assistant', 'reply {i}', {i})"
            ))
            .await
            .unwrap();
            conn.execute_unprepared(&format!(
                "INSERT INTO message_traces (message_id, summary, steps, cut, session) VALUES \
                 ({i}, '{{\"steps\":2}}', '{big_steps}', 0, NULL)"
            ))
            .await
            .unwrap();
            conn.execute_unprepared(&format!(
                "INSERT INTO message_refs (message_id, refs) VALUES ({i}, '[{{\"kind\":\"pr\"}}]')"
            ))
            .await
            .unwrap();
        }
        for i in 1..=30_i64 {
            let text = if i % 3 == 0 {
                "quiet".to_owned()
            } else {
                format!("event-{i}")
            };
            conn.execute_unprepared(&format!(
                "INSERT INTO log (at, text) VALUES ({i}, '{text}')"
            ))
            .await
            .unwrap();
        }
    }

    async fn assert_index_hygiene_query_plans(conn: &sea_orm::DatabaseConnection) {
        let plans = [
            (
                "SELECT message_id, summary FROM message_traces WHERE message_id IN (1, 2, 3)",
                "COVERING INDEX idx_message_traces_message_summary",
            ),
            (
                "SELECT message_id, refs FROM message_refs WHERE message_id IN (1, 2, 3)",
                "INTEGER PRIMARY KEY",
            ),
            (
                "SELECT COUNT(*) FROM log WHERE text = 'quiet' AND at >= 10",
                "COVERING INDEX idx_log_text_at",
            ),
            (
                "SELECT id, at, text FROM log WHERE at >= 10 ORDER BY at DESC LIMIT 10",
                "INDEX idx_log_at",
            ),
            (
                "SELECT id FROM rooms WHERE task = 100",
                "COVERING INDEX rooms_task",
            ),
            (
                "SELECT task FROM rooms WHERE task IS NOT NULL",
                "COVERING INDEX rooms_task",
            ),
            (
                "SELECT room_id FROM thread_work WHERE parent_thread_id = 10",
                "COVERING INDEX idx_thread_work_parent_thread",
            ),
            (
                "SELECT * FROM thread_work WHERE kind IS NULL AND parent_thread_id IS NULL AND status IN ('todo', 'working', 'waiting')",
                "INDEX idx_thread_work_kind_status",
            ),
        ];
        for (query, expected) in plans {
            let plan = explain_query_plan(conn, query).await;
            assert!(
                plan.contains(expected),
                "query `{query}` expected `{expected}`, got `{plan}`"
            );
        }
        let refs_plan = explain_query_plan(
            conn,
            "SELECT message_id, refs FROM message_refs WHERE message_id IN (1, 2, 3)",
        )
        .await;
        assert!(
            !refs_plan.contains("SCAN message_refs"),
            "unexpected scan for message_refs: {refs_plan}"
        );
    }

    async fn assert_index_state(
        manager: &SchemaManager<'_>,
        present: &[(&str, &str)],
        absent: &[(&str, &str)],
    ) {
        for (table, index) in present {
            assert!(
                manager.has_index(*table, *index).await.unwrap(),
                "{table}.{index} should exist"
            );
        }
        for (table, index) in absent {
            assert!(
                !manager.has_index(*table, *index).await.unwrap(),
                "{table}.{index} should not exist"
            );
        }
    }

    #[tokio::test]
    async fn index_hygiene_migration_is_idempotent_reversible_and_used_by_planner() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("index-hygiene.db");
        let url = crate::DatabaseUrl::from_path(&db_path).unwrap();
        let mut opts = crate::connect_options(&url, true, crate::Timing::SERVER);
        opts.max_connections(1);
        let conn = sea_orm::Database::connect(opts).await.unwrap();

        Migrator::up(&conn, None).await.unwrap();
        Migrator::down(&conn, Some(17)).await.unwrap();
        let manager = SchemaManager::new(&conn);
        let old_indexes = [
            ("thread_work", "idx_thread_work_parent"),
            ("rooms", "idx_rooms_task_id"),
        ];
        let new_indexes = [
            ("message_traces", "idx_message_traces_message_summary"),
            ("log", "idx_log_text_at"),
            ("log", "idx_log_at"),
        ];
        assert_index_state(&manager, &old_indexes, &new_indexes).await;

        seed_index_hygiene_fixtures(&conn).await;
        let tables = [
            "rooms",
            "thread_work",
            "messages",
            "message_traces",
            "message_refs",
            "log",
        ];
        let mut counts_before = Vec::with_capacity(tables.len());
        for table in tables {
            counts_before.push((table, table_count(&conn, table).await));
        }

        Migrator::up(&conn, Some(1)).await.unwrap();
        assert_index_state(
            &manager,
            &[
                ("message_traces", "idx_message_traces_message_summary"),
                ("log", "idx_log_text_at"),
                ("log", "idx_log_at"),
                ("thread_work", "idx_thread_work_parent_thread"),
                ("rooms", "rooms_task"),
            ],
            &old_indexes,
        )
        .await;
        for (table, expected) in &counts_before {
            assert_eq!(table_count(&conn, table).await, *expected, "{table} rows");
        }
        assert_sqlite_healthy(&conn).await;
        assert_index_hygiene_query_plans(&conn).await;

        // Re-running up directly is idempotent.
        m20261231_000003_index_hygiene::Migration
            .up(&manager)
            .await
            .unwrap();
        for (table, expected) in &counts_before {
            assert_eq!(table_count(&conn, table).await, *expected, "{table} rows");
        }

        // Down reverses cleanly and preserves every row.
        Migrator::down(&conn, Some(1)).await.unwrap();
        assert_index_state(&manager, &old_indexes, &new_indexes).await;
        for (table, expected) in &counts_before {
            assert_eq!(table_count(&conn, table).await, *expected, "{table} rows");
        }
        assert_sqlite_healthy(&conn).await;

        // Up reapplies cleanly.
        Migrator::up(&conn, None).await.unwrap();
        assert_index_state(&manager, &new_indexes, &old_indexes).await;
    }

    #[tokio::test]
    async fn backfill_assistant_attribution_migration_is_idempotent_fk_safe_and_complete() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("backfill-attribution.db");
        let url = crate::DatabaseUrl::from_path(&db_path).unwrap();
        let mut opts = crate::connect_options(&url, true, crate::Timing::SERVER);
        opts.max_connections(1);
        let conn = sea_orm::Database::connect(opts).await.unwrap();

        Migrator::up(&conn, None).await.unwrap();
        Migrator::down(&conn, Some(16)).await.unwrap();

        for sql in [
            "INSERT INTO rooms (id, name, created_at, space_id, visibility, kind) VALUES \
                (20, 'Alpha DM', 10, 1, 'private', 'direct'), \
                (21, 'Beta Thread', 10, 1, 'private', 'bounded'), \
                (22, 'Solo Channel', 10, 1, 'public', 'ongoing'), \
                (23, 'Ambiguous Channel', 10, 1, 'public', 'ongoing'), \
                (24, 'Run Channel', 10, 1, 'public', 'ongoing')",
            "INSERT INTO configured_agents \
                (id, name, principal, dm_room_id, home_space, principal_kind, enabled, worker_shell, max_concurrent_threads, created_at, updated_at) \
             VALUES \
                ('alpha', 'Alpha', 'owner', 20, 1, 'internal_specialist', 1, 0, 4, 10, 10), \
                ('beta', 'Beta', 'owner', NULL, 1, 'internal_specialist', 1, 0, 4, 10, 10), \
                ('gamma', 'Gamma', 'owner', NULL, 1, 'internal_specialist', 1, 0, 4, 10, 10), \
                ('disabled-agent', 'Disabled', 'owner', NULL, 1, 'internal_specialist', 0, 0, 4, 10, 10)",
            "INSERT INTO thread_work (room_id, task_id, owner, assignee_kind, assignee_agent_id, status, updated) VALUES \
                (21, 200, 'assistant', 'agent', 'beta', 'working', 10)",
            "INSERT INTO scope_agents (scope_id, agent, mode, lane_policy, role, added_by, added_at) VALUES \
                (22, 'gamma', 'active', 'per_channel', 'member', 'owner', 10), \
                (22, 'disabled-agent', 'active', 'per_channel', 'member', 'owner', 10), \
                (23, 'alpha', 'active', 'per_channel', 'member', 'owner', 10), \
                (23, 'beta', 'mention', 'per_channel', 'member', 'owner', 10)",
            "INSERT INTO runs (id, thread_id, task, machine, thread, kind, runtime_kind, agent_id) VALUES \
                (50, 24, NULL, 'local', 'sess-1', 'thread', 'chat_turn', 'gamma')",
            "INSERT INTO messages (id, room_id, author, text, created_at, event_kind, author_agent_id, run_id) VALUES \
                (101, 24, 'assistant', 'from run', 10, NULL, NULL, 50), \
                (102, 20, 'assistant', 'from dm', 11, NULL, NULL, NULL), \
                (103, 21, 'assistant', 'from thread', 12, NULL, NULL, NULL), \
                (104, 21, 'assistant', 'ask row', 13, 'ask', NULL, NULL), \
                (105, 21, 'assistant', 'checkpoint row', 14, 'checkpoint', NULL, NULL), \
                (106, 22, 'assistant', 'solo scope', 15, NULL, NULL, NULL), \
                (107, 23, 'assistant', 'ambiguous scope', 16, NULL, NULL, NULL), \
                (108, 23, 'assistant', 'already attributed', 17, NULL, 'alpha', NULL), \
                (109, 20, 'user', 'human message', 18, NULL, NULL, NULL), \
                (110, 20, 'event', 'system event', 19, NULL, NULL, NULL)",
        ] {
            conn.execute_unprepared(sql).await.unwrap();
        }

        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert_sqlite_healthy(&conn).await;

        let author_of = |id: i64| {
            let conn = &conn;
            async move {
                conn.query_one_raw(sea_orm::Statement::from_sql_and_values(
                    conn.get_database_backend(),
                    "SELECT author_agent_id FROM messages WHERE id = ?",
                    vec![id.into()],
                ))
                .await
                .unwrap()
                .unwrap()
                .try_get_by_index::<Option<String>>(0)
                .unwrap()
            }
        };

        for (id, expected) in [
            (101, Some("gamma")),
            (102, Some("alpha")),
            (103, Some("beta")),
            (104, Some("beta")),
            (105, Some("beta")),
            (106, Some("gamma")),
            (107, Some("main")),
            (108, Some("alpha")),
            (109, None),
            (110, None),
        ] {
            assert_eq!(author_of(id).await.as_deref(), expected, "message {id}");
        }

        let remaining_null = table_count(
            &conn,
            "messages WHERE author = 'assistant' AND author_agent_id IS NULL",
        )
        .await;
        assert_eq!(remaining_null, 0);

        // Re-running up directly is idempotent.
        m20261231_000004_backfill_assistant_attribution::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(author_of(101).await.as_deref(), Some("gamma"));
        assert_eq!(author_of(107).await.as_deref(), Some("main"));
        assert_eq!(table_count(&conn, "messages").await, 10);
        assert_sqlite_healthy(&conn).await;

        // Down is a safe no-op that preserves repaired attribution.
        Migrator::down(&conn, Some(16)).await.unwrap();
        assert_eq!(author_of(103).await.as_deref(), Some("beta"));
        assert_eq!(author_of(107).await.as_deref(), Some("main"));
        assert_eq!(table_count(&conn, "messages").await, 10);
        assert_sqlite_healthy(&conn).await;

        Migrator::up(&conn, None).await.unwrap();
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn backfill_assistant_attribution_handles_non_main_and_empty_agents_safely() {
        // Non-'main' fallback and empty configured_agents remain FK-safe.
        let dir_alt = tempfile::tempdir().unwrap();
        let alt_url =
            crate::DatabaseUrl::from_path(&dir_alt.path().join("backfill-alt.db")).unwrap();
        let mut alt_opts = crate::connect_options(&alt_url, true, crate::Timing::SERVER);
        alt_opts.max_connections(1);
        let alt_conn = sea_orm::Database::connect(alt_opts).await.unwrap();
        Migrator::up(&alt_conn, None).await.unwrap();
        Migrator::down(&alt_conn, Some(16)).await.unwrap();
        for sql in [
            "DELETE FROM configured_agents WHERE id = 'main'",
            "INSERT INTO configured_agents \
                (id, name, principal, dm_room_id, home_space, principal_kind, enabled, worker_shell, max_concurrent_threads, created_at, updated_at) \
             VALUES \
                ('zeta', 'Zeta', 'owner', NULL, 1, 'internal_specialist', 1, 0, 4, 10, 10)",
            "INSERT INTO messages (id, room_id, author, text, created_at) VALUES (1, 1, 'assistant', 'needs fallback', 10)",
        ] {
            alt_conn.execute_unprepared(sql).await.unwrap();
        }
        Migrator::up(&alt_conn, None).await.unwrap();
        let alt_author = alt_conn
            .query_one_raw(sea_orm::Statement::from_string(
                alt_conn.get_database_backend(),
                "SELECT author_agent_id FROM messages WHERE id = 1",
            ))
            .await
            .unwrap()
            .unwrap()
            .try_get_by_index::<Option<String>>(0)
            .unwrap();
        assert_eq!(alt_author.as_deref(), Some("zeta"));
        assert_sqlite_healthy(&alt_conn).await;

        let dir_empty = tempfile::tempdir().unwrap();
        let empty_url =
            crate::DatabaseUrl::from_path(&dir_empty.path().join("backfill-empty.db")).unwrap();
        let mut empty_opts = crate::connect_options(&empty_url, true, crate::Timing::SERVER);
        empty_opts.max_connections(1);
        let empty_conn = sea_orm::Database::connect(empty_opts).await.unwrap();
        Migrator::up(&empty_conn, None).await.unwrap();
        Migrator::down(&empty_conn, Some(16)).await.unwrap();
        for sql in [
            "DELETE FROM configured_agents",
            "INSERT INTO messages (id, room_id, author, text, created_at) VALUES (1, 1, 'assistant', 'no agents', 10)",
        ] {
            empty_conn.execute_unprepared(sql).await.unwrap();
        }
        Migrator::up(&empty_conn, None).await.unwrap();
        assert_sqlite_healthy(&empty_conn).await;
    }

    #[tokio::test]
    async fn drop_obsolete_tables_migration_is_idempotent_fk_safe_and_reversible() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("drop-obsolete.db");
        let url = crate::DatabaseUrl::from_path(&db_path).unwrap();
        let mut opts = crate::connect_options(&url, true, crate::Timing::SERVER);
        opts.max_connections(1);
        let conn = sea_orm::Database::connect(opts).await.unwrap();

        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        // Simulate a database upgraded from before the obsolete tables were dropped,
        // including legacy plugin-managed tables and plugin_migrations rows.
        Migrator::down(&conn, Some(15)).await.unwrap();
        for sql in [
            "CREATE TABLE IF NOT EXISTS plugin_parties_presets (preset_id TEXT PRIMARY KEY NOT NULL)",
            "CREATE TABLE IF NOT EXISTS plugin_parties_activity (activity_id TEXT PRIMARY KEY NOT NULL)",
            "INSERT INTO plugin_migrations (plugin_id, version, checksum, applied_at) VALUES ('parties', 1, 'abc', 1)",
            "INSERT INTO plugin_migrations (plugin_id, version, checksum, applied_at) VALUES ('health', 1, 'def', 1)",
        ] {
            conn.execute_unprepared(sql).await.unwrap();
        }
        assert_sqlite_healthy(&conn).await;
        for table in [
            "prefs",
            "parties",
            "party_messages",
            "plugin_parties_activity",
            "plugin_parties_presets",
        ] {
            assert!(
                manager.has_table(table).await.unwrap(),
                "expected {table} before up"
            );
        }

        Migrator::up(&conn, None).await.unwrap();
        assert_sqlite_healthy(&conn).await;
        for table in [
            "prefs",
            "parties",
            "party_messages",
            "plugin_parties_activity",
            "plugin_parties_presets",
        ] {
            assert!(
                !manager.has_table(table).await.unwrap(),
                "expected {table} dropped"
            );
        }
        for kept in ["paired_runners", "runner_codes", "latest_builds"] {
            assert!(
                manager.has_table(kept).await.unwrap(),
                "expected {kept} kept"
            );
        }
        assert_eq!(
            table_count(&conn, "plugin_migrations WHERE plugin_id = 'parties'").await,
            0
        );
        assert_eq!(
            table_count(&conn, "plugin_migrations WHERE plugin_id = 'health'").await,
            1
        );

        // Re-running up directly is idempotent.
        m20261231_000006_drop_obsolete_tables::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_sqlite_healthy(&conn).await;

        // Down recreates SeaORM-managed tables cleanly and keeps foreign keys healthy.
        Migrator::down(&conn, Some(15)).await.unwrap();
        for table in ["prefs", "parties", "party_messages"] {
            assert!(
                manager.has_table(table).await.unwrap(),
                "expected {table} after down"
            );
        }
        assert!(
            manager
                .has_index("party_messages", "party_messages_party")
                .await
                .unwrap()
        );
        assert_sqlite_healthy(&conn).await;

        // Full up reapplies cleanly.
        Migrator::up(&conn, None).await.unwrap();
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn room_space_consistency_aligns_dm_and_bounded_children_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space_consistency.db");
        let opts = sea_orm::ConnectOptions::new(format!("sqlite://{}?mode=rwc", path.display()));
        let conn = sea_orm::Database::connect(opts).await.unwrap();

        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        conn.execute_unprepared("PRAGMA foreign_keys = ON")
            .await
            .unwrap();
        for sql in [
            "INSERT INTO spaces (id, name, kind, created_at) VALUES (2, 'Work', 'shared', 1)",
            "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind) \
             VALUES (10, 'Ops', 1, 1, 2, 'public', 'ongoing')",
            "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind) \
             VALUES (11, 'Ops DM', 1, NULL, 1, 'private', 'direct')",
            "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind) \
             VALUES (12, 'Ops Thread', 1, 10, 1, 'public', 'bounded')",
            "INSERT INTO configured_agents \
             (id, name, principal, dm_room_id, home_space, principal_kind, enabled, worker_shell, max_concurrent_threads, created_at, updated_at) \
             VALUES ('ops-lead', 'Ops Lead', 'ops-lead', 11, 2, 'internal_specialist', 1, 0, 2, 1, 1)",
        ] {
            conn.execute_unprepared(sql).await.unwrap();
        }
        let rooms_before = table_count(&conn, "rooms").await;

        // Re-running migration aligns DM room and bounded child while leaving ongoing channels alone.
        m20261231_000007_room_space_consistency::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(table_count(&conn, "rooms").await, rooms_before);
        for (room_id, expected_space) in [(10, 2_i64), (11, 2_i64), (12, 2_i64)] {
            let row = conn
                .query_one_raw(sea_orm::Statement::from_sql_and_values(
                    sea_orm::DatabaseBackend::Sqlite,
                    "SELECT space_id FROM rooms WHERE id = ?",
                    [room_id.into()],
                ))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                row.try_get::<i64>("", "space_id").unwrap(),
                expected_space,
                "room {room_id}"
            );
        }

        // Idempotent on second run and down() preserves repaired state cleanly.
        m20261231_000007_room_space_consistency::Migration
            .up(&manager)
            .await
            .unwrap();
        Migrator::down(&conn, Some(14)).await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        assert_eq!(table_count(&conn, "rooms").await, rooms_before);
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn group_and_agent_info_migration_is_idempotent_with_foreign_keys_on() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        for (tbl, col) in [
            ("rooms", "group_brief"),
            ("rooms", "group_brief_version"),
            ("rooms", "group_brief_updated_by"),
            ("rooms", "lead_agent_id"),
            ("scope_agents", "share_past_messages"),
            ("scope_agents", "history_cutoff_message_id"),
            ("configured_agents", "role"),
            ("configured_agents", "notification_mode"),
            ("execution_token_leases", "is_guest"),
            ("messages", "author_is_guest"),
        ] {
            assert!(manager.has_column(tbl, col).await.unwrap(), "{tbl}.{col}");
        }

        // Seed member, thread_guest, opted-in channel_guest (share_past_messages = 1), and a
        // FK-referencing message row.
        conn.execute_unprepared(
            "INSERT INTO scope_agents (scope_id, agent, mode, lane_policy, role, added_at, share_past_messages) \
             VALUES (1, 'host-member', 'active', 'per_channel', 'member', 1, 1), \
                    (1, 'guest-thread', 'mention', 'per_channel', 'thread_guest', 1, 0), \
                    (1, 'guest-opted-in', 'mention', 'per_channel', 'channel_guest', 1, 1); \
             INSERT INTO messages (room_id, author, text, created_at) VALUES (1, 'user', 'keep me', 1);",
        )
        .await
        .unwrap();

        // Re-running up() MUST NOT reset host-approved share_past_messages = 1 back to 0.
        m20261231_000008_group_and_agent_info::Migration
            .up(&manager)
            .await
            .unwrap();
        let row = conn
            .query_one_raw(sea_orm::Statement::from_string(
                sea_orm::DatabaseBackend::Sqlite,
                "SELECT share_past_messages FROM scope_agents WHERE scope_id = 1 AND agent = 'guest-opted-in'"
                    .to_owned(),
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.try_get::<i32>("", "share_past_messages").unwrap(), 1);

        // Down then up with PRAGMA foreign_keys = ON leaves rows intact and schema healthy.
        let msgs_before = table_count(&conn, "messages").await;
        let members_before = table_count(&conn, "scope_agents").await;
        let checked_cols = [
            ("rooms", "group_brief"),
            ("rooms", "group_brief_version"),
            ("execution_token_leases", "is_guest"),
            ("messages", "author_is_guest"),
        ];
        Migrator::down(&conn, Some(13)).await.unwrap();
        for (tbl, col) in checked_cols {
            assert!(!manager.has_column(tbl, col).await.unwrap(), "{tbl}.{col}");
        }
        assert_eq!(table_count(&conn, "messages").await, msgs_before);
        assert_eq!(table_count(&conn, "scope_agents").await, members_before);
        let mapped_role = conn
            .query_one_raw(sea_orm::Statement::from_string(
                sea_orm::DatabaseBackend::Sqlite,
                "SELECT role FROM scope_agents WHERE scope_id = 1 AND agent = 'guest-opted-in'"
                    .to_owned(),
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            mapped_role.try_get::<String>("", "role").unwrap(),
            "thread_guest"
        );

        Migrator::up(&conn, None).await.unwrap();
        for (tbl, col) in checked_cols {
            assert!(manager.has_column(tbl, col).await.unwrap(), "{tbl}.{col}");
        }
        assert_eq!(table_count(&conn, "messages").await, msgs_before);
        assert_eq!(table_count(&conn, "scope_agents").await, members_before);
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn sync_changes_migration_is_idempotent_with_foreign_keys_on() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(manager.has_table("sync_changes").await.unwrap());
        assert!(manager.has_table("sync_metadata").await.unwrap());
        assert!(manager.has_column("messages", "client_id").await.unwrap());
        for index in [
            "idx_sync_changes_room_seq",
            "idx_sync_changes_space_seq",
            "idx_sync_changes_entity_seq",
            "idx_sync_changes_created_at",
        ] {
            assert!(
                manager.has_index("sync_changes", index).await.unwrap(),
                "missing index {index}"
            );
        }
        assert!(
            manager
                .has_index("messages", "idx_messages_room_client_id")
                .await
                .unwrap()
        );
        // Re-running up directly is idempotent and preserves metadata rows.
        conn.execute_unprepared(
            "UPDATE sync_metadata SET min_retained_seq = 7, updated_at = 99 WHERE id = 1;",
        )
        .await
        .unwrap();
        m20261231_000010_sync_changes::Migration
            .up(&manager)
            .await
            .unwrap();
        let floor = conn
            .query_one_raw(sea_orm::Statement::from_string(
                sea_orm::DbBackend::Sqlite,
                "SELECT min_retained_seq FROM sync_metadata WHERE id = 1".to_owned(),
            ))
            .await
            .unwrap()
            .unwrap()
            .try_get::<i64>("", "min_retained_seq")
            .unwrap();
        assert_eq!(floor, 7);

        let room_plan = explain_query_plan(
            &conn,
            "SELECT seq FROM sync_changes WHERE room_id = 1 AND seq > 0 ORDER BY seq ASC",
        )
        .await;
        assert!(
            room_plan.contains("idx_sync_changes_room_seq"),
            "unexpected plan: {room_plan}"
        );
        let dedup_plan = explain_query_plan(
            &conn,
            "SELECT id FROM messages WHERE room_id = 1 AND client_id = 'abc'",
        )
        .await;
        assert!(
            dedup_plan.contains("idx_messages_room_client_id"),
            "unexpected plan: {dedup_plan}"
        );

        // Down and re-up cleanly with foreign keys enabled.
        Migrator::down(&conn, Some(12)).await.unwrap();
        assert!(!manager.has_table("sync_changes").await.unwrap());
        assert!(!manager.has_table("sync_metadata").await.unwrap());
        assert!(!manager.has_column("messages", "client_id").await.unwrap());
        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_table("sync_changes").await.unwrap());
        assert!(manager.has_column("messages", "client_id").await.unwrap());
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn vecs_scope_columns_migration_is_idempotent_and_reversible() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        VecsMigrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(manager.has_column("vecs", "space_id").await.unwrap());
        assert!(manager.has_column("vecs", "room_id").await.unwrap());
        m20261231_000009_vecs_scope_columns::Migration
            .up(&manager)
            .await
            .unwrap();
        VecsMigrator::down(&conn, Some(2)).await.unwrap();
        assert!(!manager.has_column("vecs", "space_id").await.unwrap());
        assert!(!manager.has_column("vecs", "room_id").await.unwrap());
        VecsMigrator::up(&conn, None).await.unwrap();
        assert!(manager.has_column("vecs", "space_id").await.unwrap());
        assert!(manager.has_column("vecs", "room_id").await.unwrap());
    }

    #[tokio::test]
    async fn file_image_metadata_migration_is_idempotent_and_reversible() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        for col in ["width", "height", "thumbhash"] {
            assert!(manager.has_column("files", col).await.unwrap(), "{col}");
        }
        m20261231_000011_file_image_metadata::Migration
            .up(&manager)
            .await
            .unwrap();
        Migrator::down(&conn, Some(11)).await.unwrap();
        for col in ["width", "height", "thumbhash"] {
            assert!(!manager.has_column("files", col).await.unwrap(), "{col}");
        }
        Migrator::up(&conn, None).await.unwrap();
        for col in ["width", "height", "thumbhash"] {
            assert!(manager.has_column("files", col).await.unwrap(), "{col}");
        }
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn backfill_seen_through_migration_is_idempotent_and_safe() {
        let mut opts = sea_orm::ConnectOptions::new("sqlite::memory:");
        opts.max_connections(1);
        let conn = sea_orm::Database::connect(opts).await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        Migrator::down(&conn, Some(10)).await.unwrap();

        for sql in [
            "INSERT INTO rooms (id, name, created_at, seen_through, seen_at, space_id, visibility, kind) VALUES \
             (10, 'RoomA', 100, NULL, NULL, 1, 'private', 'ongoing'), \
             (11, 'RoomB', 100, 10, 500, 1, 'private', 'ongoing'), \
             (12, 'RoomC', 100, 30, 900, 1, 'private', 'ongoing'), \
             (13, 'RoomD', 100, NULL, NULL, 1, 'private', 'ongoing')",
            "INSERT INTO messages (id, room_id, author, text, created_at) VALUES \
             (10, 10, 'assistant', 'a1', 1000), \
             (11, 10, 'assistant', 'a2', 1100), \
             (12, 10, 'user', 'u1', 1200), \
             (13, 10, 'assistant', 'a3', 1300), \
             (20, 11, 'user', 'u2', 2000), \
             (25, 12, 'user', 'u3', 2500), \
             (40, 13, 'assistant', 'a4', 4000)",
        ] {
            conn.execute_unprepared(sql).await.unwrap();
        }

        let read_cursor = |room_id: i64| {
            let conn = conn.clone();
            async move {
                let row = conn
                    .query_one_raw(sea_orm::Statement::from_sql_and_values(
                        sea_orm::DbBackend::Sqlite,
                        "SELECT seen_through, seen_at FROM rooms WHERE id = ?",
                        [room_id.into()],
                    ))
                    .await
                    .unwrap()
                    .unwrap();
                (
                    row.try_get::<Option<i64>>("", "seen_through").unwrap(),
                    row.try_get::<Option<i64>>("", "seen_at").unwrap(),
                )
            }
        };

        Migrator::up(&conn, None).await.unwrap();
        assert_eq!(read_cursor(10).await, (Some(12), Some(1200)));
        assert_eq!(read_cursor(11).await, (Some(20), Some(500)));
        assert_eq!(read_cursor(12).await, (Some(30), Some(900)));
        assert_eq!(read_cursor(13).await, (None, None));
        assert_eq!(
            crate::messages::count_unread(
                &conn,
                opensecond_core::RoomId::new(10),
                Some(opensecond_core::MessageId::new(12)),
            )
            .await
            .unwrap(),
            1
        );

        // Re-running up directly is idempotent.
        let manager = SchemaManager::new(&conn);
        m20261231_000012_backfill_seen_through::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(read_cursor(10).await, (Some(12), Some(1200)));
        assert_eq!(read_cursor(11).await, (Some(20), Some(500)));
        assert_eq!(read_cursor(12).await, (Some(30), Some(900)));
        assert_eq!(read_cursor(13).await, (None, None));

        // Down is a safe no-op that preserves repaired cursors, and re-up succeeds cleanly.
        Migrator::down(&conn, Some(10)).await.unwrap();
        assert_eq!(read_cursor(10).await, (Some(12), Some(1200)));
        assert_eq!(read_cursor(11).await, (Some(20), Some(500)));
        Migrator::up(&conn, None).await.unwrap();
        assert_eq!(read_cursor(10).await, (Some(12), Some(1200)));
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn agent_brain_preferred_accounts_migration_is_idempotent_and_reversible() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(
            manager
                .has_column("agent_brains", "preferred_accounts_json")
                .await
                .unwrap()
        );
        m20261231_000013_agent_brain_preferred_accounts::Migration
            .up(&manager)
            .await
            .unwrap();
        Migrator::down(&conn, Some(9)).await.unwrap();
        assert!(
            !manager
                .has_column("agent_brains", "preferred_accounts_json")
                .await
                .unwrap()
        );
        Migrator::up(&conn, None).await.unwrap();
        assert!(
            manager
                .has_column("agent_brains", "preferred_accounts_json")
                .await
                .unwrap()
        );
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies zero-loss backfill, idempotency, partial unique lead index, rollback, and re-up together"
    )]
    async fn work_item_lifecycle_migration_is_idempotent_zero_loss_and_reversible() {
        let mut opts = sea_orm::ConnectOptions::new("sqlite::memory:");
        opts.max_connections(1);
        let conn = sea_orm::Database::connect(opts).await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        Migrator::down(&conn, Some(8)).await.unwrap();

        let manager = SchemaManager::new(&conn);
        for col in [
            "work_status",
            "first_done_at",
            "child_required",
            "work_kind",
            "closure_kind",
        ] {
            assert!(!manager.has_column("thread_work", col).await.unwrap());
        }

        // Seed pre-migration rows covering all 5 legacy statuses, all 5 work_kind categories,
        // and room_links (depends_on, relates_to, informs).
        for sql in [
            "INSERT INTO configured_agents (id, name, principal, created_at, updated_at) VALUES \
             ('builder', 'Builder', 'owner', 100, 100)",
            "INSERT INTO rooms (id, name, created_at, space_id, visibility, kind) VALUES \
             (50, 'issues', 100, 1, 'public', 'ongoing')",
            "INSERT INTO rooms (id, name, created_at, parent, task, space_id, visibility, kind) VALUES \
             (60, 'Agent issue todo', 101, 1, 600, 1, 'private', 'bounded'), \
             (61, 'Issues channel human item', 102, 50, 601, 1, 'private', 'bounded'), \
             (62, 'Personal todo waiting', 103, 1, 602, 1, 'private', 'bounded'), \
             (63, 'Done with timestamp', 104, 1, 603, 1, 'private', 'bounded'), \
             (64, 'Done missing timestamp', 105, 1, 604, 1, 'private', 'bounded'), \
             (65, 'Canceled item', 106, 1, 605, 1, 'private', 'bounded'), \
             (66, 'Subtask working', 107, 60, 606, 1, 'private', 'bounded'), \
             (67, 'Finding item', 108, 60, 607, 1, 'private', 'bounded'), \
             (68, 'Session task item', 109, 1, 608, 1, 'private', 'bounded')",
            "INSERT INTO thread_work \
             (room_id, task_id, owner, assignee_kind, assignee_agent_id, status, updated, done_at, parent_thread_id, origin_room, kind, made_for_session) VALUES \
             (60, 600, 'assistant', 'agent', 'builder', 'todo',     200, NULL, NULL, NULL, NULL,      NULL), \
             (61, 601, 'owner',     'human', NULL,      'todo',     201, NULL, NULL, 50,   NULL,      NULL), \
             (62, 602, 'owner',     'human', NULL,      'waiting',  202, NULL, NULL, NULL, NULL,      NULL), \
             (63, 603, 'assistant', 'agent', 'builder', 'done',     203, 190,  NULL, NULL, NULL,      NULL), \
             (64, 604, 'owner',     'human', NULL,      'done',     204, NULL, NULL, NULL, NULL,      NULL), \
             (65, 605, 'owner',     'human', NULL,      'canceled', 205, NULL, NULL, NULL, NULL,      NULL), \
             (66, 606, 'assistant', 'agent', 'builder', 'working',  206, NULL, 60,   NULL, NULL,      NULL), \
             (67, 607, 'assistant', 'agent', 'builder', 'todo',     207, NULL, 60,   NULL, 'finding', NULL), \
             (68, 608, 'owner',     'human', NULL,      'working',  208, NULL, NULL, NULL, NULL,      'sess-1')",
            "INSERT INTO room_links (from_room_id, to_room_id, kind, note, created_at, created_by) VALUES \
             (66, 60, 'depends_on', 'handoff', 300, 'assistant'), \
             (61, 60, 'relates_to', NULL,      301, 'owner'), \
             (62, 60, 'informs',    'ignored', 302, 'owner')",
        ] {
            conn.execute_unprepared(sql).await.unwrap();
        }

        let rooms_before = table_count(&conn, "rooms").await;
        let tw_before = table_count(&conn, "thread_work").await;

        Migrator::up(&conn, None).await.unwrap();
        assert_sqlite_healthy(&conn).await;
        assert_eq!(table_count(&conn, "rooms").await, rooms_before);
        assert_eq!(table_count(&conn, "thread_work").await, tw_before);

        for table in [
            "work_item_assignments",
            "work_item_evidence",
            "work_item_checks",
            "work_item_relations",
            "work_item_events",
        ] {
            assert!(manager.has_table(table).await.unwrap(), "{table}");
        }
        assert!(
            manager
                .has_index("thread_work", "idx_tw_board_lookup")
                .await
                .unwrap()
        );

        let read_tw = |room_id: i64| {
            let conn = conn.clone();
            async move {
                let row = conn
                    .query_one_raw(sea_orm::Statement::from_sql_and_values(
                        sea_orm::DbBackend::Sqlite,
                        "SELECT work_status, work_kind, first_done_at, closure_kind, child_required \
                         FROM thread_work WHERE room_id = ?",
                        [room_id.into()],
                    ))
                    .await
                    .unwrap()
                    .unwrap();
                (
                    row.try_get::<Option<String>>("", "work_status").unwrap(),
                    row.try_get::<String>("", "work_kind").unwrap(),
                    row.try_get::<Option<i64>>("", "first_done_at").unwrap(),
                    row.try_get::<Option<String>>("", "closure_kind").unwrap(),
                    row.try_get::<i64>("", "child_required").unwrap(),
                )
            }
        };

        assert_eq!(
            read_tw(60).await,
            (Some("todo".into()), "issue".into(), None, None, 1)
        );
        assert_eq!(
            read_tw(61).await,
            (Some("todo".into()), "issue".into(), None, None, 1)
        );
        assert_eq!(
            read_tw(62).await,
            (
                Some("working".into()),
                "personal_todo".into(),
                None,
                None,
                1
            )
        );
        assert_eq!(
            read_tw(63).await,
            (
                Some("done".into()),
                "issue".into(),
                Some(190),
                Some("manual".into()),
                1
            )
        );
        assert_eq!(
            read_tw(64).await,
            (
                Some("done".into()),
                "personal_todo".into(),
                Some(204),
                Some("manual".into()),
                1
            )
        );
        assert_eq!(
            read_tw(65).await,
            (
                Some("canceled".into()),
                "personal_todo".into(),
                None,
                None,
                1
            )
        );
        assert_eq!(
            read_tw(66).await,
            (Some("working".into()), "subtask".into(), None, None, 1)
        );
        assert_eq!(
            read_tw(67).await,
            (Some("todo".into()), "finding".into(), None, None, 1)
        );
        assert_eq!(
            read_tw(68).await,
            (Some("working".into()), "session_task".into(), None, None, 1)
        );

        assert_eq!(table_count(&conn, "work_item_assignments").await, 9);
        assert_eq!(table_count(&conn, "work_item_relations").await, 2);
        // 9 created events + 2 done events (rooms 63 and 64).
        assert_eq!(table_count(&conn, "work_item_events").await, 11);

        // Partial unique index enforces <= 1 lead per thread while allowing helper roles.
        assert!(
            conn.execute_unprepared(
                "INSERT INTO work_item_assignments (thread_id, principal_kind, agent_id, role, assigned_at_ms) \
                 VALUES (60, 'human', NULL, 'lead', 400)"
            )
            .await
            .is_err()
        );
        conn.execute_unprepared(
            "INSERT INTO work_item_assignments (thread_id, principal_kind, agent_id, role, assigned_at_ms) \
             VALUES (60, 'human', NULL, 'reviewer', 400)",
        )
        .await
        .unwrap();

        // Re-running up() directly is idempotent and preserves customized work_kind.
        conn.execute_unprepared("UPDATE thread_work SET work_kind = 'issue' WHERE room_id = 62")
            .await
            .unwrap();
        m20261231_000014_work_item_lifecycle::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(read_tw(62).await.1, "issue");
        assert_eq!(table_count(&conn, "work_item_assignments").await, 10);
        assert_eq!(table_count(&conn, "work_item_relations").await, 2);
        assert_eq!(table_count(&conn, "work_item_events").await, 11);

        // Down drops new tables, index, and columns cleanly with zero loss to pre-existing rows.
        Migrator::down(&conn, Some(8)).await.unwrap();
        assert_sqlite_healthy(&conn).await;
        for table in [
            "work_item_assignments",
            "work_item_evidence",
            "work_item_checks",
            "work_item_relations",
            "work_item_events",
        ] {
            assert!(!manager.has_table(table).await.unwrap(), "{table}");
        }
        assert!(
            !manager
                .has_index("thread_work", "idx_tw_board_lookup")
                .await
                .unwrap()
        );
        for col in [
            "work_status",
            "first_done_at",
            "child_required",
            "work_kind",
            "closure_kind",
        ] {
            assert!(
                !manager.has_column("thread_work", col).await.unwrap(),
                "{col}"
            );
        }
        assert_eq!(table_count(&conn, "rooms").await, rooms_before);
        assert_eq!(table_count(&conn, "thread_work").await, tw_before);

        // Re-up reapplies cleanly.
        Migrator::up(&conn, None).await.unwrap();
        assert_sqlite_healthy(&conn).await;
        assert_eq!(read_tw(63).await.2, Some(190));
    }

    #[tokio::test]
    async fn release_build_provenance_migration_is_idempotent_fk_safe_and_reversible() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        assert_sqlite_healthy(&conn).await;
        let manager = SchemaManager::new(&conn);
        assert!(manager.has_table("release_builds").await.unwrap());
        assert!(manager.has_table("release_build_commits").await.unwrap());
        assert!(
            manager
                .has_index("release_builds", "idx_rb_repo_commit")
                .await
                .unwrap()
        );
        assert!(
            manager
                .has_index("release_builds", "idx_rb_repo_published")
                .await
                .unwrap()
        );
        assert!(
            manager
                .has_index("release_build_commits", "idx_rbc_commit_sha")
                .await
                .unwrap()
        );

        // CHECK constraint rejects unknown platforms.
        assert!(
            conn.execute_unprepared(
                "INSERT INTO release_builds (platform, repo, build_number, commit_sha, published_at_ms, source) \
                 VALUES ('windows', 'acme/app', '100', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1000, 'ci')"
            )
            .await
            .is_err()
        );

        // Valid insert + commit join row + UNIQUE enforcement.
        conn.execute_unprepared(
            "INSERT INTO release_builds (platform, repo, build_number, commit_sha, published_at_ms, source) \
             VALUES ('mac', 'acme/app', '10034', 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', 1000, 'ci_release')"
        )
        .await
        .unwrap();
        assert!(
            conn.execute_unprepared(
                "INSERT INTO release_builds (platform, repo, build_number, commit_sha, published_at_ms, source) \
                 VALUES ('mac', 'acme/app', '10034', 'cccccccccccccccccccccccccccccccccccccccc', 2000, 'ci_release')"
            )
            .await
            .is_err()
        );
        conn.execute_unprepared(
            "INSERT INTO release_build_commits (build_id, commit_sha) \
             SELECT id, 'dddddddddddddddddddddddddddddddddddddddd' FROM release_builds WHERE build_number = '10034'"
        )
        .await
        .unwrap();

        // Re-running up() directly is idempotent and preserves existing rows.
        m20261231_000015_release_build_provenance::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(table_count(&conn, "release_builds").await, 1);
        assert_eq!(table_count(&conn, "release_build_commits").await, 1);

        // ON DELETE CASCADE clears release_build_commits when parent build is removed.
        conn.execute_unprepared("DELETE FROM release_builds WHERE build_number = '10034'")
            .await
            .unwrap();
        assert_eq!(table_count(&conn, "release_build_commits").await, 0);
        assert_sqlite_healthy(&conn).await;

        // FK-safe down drops both tables and indexes cleanly without disturbing prior tables.
        let rooms_before = table_count(&conn, "rooms").await;
        Migrator::down(&conn, Some(7)).await.unwrap();
        assert!(!manager.has_table("release_build_commits").await.unwrap());
        assert!(!manager.has_table("release_builds").await.unwrap());
        assert_eq!(table_count(&conn, "rooms").await, rooms_before);
        assert_sqlite_healthy(&conn).await;

        // Re-up reapplies cleanly.
        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_table("release_builds").await.unwrap());
        assert!(manager.has_table("release_build_commits").await.unwrap());
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn generic_plugin_sockets_migration_is_idempotent_and_reversible() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(manager.has_table("search_docs").await.unwrap());
        assert!(manager.has_table("search_docs_fts").await.unwrap());
        assert!(manager.has_table("room_badges").await.unwrap());

        conn.execute_unprepared(
            "INSERT INTO search_docs (plugin_id, doc_id, space_id, room_id, kind, title, body, updated_at)              VALUES ('notes', 'd1', 1, 1, 'note', 'Alpha', 'Microkernel search', '2026-12-30T00:00:00.000Z')"
        )
        .await
        .unwrap();
        conn.execute_unprepared(
            "INSERT INTO room_badges (plugin_id, room_id, kind, label, count, tone, updated_at)              VALUES ('tasks', 1, 'open', '2 open', 2, 'info', '2026-12-30T00:00:00.000Z')"
        )
        .await
        .unwrap();

        // Re-running up() directly is idempotent and preserves existing rows.
        m20261231_000016_generic_plugin_sockets::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(table_count(&conn, "search_docs").await, 1);
        assert_eq!(table_count(&conn, "room_badges").await, 1);

        // Down drops triggers, virtual table, indexes, and tables cleanly.
        Migrator::down(&conn, Some(6)).await.unwrap();
        assert!(!manager.has_table("search_docs_fts").await.unwrap());
        assert!(!manager.has_table("search_docs").await.unwrap());
        assert!(!manager.has_table("room_badges").await.unwrap());
        assert_sqlite_healthy(&conn).await;

        // Re-up reapplies cleanly.
        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_table("search_docs").await.unwrap());
        assert!(manager.has_table("search_docs_fts").await.unwrap());
        assert!(manager.has_table("room_badges").await.unwrap());
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn drop_configured_agents_project_fk_migration_is_idempotent_and_reversible() {
        async fn fk_tables(conn: &sea_orm::DatabaseConnection) -> Vec<String> {
            conn.query_all_raw(sea_orm::Statement::from_string(
                conn.get_database_backend(),
                "PRAGMA foreign_key_list(configured_agents)".to_owned(),
            ))
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.try_get_by_index::<String>(2).unwrap())
            .collect()
        }

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);

        assert!(
            !fk_tables(&conn)
                .await
                .iter()
                .any(|t| t.eq_ignore_ascii_case("projects"))
        );

        // Seed a project and agent referencing it; verify idempotent re-up preserves rows.
        conn.execute_unprepared(
            "INSERT INTO projects (id, name, created, updated) VALUES (7, 'Launch', 10, 20)",
        )
        .await
        .unwrap();
        conn.execute_unprepared(
            "INSERT INTO configured_agents (id, name, principal, project_id, created_at, updated_at) \
             VALUES ('helper', 'Helper', 'Example Ltd', 7, 10, 20)",
        )
        .await
        .unwrap();
        m20261231_000017_drop_configured_agents_project_fk::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(table_count(&conn, "configured_agents").await, 2);
        assert_sqlite_healthy(&conn).await;

        // Down restores the projects FK losslessly.
        Migrator::down(&conn, Some(5)).await.unwrap();
        assert!(
            fk_tables(&conn)
                .await
                .iter()
                .any(|t| t.eq_ignore_ascii_case("projects"))
        );
        assert_eq!(table_count(&conn, "configured_agents").await, 2);
        assert_sqlite_healthy(&conn).await;

        // Re-up drops the projects FK again losslessly.
        Migrator::up(&conn, None).await.unwrap();
        assert!(
            !fk_tables(&conn)
                .await
                .iter()
                .any(|t| t.eq_ignore_ascii_case("projects"))
        );
        assert_eq!(table_count(&conn, "configured_agents").await, 2);
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn room_compute_overrides_migration_is_idempotent_and_reversible() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(manager.has_table("room_compute_overrides").await.unwrap());

        conn.execute_unprepared(
            r#"INSERT INTO room_compute_overrides (room_id, device, instance_id, driver, model, options_json, mode, updated_at) VALUES (1, 'server', 'claude-main', 'claude', 'claude-opus-4-6', '{"reasoning":"high"}', 'auto', 1000)"#,
        )
        .await
        .unwrap();

        // Re-running up() directly is idempotent and preserves existing rows.
        m20261231_000018_room_compute_overrides::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(table_count(&conn, "room_compute_overrides").await, 1);
        assert_sqlite_healthy(&conn).await;

        // Down drops table cleanly.
        Migrator::down(&conn, Some(4)).await.unwrap();
        assert!(!manager.has_table("room_compute_overrides").await.unwrap());
        assert_sqlite_healthy(&conn).await;

        // Re-up reapplies cleanly.
        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_table("room_compute_overrides").await.unwrap());
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn mentions_hatching_and_attributions_migration_is_idempotent_and_reversible() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        for (table, col) in [
            ("configured_agents", "avatar"),
            ("configured_agents", "accent"),
            ("rooms", "active_speaker_agent_id"),
            ("rooms", "handover_pending"),
            ("rooms", "handover_note"),
            ("messages", "recalled_from_json"),
        ] {
            assert!(
                manager.has_column(table, col).await.unwrap(),
                "{table}.{col}"
            );
        }

        conn.execute_unprepared(
            "UPDATE configured_agents SET avatar = 'spark', accent = '#6366f1' WHERE id = 'main'",
        )
        .await
        .unwrap();
        conn.execute_unprepared(
            "UPDATE rooms SET active_speaker_agent_id = 'main', handover_pending = 1, handover_note = 'Continue on laptop' WHERE id = 1",
        )
        .await
        .unwrap();

        // Re-running up() directly is idempotent and preserves existing values.
        m20261231_000019_mentions_hatching_and_attributions::Migration
            .up(&manager)
            .await
            .unwrap();
        let agent =
            <crate::entity::configured_agent::Entity as sea_orm::EntityTrait>::find_by_id("main")
                .one(&conn)
                .await
                .unwrap()
                .unwrap();
        assert_eq!(agent.avatar.as_deref(), Some("spark"));
        assert_eq!(agent.accent.as_deref(), Some("#6366f1"));
        let rooms = crate::RoomStore::new(conn.clone(), conn.clone());
        assert_eq!(
            rooms
                .active_speaker(opensecond_core::RoomId::MAIN)
                .await
                .unwrap()
                .as_deref(),
            Some("main")
        );
        let (handover_pending, handover_note) =
            rooms.handover(opensecond_core::RoomId::MAIN).await.unwrap();
        assert!(handover_pending);
        assert_eq!(handover_note.as_deref(), Some("Continue on laptop"));
        assert_sqlite_healthy(&conn).await;

        // Down drops all six columns cleanly.
        Migrator::down(&conn, Some(3)).await.unwrap();
        for (table, col) in [
            ("configured_agents", "avatar"),
            ("configured_agents", "accent"),
            ("rooms", "active_speaker_agent_id"),
            ("rooms", "handover_pending"),
            ("rooms", "handover_note"),
            ("messages", "recalled_from_json"),
        ] {
            assert!(
                !manager.has_column(table, col).await.unwrap(),
                "{table}.{col}"
            );
        }
        assert_sqlite_healthy(&conn).await;

        // Re-up reapplies cleanly.
        Migrator::up(&conn, None).await.unwrap();
        for (table, col) in [
            ("configured_agents", "avatar"),
            ("configured_agents", "accent"),
            ("rooms", "active_speaker_agent_id"),
            ("rooms", "handover_pending"),
            ("rooms", "handover_note"),
            ("messages", "recalled_from_json"),
        ] {
            assert!(
                manager.has_column(table, col).await.unwrap(),
                "{table}.{col}"
            );
        }
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn scheduled_messages_migration_is_idempotent_and_reversible() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(manager.has_table("scheduled_messages").await.unwrap());
        assert!(
            manager
                .has_index("scheduled_messages", "idx_scheduled_messages_due")
                .await
                .unwrap()
        );
        assert!(
            manager
                .has_index("scheduled_messages", "idx_scheduled_messages_room")
                .await
                .unwrap()
        );

        conn.execute_unprepared(
            "INSERT INTO scheduled_messages (room_id, text, deliver_at, created_at, updated_at) \
             VALUES (1, 'later', 2000, 1000, 1000)",
        )
        .await
        .unwrap();

        // Re-running up() directly is idempotent and preserves existing rows.
        m20261231_000020_scheduled_messages::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(table_count(&conn, "scheduled_messages").await, 1);
        assert_sqlite_healthy(&conn).await;

        // Down drops indexes and table cleanly.
        Migrator::down(&conn, Some(2)).await.unwrap();
        assert!(!manager.has_table("scheduled_messages").await.unwrap());
        assert!(
            !manager
                .has_index("scheduled_messages", "idx_scheduled_messages_due")
                .await
                .unwrap()
        );
        assert!(
            !manager
                .has_index("scheduled_messages", "idx_scheduled_messages_room")
                .await
                .unwrap()
        );
        assert_sqlite_healthy(&conn).await;

        // Re-up reapplies cleanly.
        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_table("scheduled_messages").await.unwrap());
        assert!(
            manager
                .has_index("scheduled_messages", "idx_scheduled_messages_due")
                .await
                .unwrap()
        );
        assert!(
            manager
                .has_index("scheduled_messages", "idx_scheduled_messages_room")
                .await
                .unwrap()
        );
        assert_sqlite_healthy(&conn).await;
    }

    #[tokio::test]
    async fn core_bounded_threads_migration_backfills_and_is_idempotent() {
        use sea_orm::EntityTrait as _;

        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(manager.has_table("room_threads").await.unwrap());
        assert!(
            manager
                .has_index("room_threads", "idx_room_threads_assignee")
                .await
                .unwrap()
        );
        assert!(
            manager
                .has_index("room_threads", "idx_room_threads_root")
                .await
                .unwrap()
        );
        assert!(
            manager
                .has_index("room_threads", "idx_room_threads_fanout")
                .await
                .unwrap()
        );

        // Seed a legacy task thread row and a task-free bounded room before running m21.
        Migrator::down(&conn, Some(1)).await.unwrap();
        assert!(!manager.has_table("room_threads").await.unwrap());

        conn.execute_unprepared(
            "INSERT INTO rooms (id, name, created_at, parent, task, space_id, visibility, kind)
             VALUES (10, 'Legacy task thread', 1000, 1, 7, 1, 'public', 'bounded');
             INSERT INTO thread_work (room_id, task_id, owner, status, priority, updated, assignee_kind, assignee_agent_id, fence_token)
             VALUES (10, 7, 'assistant', 'todo', 3, 1500, 'agent', 'main', 4);
             INSERT INTO rooms (id, name, created_at, parent, task, space_id, visibility, kind)
             VALUES (11, 'Pure bounded thread', 2000, 1, NULL, 1, 'public', 'bounded');",
        )
        .await
        .unwrap();

        Migrator::up(&conn, None).await.unwrap();
        assert_eq!(table_count(&conn, "room_threads").await, 2);

        let rt10 = crate::entity::room_thread::Entity::find_by_id(10_i64)
            .one(&conn)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rt10.assignee_kind, "agent");
        assert_eq!(rt10.assignee_agent_id.as_deref(), Some("main"));
        assert_eq!(rt10.fence_token, 4);

        let rt11 = crate::entity::room_thread::Entity::find_by_id(11_i64)
            .one(&conn)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rt11.assignee_kind, "agent");
        assert_eq!(rt11.fence_token, 1);

        // Idempotent re-run preserves existing rows.
        m20270101_000021_core_bounded_threads::Migration
            .up(&manager)
            .await
            .unwrap();
        assert_eq!(table_count(&conn, "room_threads").await, 2);
        assert_sqlite_healthy(&conn).await;

        // Down drops table cleanly, up restores backfill.
        Migrator::down(&conn, Some(1)).await.unwrap();
        assert!(!manager.has_table("room_threads").await.unwrap());
        assert_sqlite_healthy(&conn).await;
        Migrator::up(&conn, None).await.unwrap();
        assert_eq!(table_count(&conn, "room_threads").await, 2);
        assert_sqlite_healthy(&conn).await;
    }
}
