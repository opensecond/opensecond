//! OpenSecond Microkernel Plugin SDK (`ADR 0042`).
//!
//! Defines the narrow public contracts between the OpenSecond microkernel (`opensecond-server`)
//! and built-in or adapted domain plugins:
//!
//! - [`PluginManifest`], [`Capability`], [`HookKind`], [`UiSlotDecl`], [`PluginSlotKind`], and
//!   [`PluginHealth`];
//! - [`OpenSecondPlugin`] lifecycle trait and [`PluginContext`] capability-checked injection;
//! - Typed lifecycle hooks ([`BeforeTurnContextHook`], [`AfterTurnHook`], [`OnTaskEventHook`],
//!   [`OnSignalEventHook`], [`WakeGateHook`]) and [`HookRegistrar`];
//! - Isolated [`PluginStoreHandle`] storage and read-only [`TaskReader`], [`RoomReader`],
//!   [`TurnReader`];
//! - Dynamic [`PluginTool`] / [`PluginToolRegistrar`], [`PluginRouter`] (`OpenApiRouter`), and
//!   [`PluginEvent`] / [`KernelEventPublisher`].

pub mod asks;
pub mod context;
pub mod error;
pub mod events;
pub mod fleet_batch;
pub mod grounding;
pub mod hooks;
pub mod intake_privacy;
pub mod mac;
pub mod manifest;
pub mod ops;
pub mod plugin;
pub mod readers;
pub mod router;
pub mod secrets;
pub mod send_oks;
pub mod sockets;
pub mod storage;
pub mod tools;
pub mod work_evidence;

pub use asks::{AskResolver, TaskClosed, WaitingAsk};
pub use context::{PluginContext, PluginContextBuilder};
pub use error::PluginError;
pub use events::{
    BudgetBrakeEvent, DelegationRolledUpEvent, DelegationTerminalCounts, EventPublisher,
    KERNEL_PLUGIN_ID, KernelEventPublisher, PluginEvent, TOPIC_BUDGET_BRAKE,
    TOPIC_DELEGATION_ROLLED_UP, TOPIC_THREAD_ASSIGNED, TOPIC_THREAD_DELEGATED, ThreadAssignedEvent,
    ThreadDelegatedEvent,
};
pub use fleet_batch::{
    FleetBatchLogChunk, FleetBatchPort, FleetBatchRunState, FleetBatchRunStatus, FleetBatchSource,
    FleetBatchStartRequest, FleetCapabilityProbe, FleetMachineInfo,
};
pub use grounding::{
    GroundingClaim, GroundingKey, GroundingMention, GroundingPacket, GroundingPolarity,
    GroundingSource, Speaker,
};
pub use hooks::{
    AfterTurnHook, BeforeTurnCompactHook, BeforeTurnContextHook, ContextFrame, HookRegistrar,
    HookRegistrations, OnSignalEventHook, OnTaskEventHook, SessionCompactAction, SignalEvent,
    SignalUrgency, TaskLifecycleEvent, TaskLifecycleKind, TurnCompletedEvent, TurnContextInput,
    TurnOutcome, WakeGateAction, WakeGateEvent, WakeGateHook, WakeGateInput, WakePostedEvent,
};
pub use intake_privacy::{INTAKE_PRIVACY_SETTING_KEY, IntakePrivacyConfig};
pub use mac::{MacError, MacHealth, RecorderCommand};
pub use manifest::{
    Capability, HookKind, MAX_PLUGIN_ID_LEN, MigrationMeta, PluginHealth, PluginHealthStatus,
    PluginManifest, PluginMigration, PluginSlotKind, UiSlotDecl, is_valid_plugin_id, table_prefix,
};
pub use ops::{
    CollectedMessageForensics, OpsHostError, OpsReportHost, OpsTargetRoom, PostIncidentRequest,
    PostedIncidentResult, UpdateIncidentStatusRequest,
};
pub use plugin::OpenSecondPlugin;
pub use readers::{
    AiReadiness, CalendarEventSummary, CalendarReader, DarkStatusReader, DarkStatusSnapshot,
    EpisodeHit, EpisodeQuery, EpisodeSearch, FeaturedConnectorReadiness, GuidedTurnRequest,
    GuidedTurnResult, HealthReader, HealthSyncSnapshot, HostedProviderConfig, HostingReadiness,
    MemoryReader, MemorySnapshot, MintedPairingLink, OnboardingHost, OutageReader,
    RecallIndexStats, RoomReader, RoomSummary, SkippedSource, TaskPlanStepSummary, TaskReader,
    TaskSummary, TurnMessageSummary, TurnReader, WorkspaceReadinessReader,
    WorkspaceReadinessSnapshot,
};
pub use router::PluginRouter;
pub use secrets::Secrets;
pub use send_oks::{CardOnly, ChatOk, SendOks, TextOk};
pub use sockets::{
    AgentPolicyCheckInput, AgentPolicyDecision, AgentPolicyHook, AttributedSpeakerPlan,
    CoreRunError, CoreRunHandle, CoreRunRequest, CoreRunService, CoreRunStatus,
    MessageBlockDecorator, NeedsYouContributor, NeedsYouItem, NewPluginBoundedRoom,
    NoAgentPolicyHook, NoTurnSpeakerResolver, PluginStateChangedEvent, RoomBadge, RoomBadgePort,
    RoomDeletedEvent, RoomDeletedHook, RoomWriter, RunEventHook, RunLifecycleEvent,
    RunLifecycleKind, SearchDoc, SearchHit, SearchIndexPort, SearchQuery, SpaceDeletedEvent,
    SpaceDeletedHook, SpeakerResolution, SpeakerRoutingInput, StateContributor,
    TurnSpeakerResolver,
};
pub use storage::{PluginStorageBackend, PluginStoreHandle, SqlParam, SqlRow};
pub use tools::{
    AnyPluginTool, NoPluginArgs, PluginTool, PluginToolContext, PluginToolOutput,
    PluginToolRegistrar, RegisteredPluginTool, ToolScope,
};
pub use work_evidence::{
    ActivePrBinding, PrBindingLookup, RecordEvidenceInput, RecordReleaseBuildInput,
    RecordedEvidenceResult, RevertCommitEvidenceInput, WorkEvidenceSink,
};

/// Formats an instant as the wire contract's UTC millisecond RFC 3339 string.
#[must_use]
pub fn timestamp_to_api(instant: jiff::Timestamp) -> opensecond_api::time::Timestamp {
    opensecond_api::time::Timestamp::new(instant.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::sync::Arc;

    use futures_util::future::BoxFuture;
    use garde::Validate;
    use opensecond_core::Clock as _;
    use opensecond_core::task::{Status, TaskId};
    use opensecond_core::{MessageId, RoomId};
    use serde::Deserialize;
    use utoipa::ToSchema;

    use super::*;

    const MINIMAL_MANIFEST: PluginManifest = PluginManifest {
        id: Cow::Borrowed("demo-plugin"),
        name: Cow::Borrowed("Demo Plugin"),
        version: Cow::Borrowed("0.1.0"),
        description: Cow::Borrowed("Test plugin manifest"),
        capabilities: Cow::Borrowed(&[Capability::ReadTasks, Capability::RegisterTools]),
        hooks: Cow::Borrowed(&[HookKind::OnTaskEvent]),
        migrations: Cow::Borrowed(&[]),
        ui_slots: Cow::Borrowed(&[UiSlotDecl {
            slot: PluginSlotKind::ChatRightRail,
            slot_id: Cow::Borrowed("demo-rail"),
            title: Cow::Borrowed("Demo Rail"),
            description: None,
            route: None,
            priority: 10,
        }]),
        settings_schema: None,
        default_enabled: true,
    };

    #[derive(Debug)]
    struct DummyTaskReader;

    impl TaskReader for DummyTaskReader {
        fn get_task(&self, _id: TaskId) -> BoxFuture<'_, Result<Option<TaskSummary>, PluginError>> {
            Box::pin(async { Ok(None) })
        }

        fn list_open_tasks(
            &self,
            _limit: usize,
        ) -> BoxFuture<'_, Result<Vec<TaskSummary>, PluginError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    #[derive(Debug)]
    struct DummyTaskHook;

    impl OnTaskEventHook for DummyTaskHook {
        fn on_task_event<'a>(
            &'a self,
            _event: &'a TaskLifecycleEvent,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[derive(Debug)]
    struct DummyTurnHook;

    impl BeforeTurnContextHook for DummyTurnHook {
        fn before_turn_context<'a>(
            &'a self,
            _input: &'a TurnContextInput,
        ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    #[derive(Debug, Deserialize, ToSchema, Validate)]
    struct EchoArgs {
        #[garde(length(min = 1))]
        text: String,
        #[garde(skip)]
        kind: Option<EchoKind>,
    }

    #[derive(Debug, Deserialize, ToSchema)]
    #[serde(rename_all = "snake_case")]
    enum EchoKind {
        Plain,
        Loud,
    }

    #[derive(Debug)]
    struct EchoTool;

    impl PluginTool for EchoTool {
        type Args = EchoArgs;

        fn name(&self) -> &'static str {
            "demo_echo"
        }

        fn description(&self) -> &'static str {
            "Echo text back"
        }

        fn call<'a>(
            &'a self,
            _ctx: &'a PluginToolContext,
            args: Self::Args,
        ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
            Box::pin(async move {
                let prefix = match args.kind.unwrap_or(EchoKind::Plain) {
                    EchoKind::Plain => "plain",
                    EchoKind::Loud => "loud",
                };
                Ok(PluginToolOutput::text(format!("{prefix}: {}", args.text)))
            })
        }
    }

    #[test]
    fn plugin_id_and_prefix_validation() {
        assert!(is_valid_plugin_id("focus"));
        assert!(is_valid_plugin_id("demo-plugin_2"));
        assert!(!is_valid_plugin_id(""));
        assert!(!is_valid_plugin_id("-bad"));
        assert!(!is_valid_plugin_id("BadCase"));
        assert!(!is_valid_plugin_id("has space"));
        assert!(!is_valid_plugin_id("has.dot"));
        assert_eq!(table_prefix("demo-plugin"), "plugin_demo_plugin_");
    }

    #[test]
    fn slot_kind_serializes_to_documented_names() {
        let pairs = [
            (PluginSlotKind::ChatRightRail, "\"chat.rightRail\""),
            (PluginSlotKind::SidebarSection, "\"sidebar.section\""),
            (PluginSlotKind::TaskBadge, "\"task.badge\""),
            (PluginSlotKind::CommandPalette, "\"command.palette\""),
            (PluginSlotKind::SettingsPanel, "\"settings.panel\""),
        ];
        for (slot, expected) in pairs {
            assert_eq!(serde_json::to_string(&slot).unwrap(), expected);
        }
    }

    #[derive(Debug)]
    struct DummyCalendarReader;

    impl CalendarReader for DummyCalendarReader {
        fn events_starting(
            &self,
            _from: jiff::Timestamp,
            _to: jiff::Timestamp,
        ) -> BoxFuture<'_, Result<Vec<CalendarEventSummary>, PluginError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    #[derive(Debug)]
    struct DummyMemoryReader;

    impl MemoryReader for DummyMemoryReader {
        fn snapshot(&self) -> BoxFuture<'_, Result<MemorySnapshot, PluginError>> {
            Box::pin(async { Ok(MemorySnapshot::default()) })
        }
    }

    #[derive(Debug)]
    struct DummyHealthReader;

    impl HealthReader for DummyHealthReader {}

    #[derive(Debug)]
    struct DummyDarkStatusReader;

    impl DarkStatusReader for DummyDarkStatusReader {}

    #[test]
    fn context_enforces_declared_capabilities() {
        let manual_clock = Arc::new(opensecond_core::ManualClock::new(
            jiff::Timestamp::from_second(1_700_000_000).unwrap(),
        ));
        let ctx = PluginContext::builder(MINIMAL_MANIFEST)
            .with_clock(Arc::clone(&manual_clock) as Arc<dyn opensecond_core::Clock>)
            .with_time_zone(jiff::tz::TimeZone::UTC)
            .with_task_reader(Arc::new(DummyTaskReader))
            .with_calendar_reader(Arc::new(DummyCalendarReader))
            .with_memory_reader(Arc::new(DummyMemoryReader))
            .with_health_reader(Arc::new(DummyHealthReader))
            .with_dark_status_reader(Arc::new(DummyDarkStatusReader))
            .build();
        assert_eq!(ctx.clock().now(), manual_clock.now());
        assert_eq!(ctx.time_zone(), &jiff::tz::TimeZone::UTC);
        assert!(ctx.task_reader().is_ok());
        assert!(matches!(
            ctx.room_reader(),
            Err(PluginError::CapabilityDenied {
                capability: Capability::ReadRooms,
                ..
            })
        ));
        assert!(matches!(
            ctx.calendar_reader(),
            Err(PluginError::CapabilityDenied {
                capability: Capability::ReadCalendar,
                ..
            })
        ));
        assert!(matches!(
            ctx.memory_reader(),
            Err(PluginError::CapabilityDenied {
                capability: Capability::ReadMemory,
                ..
            })
        ));
        assert!(matches!(
            ctx.health_reader(),
            Err(PluginError::CapabilityDenied {
                capability: Capability::ReadHealth,
                ..
            })
        ));
        assert!(matches!(
            ctx.dark_status_reader(),
            Err(PluginError::CapabilityDenied {
                capability: Capability::ReadDarkStatus,
                ..
            })
        ));
        assert!(matches!(
            ctx.plugin_store(),
            Err(PluginError::CapabilityDenied {
                capability: Capability::PluginStorage,
                ..
            })
        ));
        assert!(matches!(
            ctx.event_publisher(),
            Err(PluginError::CapabilityDenied {
                capability: Capability::EmitEvents,
                ..
            })
        ));

        let extended_manifest = PluginManifest {
            capabilities: Cow::Borrowed(&[
                Capability::ReadCalendar,
                Capability::ReadMemory,
                Capability::ReadHealth,
                Capability::ReadDarkStatus,
            ]),
            ..MINIMAL_MANIFEST
        };
        let extended_ctx = PluginContext::builder(extended_manifest)
            .with_calendar_reader(Arc::new(DummyCalendarReader))
            .with_memory_reader(Arc::new(DummyMemoryReader))
            .with_health_reader(Arc::new(DummyHealthReader))
            .with_dark_status_reader(Arc::new(DummyDarkStatusReader))
            .build();
        assert!(extended_ctx.calendar_reader().is_ok());
        assert!(extended_ctx.memory_reader().is_ok());
        assert!(extended_ctx.health_reader().is_ok());
        assert!(extended_ctx.dark_status_reader().is_ok());
    }

    #[tokio::test]
    async fn vertical_readers_default_methods_return_empty_snapshots() {
        let health = DummyHealthReader;
        assert_eq!(health.today().await.unwrap(), None);
        assert_eq!(
            health.recent_health_days(7).await.unwrap(),
            Vec::<serde_json::Value>::new()
        );
        assert_eq!(
            health.recent_screentime_days(7).await.unwrap(),
            Vec::<serde_json::Value>::new()
        );
        assert_eq!(
            health.sync_snapshot().await.unwrap(),
            HealthSyncSnapshot::default()
        );

        let dark = DummyDarkStatusReader;
        assert_eq!(dark.status().await.unwrap(), DarkStatusSnapshot::default());
    }

    #[tokio::test]
    async fn memory_reader_default_methods_return_empty_values() {
        let reader = DummyMemoryReader;
        assert_eq!(reader.list_facts(None).await.unwrap(), Vec::new());
        assert_eq!(reader.list_lessons().await.unwrap(), Vec::new());
        assert_eq!(reader.list_tombstones().await.unwrap(), Vec::new());
        assert_eq!(
            reader
                .search_recall(
                    "q",
                    5,
                    &opensecond_core::memory::recall::Filter::default(),
                    &opensecond_core::memory::recall::ReadableScope::Space {
                        space: opensecond_core::SpaceId::PERSONAL,
                        room_cutoff: None,
                    },
                )
                .await
                .unwrap(),
            opensecond_core::memory::recall::Found::default()
        );
        assert_eq!(
            reader.recall_stats().await.unwrap(),
            RecallIndexStats::default()
        );
        assert!(
            reader
                .project_name(opensecond_core::task::ProjectId::new(1))
                .await
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn hook_registrar_rejects_undeclared_hooks_and_capabilities() {
        let mut registrar = HookRegistrar::new(&MINIMAL_MANIFEST);
        assert!(registrar.on_task_event(Arc::new(DummyTaskHook)).is_ok());
        assert!(matches!(
            registrar.on_before_turn_context(Arc::new(DummyTurnHook)),
            Err(PluginError::HookNotDeclared {
                hook: HookKind::BeforeTurnContext,
                ..
            })
        ));

        let missing_cap_manifest = PluginManifest {
            capabilities: Cow::Borrowed(&[]),
            hooks: Cow::Borrowed(&[HookKind::OnTaskEvent]),
            ..MINIMAL_MANIFEST
        };
        let mut bad_reg = HookRegistrar::new(&missing_cap_manifest);
        assert!(matches!(
            bad_reg.on_task_event(Arc::new(DummyTaskHook)),
            Err(PluginError::CapabilityDenied {
                capability: Capability::ReadTasks,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn tool_registrar_builds_standalone_schema_and_validates_args() {
        let mut reg = PluginToolRegistrar::new(&MINIMAL_MANIFEST);
        reg.register_room_tool(EchoTool).unwrap();
        let err = reg.register_room_tool(EchoTool).unwrap_err();
        assert!(matches!(err, PluginError::DuplicateTool(name) if name == "demo_echo"));

        let registered = reg.into_tools();
        assert_eq!(registered.len(), 1);
        let schema = registered[0].tool.input_schema();
        assert_eq!(schema["type"], "object");
        assert!(schema["$defs"]["EchoKind"]["enum"].is_array());
        assert!(!schema.to_string().contains("#/components/schemas/"));

        let ctx = PluginToolContext {
            room: RoomId::MAIN,
            worker: None,
            session: None,
            runner: false,
            hut: None,
            inbound_space: None,
            actor_agent_id: None,
        };
        let bad = registered[0]
            .tool
            .call(&ctx, serde_json::json!({ "text": "" }))
            .await;
        assert!(matches!(bad, Err(PluginError::ToolInvalid(_))));

        let ok = registered[0]
            .tool
            .call(&ctx, serde_json::json!({ "text": "hello", "kind": "loud" }))
            .await
            .unwrap();
        assert!(!ok.is_error);

        // Sanity-check summary structs compile and retain fields cleanly.
        let _input = TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(1),
            prompt_preview: "hi".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 512,
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
        };
        let _summary = TaskSummary {
            id: TaskId::new(1),
            title: "t".to_owned(),
            status: Status::Todo,
            updated_at: jiff::Timestamp::UNIX_EPOCH,
            parent: None,
            project: None,
            space: None,
        };
    }

    #[tokio::test]
    async fn onboarding_reader_host_and_route_prefix_defaults() {
        #[derive(Debug)]
        struct StubReadiness;
        impl WorkspaceReadinessReader for StubReadiness {}

        #[derive(Debug)]
        struct StubHost;
        impl OnboardingHost for StubHost {
            fn mint_pairing_link(&self) -> BoxFuture<'_, Result<MintedPairingLink, PluginError>> {
                Box::pin(async {
                    Ok(MintedPairingLink {
                        code: "ABCD-EFGH".to_owned(),
                        link: Some("opensecond://pair?code=ABCD-EFGH".to_owned()),
                        expires_at: opensecond_api::time::Timestamp::new("2026-12-17T00:10:00Z"),
                        note: None,
                    })
                })
            }

            fn append_guided_turn(
                &self,
                _req: GuidedTurnRequest,
            ) -> BoxFuture<'_, Result<GuidedTurnResult, PluginError>> {
                Box::pin(async { Err(PluginError::Internal("stub".to_owned())) })
            }

            fn attach_block_or_post(
                &self,
                _room: RoomId,
                _fallback_text: String,
                _block: opensecond_api::chat::MessageBlock,
            ) -> BoxFuture<'_, Result<Option<opensecond_api::chat::ChatMessage>, PluginError>>
            {
                Box::pin(async { Ok(None) })
            }
        }

        #[derive(Debug)]
        struct DefaultPlugin;
        impl OpenSecondPlugin for DefaultPlugin {
            fn manifest(&self) -> &PluginManifest {
                &MINIMAL_MANIFEST
            }

            fn init<'a>(
                &'a self,
                _ctx: &'a PluginContext,
            ) -> BoxFuture<'a, Result<(), PluginError>> {
                Box::pin(async { Ok(()) })
            }
        }

        let empty_ctx = PluginContext::builder(MINIMAL_MANIFEST).build();
        assert!(empty_ctx.workspace_readiness_reader().is_err());
        assert!(empty_ctx.onboarding_host().is_err());

        let ctx = PluginContext::builder(MINIMAL_MANIFEST)
            .with_workspace_readiness_reader(Arc::new(StubReadiness))
            .with_onboarding_host(Arc::new(StubHost))
            .build();
        let snap = ctx
            .workspace_readiness_reader()
            .unwrap()
            .snapshot()
            .await
            .unwrap();
        assert!(!snap.ai.ready);
        assert_eq!(snap.hosting.workspace_role, "primary");

        let minted = ctx
            .onboarding_host()
            .unwrap()
            .mint_pairing_link()
            .await
            .unwrap();
        assert_eq!(minted.code, "ABCD-EFGH");
        assert!(DefaultPlugin.route_prefix().is_none());
    }

    #[derive(Debug)]
    struct StubWorkEvidenceSink;

    impl WorkEvidenceSink for StubWorkEvidenceSink {
        fn record_evidence(
            &self,
            _input: RecordEvidenceInput,
        ) -> BoxFuture<'_, Result<RecordedEvidenceResult, PluginError>> {
            Box::pin(async {
                Ok(RecordedEvidenceResult {
                    evidence_id: 7,
                    transitioned_to: Some("in_review".to_owned()),
                })
            })
        }

        fn list_active_pr_bindings(
            &self,
            repo: &str,
        ) -> BoxFuture<'_, Result<Vec<ActivePrBinding>, PluginError>> {
            let repo = repo.to_owned();
            Box::pin(async move {
                Ok(vec![ActivePrBinding {
                    thread_id: RoomId::new(42),
                    repo,
                    pr_number: 9,
                    last_head_sha: Some("abc".to_owned()),
                }])
            })
        }

        fn find_work_items_by_commit_sha(
            &self,
            _commit_sha: &str,
        ) -> BoxFuture<'_, Result<Vec<RoomId>, PluginError>> {
            Box::pin(async { Ok(vec![RoomId::new(42)]) })
        }
    }

    #[tokio::test]
    async fn write_work_evidence_capability_and_context_gate() {
        assert_eq!(
            Capability::WriteWorkEvidence.as_str(),
            "write_work_evidence"
        );
        assert_eq!(
            Capability::from_str_name("write_work_evidence"),
            Some(Capability::WriteWorkEvidence)
        );

        let denied = PluginContext::builder(MINIMAL_MANIFEST)
            .with_work_evidence_sink(Arc::new(StubWorkEvidenceSink))
            .build();
        assert!(matches!(
            denied.work_evidence_sink(),
            Err(PluginError::CapabilityDenied {
                capability: Capability::WriteWorkEvidence,
                ..
            })
        ));
        assert!(matches!(
            denied.work_evidence_sink_arc(),
            Err(PluginError::CapabilityDenied {
                capability: Capability::WriteWorkEvidence,
                ..
            })
        ));

        let manifest = PluginManifest {
            capabilities: Cow::Borrowed(&[Capability::WriteWorkEvidence]),
            ..MINIMAL_MANIFEST
        };
        let allowed = PluginContext::builder(manifest)
            .with_work_evidence_sink(Arc::new(StubWorkEvidenceSink))
            .build();
        let sink = allowed.work_evidence_sink().unwrap();
        let bindings = sink
            .list_active_pr_bindings_for_connection("gh", "acme/app")
            .await
            .unwrap();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].pr_number, 9);
        assert_eq!(
            sink.resolve_pr_bindings(&PrBindingLookup {
                connection_id: "gh".to_owned(),
                repo: "acme/app".to_owned(),
                pr_number: 9,
                head_ref: None,
                body: None,
            })
            .await
            .unwrap(),
            Vec::<RoomId>::new()
        );
        assert_eq!(
            sink.record_revert_by_commit_sha(RevertCommitEvidenceInput {
                connection_id: "gh".to_owned(),
                repo: "acme/app".to_owned(),
                reverted_commit_sha: "0".repeat(40),
                revert_commit_sha: None,
                external_uri: "https://github.com/acme/app/commit/1".to_owned(),
                observed_at_ms: 1_700_000_000_000,
                idempotency_key: "rev:1".to_owned(),
            })
            .await
            .unwrap(),
            Vec::<RecordedEvidenceResult>::new()
        );
        assert_eq!(
            allowed
                .work_evidence_sink_arc()
                .unwrap()
                .find_work_items_by_commit_sha("abc")
                .await
                .unwrap(),
            vec![RoomId::new(42)]
        );
    }
}
