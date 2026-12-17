//! Compute routing tables and legacy `roomAccount:*` row cleanup (ADR 0047):
//! - `compute_policies`: ordered cross-provider fallback chains.
//! - `space_compute_configs`: per-Space chat default policy, worker profile map, and explicit grant flag.
//! - `space_compute_grants`: explicit `(space_id, device, instance_id)` compute grants.
//! - `agent_brains`: persistent Team Lead compute bindings.
//! - `compute_target_health`: fleet-wide quota/cooldown hysteresis state ledger.
//! - Deletes orphaned `roomAccount:%` rows left in `settings` from earlier versions.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{big_integer, boolean, string, string_null, text, text_null};

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ComputePolicies::Table)
                    .col(string(ComputePolicies::Id).primary_key())
                    .col(text(ComputePolicies::Label))
                    .col(text(ComputePolicies::TiersJson))
                    .col(big_integer(ComputePolicies::MaxCooldownMs).default(3_600_000))
                    .col(boolean(ComputePolicies::AllowCrossProviderHandoff).default(true))
                    .col(big_integer(ComputePolicies::CreatedAt))
                    .col(big_integer(ComputePolicies::UpdatedAt))
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(SpaceComputeConfigs::Table)
                    .col(big_integer(SpaceComputeConfigs::SpaceId).primary_key())
                    .col(string_null(SpaceComputeConfigs::DefaultChatPolicyId))
                    .col(text(SpaceComputeConfigs::WorkerPoliciesJson).default("{}"))
                    .col(boolean(SpaceComputeConfigs::ExplicitGrants).default(false))
                    .col(big_integer(SpaceComputeConfigs::UpdatedAt))
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(SpaceComputeGrants::Table)
                    .col(big_integer(SpaceComputeGrants::SpaceId))
                    .col(string(SpaceComputeGrants::Device))
                    .col(string(SpaceComputeGrants::InstanceId))
                    .col(big_integer(SpaceComputeGrants::CreatedAt))
                    .primary_key(
                        Index::create()
                            .col(SpaceComputeGrants::SpaceId)
                            .col(SpaceComputeGrants::Device)
                            .col(SpaceComputeGrants::InstanceId),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(AgentBrains::Table)
                    .col(string(AgentBrains::AgentId).primary_key())
                    .col(text_null(AgentBrains::PrimaryJson))
                    .col(string_null(AgentBrains::PolicyId))
                    .col(text(AgentBrains::OptionsJson).default("{}"))
                    .col(string_null(AgentBrains::Mode))
                    .col(big_integer(AgentBrains::UpdatedAt))
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(ComputeTargetHealth::Table)
                    .col(string(ComputeTargetHealth::Device))
                    .col(string(ComputeTargetHealth::InstanceId))
                    .col(text(ComputeTargetHealth::HealthJson))
                    .col(big_integer(ComputeTargetHealth::UpdatedAt))
                    .primary_key(
                        Index::create()
                            .col(ComputeTargetHealth::Device)
                            .col(ComputeTargetHealth::InstanceId),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .get_connection()
            .execute_unprepared("DELETE FROM settings WHERE key LIKE 'roomAccount:%'")
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in [
            ComputeTargetHealth::Table.into_iden(),
            AgentBrains::Table.into_iden(),
            SpaceComputeGrants::Table.into_iden(),
            SpaceComputeConfigs::Table.into_iden(),
            ComputePolicies::Table.into_iden(),
        ] {
            manager
                .drop_table(Table::drop().table(table).to_owned())
                .await?;
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum ComputePolicies {
    Table,
    Id,
    Label,
    TiersJson,
    MaxCooldownMs,
    AllowCrossProviderHandoff,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum SpaceComputeConfigs {
    Table,
    SpaceId,
    DefaultChatPolicyId,
    WorkerPoliciesJson,
    ExplicitGrants,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum SpaceComputeGrants {
    Table,
    SpaceId,
    Device,
    InstanceId,
    CreatedAt,
}

#[derive(DeriveIden)]
enum AgentBrains {
    Table,
    AgentId,
    PrimaryJson,
    PolicyId,
    OptionsJson,
    Mode,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum ComputeTargetHealth {
    Table,
    Device,
    InstanceId,
    HealthJson,
    UpdatedAt,
}
