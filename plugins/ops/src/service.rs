//! Core service orchestration for **Report to Ops**.

use std::sync::Arc;

use opensecond_api::ids::{ConfiguredAgentId, MessageId, RoomId};
use opensecond_api::ops::{
    CreateOpsReportRequest, CreateOpsReportResponse, IncidentReportBlock, OpsClientTelemetry,
    OpsConfigResponse, OpsConfigUpdateRequest, OpsReportListItem, OpsReportListQuery,
    OpsReportListResponse, OpsReportPreviewResponse, OpsReportReceiptBlock, OpsReportStatus,
    UpdateOpsReportStatusRequest, UpdateOpsReportStatusResponse,
};
use opensecond_core::ops_report::{
    MAX_CONTEXT_MESSAGES, OpsContextLineInput, OpsIncidentMarkdownInput, clamp_client_reported_at,
    compute_preview_digest, format_ops_incident_markdown, sanitize_note, sanitize_resolution,
    sanitize_telemetry_field, validate_status_transition,
};
use opensecond_core::{Clock, MessageId as CoreMessageId, RoomId as CoreRoomId};
use opensecond_plugin_sdk::{
    CollectedMessageForensics, KernelEventPublisher, OpsHostError, OpsReportHost, OpsTargetRoom,
    PostIncidentRequest, UpdateIncidentStatusRequest, timestamp_to_api,
};
use serde_json::json;

use crate::storage::{OpsPluginStore, ReserveReportParams, StatusUpdateParams, StoredOpsReport};

const DEFAULT_LIST_LIMIT: u32 = 50;
const MAX_LIST_LIMIT: u32 = 200;

/// Typed errors surfaced by [`OpsReportService`] to HTTP handlers and MCP tools.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub(crate) enum OpsServiceError {
    /// Caller violated a privacy/isolation boundary (`403`).
    #[error("{0}")]
    Forbidden(String),
    /// Invalid request or missing Ops channel configuration (`400`).
    #[error("{0}")]
    BadRequest(String),
    /// Referenced message or report was not found (`404`).
    #[error("{0}")]
    NotFound(String),
    /// Conflict such as preview digest mismatch, illegal status transition, or duplicate in flight (`409`).
    #[error("{code}: {message}")]
    Conflict {
        /// Machine-readable error code.
        code: &'static str,
        /// Caller-facing description.
        message: String,
    },
    /// Internal storage or kernel failure (`500`).
    #[error("{0}")]
    Internal(String),
}

impl From<OpsHostError> for OpsServiceError {
    fn from(err: OpsHostError) -> Self {
        match err {
            OpsHostError::Forbidden(msg) => Self::Forbidden(msg),
            OpsHostError::Invalid(msg) => Self::BadRequest(msg),
            OpsHostError::NotFound(msg) => Self::NotFound(msg),
            OpsHostError::Internal(msg) => Self::Internal(msg),
            other => Self::Internal(other.to_string()),
        }
    }
}

/// Coordinates target channel resolution, forensics preview with SHA-256 digest binding,
/// opt-in context capture, offline-idempotent submission, forward-only status updates, and
/// live receipt synchronization.
#[derive(Clone, Debug)]
pub(crate) struct OpsReportService {
    store: OpsPluginStore,
    host: Arc<dyn OpsReportHost>,
    clock: Arc<dyn Clock>,
    events: Option<KernelEventPublisher>,
}

impl OpsReportService {
    pub(crate) fn new(
        store: OpsPluginStore,
        host: Arc<dyn OpsReportHost>,
        clock: Arc<dyn Clock>,
        events: Option<KernelEventPublisher>,
    ) -> Self {
        Self {
            store,
            host,
            clock,
            events,
        }
    }

    pub(crate) async fn get_config(&self) -> Result<OpsConfigResponse, OpsServiceError> {
        let configured_room = self
            .store
            .get_target_room_id()
            .await
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?;
        let target = self
            .host
            .resolve_target_room(None, configured_room.map(to_core_room))
            .await?;
        Ok(config_response(configured_room.is_some(), target))
    }

    pub(crate) async fn set_config(
        &self,
        req: OpsConfigUpdateRequest,
    ) -> Result<OpsConfigResponse, OpsServiceError> {
        if let Some(explicit) = req.target_room_id {
            let _ = self
                .host
                .resolve_target_room(Some(to_core_room(explicit)), None)
                .await?;
        }
        let now_ms = self.clock.now().as_millisecond();
        self.store
            .set_target_room_id(req.target_room_id, now_ms)
            .await
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?;
        self.get_config().await
    }

    pub(crate) async fn resolve_ops_room_id(&self) -> Result<Option<RoomId>, OpsServiceError> {
        let configured = self
            .store
            .get_target_room_id()
            .await
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?;
        Ok(self
            .host
            .resolve_target_room(None, configured.map(to_core_room))
            .await?
            .map(|r| RoomId::new(r.room_id.get())))
    }

    pub(crate) async fn preview(
        &self,
        message_id: MessageId,
    ) -> Result<OpsReportPreviewResponse, OpsServiceError> {
        let target = self.resolve_required_target(None).await?;
        let target_api_id = RoomId::new(target.room_id.get());
        let forensics = self
            .host
            .collect_forensics(to_core_msg(message_id), MAX_CONTEXT_MESSAGES)
            .await?
            .ok_or_else(|| OpsServiceError::NotFound("Message not found.".to_owned()))?;
        let preview_digest = compute_forensics_digest(&forensics)?;
        let existing_report = self
            .store
            .find_latest_by_source_and_target(message_id, target_api_id)
            .await
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?
            .map(|row| row.decode_receipt())
            .transpose()
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?;
        let context_count = u32::try_from(forensics.context.len()).unwrap_or(u32::MAX);
        Ok(OpsReportPreviewResponse {
            target_room_id: target_api_id,
            target_room_name: target.room_name,
            source: forensics.source,
            runtime: forensics.runtime,
            linked: forensics.linked,
            context: forensics.context,
            context_count,
            preview_digest,
            existing_report,
        })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "enforces offline retry dedup, preview digest check, active dedup, resolved reopen validation, opt-in context, and atomic reservation"
    )]
    pub(crate) async fn create_report(
        &self,
        req: CreateOpsReportRequest,
    ) -> Result<CreateOpsReportResponse, OpsServiceError> {
        let note = sanitize_note(req.note.as_deref());
        let telemetry = sanitize_telemetry(req.telemetry.as_ref());
        let client_report_id = req
            .client_report_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        // 1. Offline retry idempotency: always return the exact existing report for the same key.
        if let Some(ref cid) = client_report_id
            && let Some(existing) = self
                .store
                .find_by_client_report_id(cid)
                .await
                .map_err(|err| OpsServiceError::Internal(err.to_string()))?
        {
            return existing_to_response(&existing);
        }

        let target = self.resolve_required_target(req.target_room_id).await?;
        let target_api_id = RoomId::new(target.room_id.get());

        let mut forensics = self
            .host
            .collect_forensics(to_core_msg(req.message_id), MAX_CONTEXT_MESSAGES)
            .await?
            .ok_or_else(|| OpsServiceError::NotFound("Message not found.".to_owned()))?;

        // 2. Verify preview digest against the exact same pure function used by GET /preview.
        if let Some(expected) = req
            .preview_digest
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let actual = compute_forensics_digest(&forensics)?;
            if actual != expected {
                return Err(OpsServiceError::Conflict {
                    code: "preview_mismatch",
                    message: "The message or context changed since preview; refresh and try again."
                        .to_owned(),
                });
            }
        }

        // 3. Deduplicate against any active (open / investigating) report for this message.
        if let Some(active) = self
            .store
            .find_active_by_source_and_target(req.message_id, target_api_id)
            .await
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?
        {
            return existing_to_response(&active);
        }

        // 4. Validate explicit "Report again" against a prior resolved report.
        if let Some(prev_id) = req.previous_report_id {
            let prev = self
                .store
                .find_by_id(prev_id)
                .await
                .map_err(|err| OpsServiceError::Internal(err.to_string()))?
                .ok_or_else(|| {
                    OpsServiceError::BadRequest("previousReportId was not found.".to_owned())
                })?;
            if prev.source_message_id != req.message_id || prev.target_room_id != target_api_id {
                return Err(OpsServiceError::BadRequest(
                    "previousReportId does not match this message and target channel.".to_owned(),
                ));
            }
            if prev.status != OpsReportStatus::Resolved {
                return Err(OpsServiceError::Conflict {
                    code: "previous_not_resolved",
                    message: "A new report can only replace a resolved report.".to_owned(),
                });
            }
        } else if let Some(latest_resolved) = self
            .store
            .find_latest_by_source_and_target(req.message_id, target_api_id)
            .await
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?
        {
            // Return the resolved report so the caller explicitly opts into "Report again".
            return existing_to_response(&latest_resolved);
        }

        // 5. Nearby messages are strictly opt-in (default false).
        if !req.include_context {
            forensics.context.clear();
        }

        let now = self.clock.now();
        let reported_at = timestamp_to_api(now);
        let parsed_client_at = req
            .client_reported_at
            .as_ref()
            .and_then(|t| t.as_str().parse::<jiff::Timestamp>().ok());
        let clamped_client_at = clamp_client_reported_at(parsed_client_at, now);
        let client_reported_at_api = clamped_client_at.map(timestamp_to_api);
        let source_room_id = forensics.source.room_id;
        let source_message_id = forensics.source.message_id;

        let Some(report_id) = self
            .store
            .reserve_report(ReserveReportParams {
                source_room_id,
                source_message_id,
                target_room_id: target_api_id,
                target_room_name: &target.room_name,
                client_report_id: client_report_id.as_deref(),
                client_reported_at_ms: clamped_client_at.map(jiff::Timestamp::as_millisecond),
                previous_report_id: req.previous_report_id,
                note: note.as_deref(),
                created_at_ms: now.as_millisecond(),
            })
            .await
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?
        else {
            if let Some(ref cid) = client_report_id
                && let Some(existing) = self
                    .store
                    .find_by_client_report_id(cid)
                    .await
                    .map_err(|err| OpsServiceError::Internal(err.to_string()))?
            {
                return existing_to_response(&existing);
            }
            let existing = self
                .store
                .find_active_by_source_and_target(source_message_id, target_api_id)
                .await
                .map_err(|err| OpsServiceError::Internal(err.to_string()))?
                .ok_or_else(|| OpsServiceError::Conflict {
                    code: "report_collision",
                    message: "Report submission collided; please retry.".to_owned(),
                })?;
            return existing_to_response(&existing);
        };

        let incident = IncidentReportBlock {
            report_id,
            status: OpsReportStatus::Open,
            reported_at: reported_at.clone(),
            client_reported_at: client_reported_at_api.clone(),
            previous_report_id: req.previous_report_id,
            picked_up_by: None,
            picked_up_at: None,
            resolved_at: None,
            resolution: None,
            note: note.clone(),
            source: forensics.source,
            runtime: forensics.runtime,
            linked: forensics.linked,
            context: forensics.context,
            telemetry,
        };
        let fallback_markdown = format_ops_incident_markdown(&build_markdown_input(&incident));
        let receipt_template = OpsReportReceiptBlock {
            report_id,
            target_room_id: target_api_id,
            target_room_name: target.room_name.clone(),
            report_message_id: MessageId::new(1),
            reported_at,
            client_reported_at: client_reported_at_api,
            previous_report_id: req.previous_report_id,
            status: OpsReportStatus::Open,
            picked_up_by: None,
            picked_up_at: None,
            resolved_at: None,
            resolution: None,
        };

        let posted = match self
            .host
            .post_incident_and_receipt(PostIncidentRequest {
                target_room_id: target.room_id,
                source_room_id: to_core_room(source_room_id),
                source_message_id: to_core_msg(source_message_id),
                fallback_markdown,
                incident: incident.clone(),
                receipt_template,
            })
            .await
        {
            Ok(posted) => posted,
            Err(err) => {
                if let Err(release_err) = self.store.release_pending_reservation(report_id).await {
                    tracing::warn!(%release_err, report_id, "failed to release pending ops report reservation");
                }
                return Err(err.into());
            }
        };

        let posted_msg_id = MessageId::new(posted.report_message_id.get());
        if let Err(err) = self
            .store
            .finalize_report(report_id, posted_msg_id, &incident, &posted.receipt)
            .await
        {
            tracing::error!(%err, report_id, "failed to finalize posted ops report record");
            return Err(OpsServiceError::Internal(err.to_string()));
        }

        if let Some(events) = &self.events
            && let Err(err) = events.publish(
                "ops.incident_reported",
                json!({
                    "reportId": report_id,
                    "targetRoomId": target_api_id.get(),
                    "targetRoomName": target.room_name,
                    "reportMessageId": posted.report_message_id.get(),
                    "sourceRoomId": source_room_id.get(),
                    "sourceMessageId": source_message_id.get(),
                    "previousReportId": req.previous_report_id,
                }),
            )
        {
            tracing::warn!(%err, report_id, "failed to emit ops.incident_reported event");
        }

        Ok(CreateOpsReportResponse {
            ok: true,
            already_reported: false,
            report_id,
            target_room_id: target_api_id,
            target_room_name: target.room_name,
            report_message_id: posted_msg_id,
            source_room_id,
            source_message_id,
            receipt: posted.receipt,
            incident,
        })
    }

    pub(crate) async fn update_status(
        &self,
        report_id: i64,
        req: UpdateOpsReportStatusRequest,
    ) -> Result<UpdateOpsReportStatusResponse, OpsServiceError> {
        let existing = self
            .store
            .find_by_id(report_id)
            .await
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?
            .filter(|row| row.report_message_id.get() > 0)
            .ok_or_else(|| OpsServiceError::NotFound("Incident report not found.".to_owned()))?;

        validate_status_transition(existing.status.as_str(), req.status.as_str()).map_err(
            |err| OpsServiceError::Conflict {
                code: "invalid_status_transition",
                message: err.to_string(),
            },
        )?;

        let now = self.clock.now();
        let now_ms = now.as_millisecond();
        let cleaned_actor = sanitize_telemetry_field(req.picked_up_by.as_deref());
        let cleaned_resolution = sanitize_resolution(req.resolution.as_deref());

        let picked_up_by = existing.picked_up_by.clone().or(cleaned_actor);
        let picked_up_at_ms = existing.picked_up_at_ms.or_else(|| {
            matches!(
                req.status,
                OpsReportStatus::Investigating | OpsReportStatus::Resolved
            )
            .then_some(now_ms)
        });
        let (resolved_at_ms, resolution) = if req.status == OpsReportStatus::Resolved {
            (Some(now_ms), cleaned_resolution)
        } else {
            (None, None)
        };

        let mut incident = existing
            .decode_incident()
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?;
        let mut receipt = existing
            .decode_receipt()
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?;

        let picked_up_at_api = picked_up_at_ms
            .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
            .map(timestamp_to_api);
        let resolved_at_api = resolved_at_ms
            .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
            .map(timestamp_to_api);

        incident.status = req.status.clone();
        incident.picked_up_by.clone_from(&picked_up_by);
        incident.picked_up_at.clone_from(&picked_up_at_api);
        incident.resolved_at.clone_from(&resolved_at_api);
        incident.resolution.clone_from(&resolution);

        receipt.status = req.status.clone();
        receipt.picked_up_by.clone_from(&picked_up_by);
        receipt.picked_up_at = picked_up_at_api;
        receipt.resolved_at = resolved_at_api;
        receipt.resolution.clone_from(&resolution);

        self.host
            .update_incident_and_receipt(UpdateIncidentStatusRequest {
                target_room_id: to_core_room(existing.target_room_id),
                report_message_id: to_core_msg(existing.report_message_id),
                source_room_id: to_core_room(existing.source_room_id),
                source_message_id: to_core_msg(existing.source_message_id),
                incident: incident.clone(),
                receipt: receipt.clone(),
            })
            .await?;

        self.store
            .update_status(StatusUpdateParams {
                report_id,
                status: &req.status,
                picked_up_by: picked_up_by.as_deref(),
                picked_up_at_ms,
                resolved_at_ms,
                resolution: resolution.as_deref(),
                incident: &incident,
                receipt: &receipt,
            })
            .await
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?;

        if let Some(events) = &self.events
            && let Err(err) = events.publish(
                "ops.report_updated",
                json!({
                    "reportId": report_id,
                    "status": req.status.as_str(),
                    "targetRoomId": existing.target_room_id.get(),
                    "reportMessageId": existing.report_message_id.get(),
                    "sourceRoomId": existing.source_room_id.get(),
                    "sourceMessageId": existing.source_message_id.get(),
                }),
            )
        {
            tracing::warn!(%err, report_id, "failed to emit ops.report_updated event");
        }

        Ok(UpdateOpsReportStatusResponse {
            ok: true,
            report_id,
            status: req.status,
            receipt,
            incident,
        })
    }

    pub(crate) async fn list_reports(
        &self,
        query: OpsReportListQuery,
    ) -> Result<OpsReportListResponse, OpsServiceError> {
        let limit = query
            .limit
            .unwrap_or(DEFAULT_LIST_LIMIT)
            .clamp(1, MAX_LIST_LIMIT);
        let rows = self
            .store
            .list_reports(query.message_id, i64::from(limit))
            .await
            .map_err(|err| OpsServiceError::Internal(err.to_string()))?;
        let mut reports = Vec::with_capacity(rows.len());
        for row in rows {
            let incident = row
                .decode_incident()
                .map_err(|err| OpsServiceError::Internal(err.to_string()))?;
            let reported_at = row.reported_at();
            let client_reported_at = row.client_reported_at();
            let picked_up_at = row.picked_up_at();
            let resolved_at = row.resolved_at();
            reports.push(OpsReportListItem {
                report_id: row.id,
                source_room_id: row.source_room_id,
                source_message_id: row.source_message_id,
                target_room_id: row.target_room_id,
                target_room_name: row.target_room_name,
                report_message_id: row.report_message_id,
                status: row.status,
                reported_at,
                client_reported_at,
                previous_report_id: row.previous_report_id,
                picked_up_by: row.picked_up_by,
                picked_up_at,
                resolved_at,
                resolution: row.resolution,
                note: row.note,
                incident,
            });
        }
        Ok(OpsReportListResponse { reports })
    }

    async fn resolve_required_target(
        &self,
        explicit: Option<RoomId>,
    ) -> Result<OpsTargetRoom, OpsServiceError> {
        let configured = if explicit.is_some() {
            None
        } else {
            self.store
                .get_target_room_id()
                .await
                .map_err(|err| OpsServiceError::Internal(err.to_string()))?
        };
        self.host
            .resolve_target_room(explicit.map(to_core_room), configured.map(to_core_room))
            .await?
            .ok_or_else(|| {
                OpsServiceError::BadRequest(
                    "No Ops channel configured. Create an #ops channel or set targetRoomId via PUT /api/plugins/ops/config."
                        .to_owned(),
                )
            })
    }
}

fn to_core_room(id: RoomId) -> CoreRoomId {
    CoreRoomId::new(id.get())
}

fn to_core_msg(id: MessageId) -> CoreMessageId {
    CoreMessageId::new(id.get())
}

fn compute_forensics_digest(
    forensics: &CollectedMessageForensics,
) -> Result<String, OpsServiceError> {
    let runtime_json = serde_json::to_string(&forensics.runtime)
        .map_err(|err| OpsServiceError::Internal(format!("serialize runtime digest: {err}")))?;
    let linked_json = serde_json::to_string(&forensics.linked)
        .map_err(|err| OpsServiceError::Internal(format!("serialize linked digest: {err}")))?;
    let ctx: Vec<(i64, &str)> = forensics
        .context
        .iter()
        .map(|c| (c.message_id.get(), c.excerpt.as_str()))
        .collect();
    Ok(compute_preview_digest(
        &forensics.source.excerpt,
        &runtime_json,
        &linked_json,
        &ctx,
    ))
}

fn config_response(configured: bool, target: Option<OpsTargetRoom>) -> OpsConfigResponse {
    match target {
        Some(room) => OpsConfigResponse {
            configured,
            target_room_id: Some(RoomId::new(room.room_id.get())),
            target_room_name: Some(room.room_name),
            target_space_id: Some(room.space_id.get()),
            target_space_name: Some(room.space_name),
            lead_agent_id: room.lead_agent_id.map(ConfiguredAgentId::new),
        },
        None => OpsConfigResponse {
            configured,
            target_room_id: None,
            target_room_name: None,
            target_space_id: None,
            target_space_name: None,
            lead_agent_id: None,
        },
    }
}

fn existing_to_response(
    existing: &StoredOpsReport,
) -> Result<CreateOpsReportResponse, OpsServiceError> {
    if existing.report_message_id.get() <= 0 {
        return Err(OpsServiceError::Conflict {
            code: "report_in_progress",
            message: "This message is already being reported to Ops; please retry shortly."
                .to_owned(),
        });
    }
    let incident = existing
        .decode_incident()
        .map_err(|err| OpsServiceError::Internal(err.to_string()))?;
    let receipt = existing
        .decode_receipt()
        .map_err(|err| OpsServiceError::Internal(err.to_string()))?;
    Ok(CreateOpsReportResponse {
        ok: true,
        already_reported: true,
        report_id: existing.id,
        target_room_id: existing.target_room_id,
        target_room_name: existing.target_room_name.clone(),
        report_message_id: existing.report_message_id,
        source_room_id: existing.source_room_id,
        source_message_id: existing.source_message_id,
        receipt,
        incident,
    })
}

fn sanitize_telemetry(raw: Option<&OpsClientTelemetry>) -> Option<OpsClientTelemetry> {
    let raw = raw?;
    let clean = OpsClientTelemetry {
        app_version: sanitize_telemetry_field(raw.app_version.as_deref()),
        platform: sanitize_telemetry_field(raw.platform.as_deref()),
        network_state: sanitize_telemetry_field(raw.network_state.as_deref()),
        transport: sanitize_telemetry_field(raw.transport.as_deref()),
    };
    if clean.app_version.is_none()
        && clean.platform.is_none()
        && clean.network_state.is_none()
        && clean.transport.is_none()
    {
        None
    } else {
        Some(clean)
    }
}

fn build_markdown_input(incident: &IncidentReportBlock) -> OpsIncidentMarkdownInput {
    OpsIncidentMarkdownInput {
        report_id: incident.report_id,
        note: incident.note.clone(),
        space_name: incident.source.space_name.clone(),
        space_id: incident.source.space_id,
        room_name: incident.source.room_name.clone(),
        room_id: incident.source.room_id.get(),
        message_id: incident.source.message_id.get(),
        deep_link: incident.source.deep_link.clone(),
        author_label: incident.source.author_label.clone(),
        author_agent_id: incident
            .source
            .author_agent_id
            .as_ref()
            .map(|id| id.as_str().to_owned()),
        message_at: incident.source.message_at.as_str().to_owned(),
        excerpt: incident.source.excerpt.clone(),
        run_id: incident.runtime.run_id,
        session_id: incident.runtime.session_id.clone(),
        model: incident.runtime.model.clone(),
        driver: incident.runtime.driver.clone(),
        machine: incident.runtime.machine.clone(),
        task_key: incident.linked.as_ref().and_then(|l| l.task_key.clone()),
        task_title: incident.linked.as_ref().and_then(|l| l.task_title.clone()),
        app_version: incident
            .telemetry
            .as_ref()
            .and_then(|t| t.app_version.clone()),
        platform: incident.telemetry.as_ref().and_then(|t| t.platform.clone()),
        network_state: incident
            .telemetry
            .as_ref()
            .and_then(|t| t.network_state.clone()),
        transport: incident
            .telemetry
            .as_ref()
            .and_then(|t| t.transport.clone()),
        context: incident
            .context
            .iter()
            .map(|c| OpsContextLineInput {
                message_id: c.message_id.get(),
                author_label: c.author_label.clone(),
                text: c.excerpt.clone(),
            })
            .collect(),
    }
}
