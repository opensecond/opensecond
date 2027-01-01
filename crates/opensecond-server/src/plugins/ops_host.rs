//! Kernel implementation of [`OpsReportHost`] backing `opensecond-plugin-ops`.

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock, Weak};

use futures_util::future::BoxFuture;
use opensecond_api::ids::{ConfiguredAgentId, TaskId as ApiTaskId};
use opensecond_api::ops::{
    IncidentContextMessage, IncidentLinkedWork, IncidentRuntimeMeta, IncidentSourceMeta,
};
use opensecond_core::agents::AgentId;
use opensecond_core::message::{Author, HistoryQuery, Message};
use opensecond_core::ops_report::{
    MAX_CONTEXT_EXCERPT_CHARS, MAX_REPORT_EXCERPT_CHARS, truncate_excerpt,
};
use opensecond_core::room::Room;
use opensecond_core::space::PERSONAL_SPACE_NAME;
use opensecond_core::task::RunId;
use opensecond_core::{MessageId, RoomId, SpaceId};
use opensecond_db::Database;
use opensecond_plugin_sdk::{
    CollectedMessageForensics, OpsHostError, OpsReportHost, OpsTargetRoom, PostIncidentRequest,
    PostedIncidentResult, UpdateIncidentStatusRequest, timestamp_to_api,
};
use opensecond_server_foundation::family_lookup::{FamilyMembership, NoFamilyMembership};
use serde_json::Value;

use crate::app::{AppState, Inner};
use crate::convert::{message_to_api, room_to_api};

/// Returns `true` when an unarchived, non-family `#ops` destination room is configured or
/// auto-discoverable (`lead_agent_id == "ops"` or lowercase `name == "ops"`).
pub(crate) async fn has_ops_target_room(db: &Database, family: &dyn FamilyMembership) -> bool {
    if let Ok(store) = db.plugin_store(opensecond_plugin_ops::OPS_PLUGIN_ID)
        && let Ok(rows) = store
            .query(
                "SELECT value FROM plugin_ops_config WHERE key = 'target_room_id' LIMIT 1",
                Vec::new(),
            )
            .await
        && let Some(id) = rows
            .first()
            .and_then(|row| row.get("value"))
            .and_then(Value::as_str)
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|id| *id > 0)
            .map(RoomId::new)
    {
        let is_family = family.person_of(id).await.ok().flatten().is_some();
        if !is_family
            && let Ok(Some(room)) = db.rooms().get(id).await
            && !room.is_archived()
        {
            return true;
        }
    }
    let Ok(rooms) = db.rooms().owners().await else {
        return false;
    };
    let family_rooms = family.all_room_ids().await.unwrap_or_default();
    rooms.iter().any(|room| {
        !room.is_archived()
            && !room.is_thread()
            && !family_rooms.contains(&room.id)
            && (room
                .lead_agent_id
                .as_ref()
                .is_some_and(|lead| lead.as_str() == "ops")
                || room.name.eq_ignore_ascii_case("ops"))
    })
}

/// Fallback [`OpsReportHost`] when `PluginRegistry` boots outside `AppState`.
#[derive(Clone, Copy, Debug, Default)]
pub struct EmptyOpsReportHost;

impl OpsReportHost for EmptyOpsReportHost {
    fn resolve_target_room(
        &self,
        _explicit: Option<RoomId>,
        _configured: Option<RoomId>,
    ) -> BoxFuture<'_, Result<Option<OpsTargetRoom>, OpsHostError>> {
        Box::pin(async {
            Err(OpsHostError::Internal(
                "ops host not bound to kernel AppState".to_owned(),
            ))
        })
    }

    fn collect_forensics(
        &self,
        _message_id: MessageId,
        _context_limit: usize,
    ) -> BoxFuture<'_, Result<Option<CollectedMessageForensics>, OpsHostError>> {
        Box::pin(async {
            Err(OpsHostError::Internal(
                "ops host not bound to kernel AppState".to_owned(),
            ))
        })
    }

    fn post_incident_and_receipt(
        &self,
        _req: PostIncidentRequest,
    ) -> BoxFuture<'_, Result<PostedIncidentResult, OpsHostError>> {
        Box::pin(async {
            Err(OpsHostError::Internal(
                "ops host not bound to kernel AppState".to_owned(),
            ))
        })
    }

    fn update_incident_and_receipt(
        &self,
        _req: UpdateIncidentStatusRequest,
    ) -> BoxFuture<'_, Result<(), OpsHostError>> {
        Box::pin(async {
            Err(OpsHostError::Internal(
                "ops host not bound to kernel AppState".to_owned(),
            ))
        })
    }
}

/// Narrow kernel host bridge for privacy-checked forensics capture, posting into `#ops`,
/// waking the Ops lead, and atomically synchronizing incident + receipt blocks.
#[derive(Clone, Debug)]
pub struct KernelOpsHost {
    db: Database,
    family: Arc<dyn FamilyMembership>,
    owner_name: Option<String>,
    app: Arc<OnceLock<Weak<Inner>>>,
}

impl KernelOpsHost {
    /// Creates an unbound host bridge over `db` (call `Self::bind` once [`AppState`] exists).
    #[must_use]
    pub fn new(db: Database) -> Self {
        Self {
            db,
            family: Arc::new(NoFamilyMembership),
            owner_name: None,
            app: Arc::default(),
        }
    }

    /// Attaches a [`FamilyMembership`] port for family-room isolation checks.
    #[must_use]
    pub fn with_family(mut self, family: Arc<dyn FamilyMembership>) -> Self {
        self.family = family;
        self
    }

    /// Configures a fallback owner display name (e.g. from `--owner-name` / `OPENSECOND_OWNER_NAME`).
    #[must_use]
    pub fn with_owner_name(mut self, owner_name: Option<String>) -> Self {
        self.owner_name = owner_name
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self
    }

    /// Binds this host bridge to the weak kernel state without forming an `Arc` cycle.
    pub(crate) fn bind(&self, inner: Weak<Inner>) {
        drop(self.app.set(inner));
    }

    /// Returns `true` when an unarchived, non-family `#ops` destination room is available.
    pub(crate) async fn has_target_room(&self) -> bool {
        has_ops_target_room(&self.db, self.family.as_ref()).await
    }

    /// Returns all family room ids so sync/state/threads can consistently hide `canReport`.
    pub(crate) async fn family_room_ids(&self) -> BTreeSet<RoomId> {
        self.family.all_room_ids().await.unwrap_or_default()
    }

    /// Returns whether `room` may advertise `canReport: true`.
    pub(crate) async fn can_report_room(&self, room: &Room) -> bool {
        if room.is_archived() && !room.is_main() {
            return false;
        }
        let has_target = self.has_target_room().await;
        if !has_target {
            return false;
        }
        let family_rooms = self.family_room_ids().await;
        !family_rooms.contains(&room.id) && !room.parent.is_some_and(|p| family_rooms.contains(&p))
    }

    async fn resolve_owner_display_name(&self) -> Option<String> {
        if let Ok(Some(saved)) = self.db.settings().get(&opensecond_db::OWNER_NAME).await {
            let trimmed = saved.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        self.owner_name.clone()
    }

    async fn resolve_machine_display_name(&self, raw_machine: &str) -> String {
        if let Ok(app) = self.upgrade_app() {
            if app.runners().is_runner(raw_machine) {
                let place = app.runners().place(raw_machine);
                if !place.trim().is_empty() {
                    return place;
                }
            }
            if let Some(machine) = app.machine() {
                let lower = raw_machine.to_ascii_lowercase();
                if lower == "local" || lower == "home" || raw_machine == machine.id().to_string() {
                    return machine.name().as_str().to_owned();
                }
            }
        }
        if let Ok(paired) = self.db.paired_runners().list().await
            && let Some(hit) = paired.into_iter().find(|r| r.pairing.name == raw_machine)
            && let Some(words) = hit.pairing.words.filter(|w| !w.trim().is_empty())
        {
            return words;
        }
        raw_machine.to_owned()
    }

    fn upgrade_app(&self) -> Result<AppState, OpsHostError> {
        let weak = self
            .app
            .get()
            .ok_or_else(|| OpsHostError::Internal("ops host not bound to AppState".to_owned()))?;
        let arc = weak
            .upgrade()
            .ok_or_else(|| OpsHostError::Internal("kernel AppState has been dropped".to_owned()))?;
        Ok(AppState::from_inner(arc))
    }

    async fn to_target_room(&self, room: Room) -> Result<OpsTargetRoom, OpsHostError> {
        let space_id = self
            .db
            .rooms()
            .space_of(room.id)
            .await
            .map_err(|err| OpsHostError::Internal(err.to_string()))?
            .unwrap_or(SpaceId::PERSONAL);
        let space_name = self
            .db
            .spaces()
            .get(space_id)
            .await
            .ok()
            .flatten()
            .map_or_else(|| PERSONAL_SPACE_NAME.to_owned(), |space| space.name);
        Ok(OpsTargetRoom {
            room_id: room.id,
            room_name: room.name,
            space_id,
            space_name,
            lead_agent_id: room.lead_agent_id.as_ref().map(|id| id.as_str().to_owned()),
        })
    }

    async fn resolve_author_label(
        &self,
        msg: &Message,
    ) -> (String, String, Option<ConfiguredAgentId>) {
        match msg.author {
            Author::User => {
                let label = self
                    .resolve_owner_display_name()
                    .await
                    .unwrap_or_else(|| "You".to_owned());
                ("owner".to_owned(), label, None)
            }
            Author::Event => ("event".to_owned(), "System".to_owned(), None),
            Author::Assistant => {
                let agent_id = msg.author_agent_id.clone();
                let label = if let Some(ref id) = agent_id {
                    self.db
                        .agents()
                        .get(id)
                        .await
                        .ok()
                        .flatten()
                        .map_or_else(|| id.as_str().to_owned(), |a| a.name)
                } else {
                    "Assistant".to_owned()
                };
                let api_id = agent_id.map(|id| ConfiguredAgentId::new(id.as_str()));
                ("assistant".to_owned(), label, api_id)
            }
        }
    }

    async fn resolve_room_kind(&self, room: &Room) -> String {
        if room.is_thread() {
            return "bounded".to_owned();
        }
        if let Ok(Some(meta)) = self.db.scopes().meta(room.id).await {
            return match meta.lifetime {
                opensecond_core::scope::ScopeLifetime::Bounded => "bounded",
                opensecond_core::scope::ScopeLifetime::Ongoing => "ongoing",
                opensecond_core::scope::ScopeLifetime::Direct => "direct",
            }
            .to_owned();
        }
        "ongoing".to_owned()
    }
}

impl OpsReportHost for KernelOpsHost {
    fn resolve_target_room(
        &self,
        explicit: Option<RoomId>,
        configured: Option<RoomId>,
    ) -> BoxFuture<'_, Result<Option<OpsTargetRoom>, OpsHostError>> {
        Box::pin(async move {
            if let Some(id) = explicit {
                let is_family = self
                    .family
                    .person_of(id)
                    .await
                    .map_err(OpsHostError::Internal)?
                    .is_some();
                if is_family {
                    return Err(OpsHostError::Forbidden(
                        "Family rooms cannot be used as an Ops target.".to_owned(),
                    ));
                }
                let Some(room) = self
                    .db
                    .rooms()
                    .get(id)
                    .await
                    .map_err(|err| OpsHostError::Internal(err.to_string()))?
                else {
                    return Err(OpsHostError::Invalid(
                        "Target Ops room does not exist.".to_owned(),
                    ));
                };
                if room.is_archived() {
                    return Err(OpsHostError::Invalid(
                        "Target Ops room is archived.".to_owned(),
                    ));
                }
                return self.to_target_room(room).await.map(Some);
            }

            if let Some(id) = configured {
                let is_family = self
                    .family
                    .person_of(id)
                    .await
                    .map_err(OpsHostError::Internal)?
                    .is_some();
                if !is_family
                    && let Some(room) = self
                        .db
                        .rooms()
                        .get(id)
                        .await
                        .map_err(|err| OpsHostError::Internal(err.to_string()))?
                    && !room.is_archived()
                {
                    return self.to_target_room(room).await.map(Some);
                }
            }

            let rooms = self
                .db
                .rooms()
                .owners()
                .await
                .map_err(|err| OpsHostError::Internal(err.to_string()))?;
            let mut lead_candidates = Vec::new();
            let mut name_candidates = Vec::new();
            for room in rooms {
                if room.is_archived() || room.is_thread() {
                    continue;
                }
                let space_id = self
                    .db
                    .rooms()
                    .space_of(room.id)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or(SpaceId::PERSONAL);
                let rank = (u8::from(space_id == SpaceId::PERSONAL), room.id.get());
                if room
                    .lead_agent_id
                    .as_ref()
                    .is_some_and(|lead| lead.as_str() == "ops")
                {
                    lead_candidates.push((rank, room));
                } else if room.name.eq_ignore_ascii_case("ops") {
                    name_candidates.push((rank, room));
                }
            }
            lead_candidates.sort_by_key(|(rank, _)| *rank);
            name_candidates.sort_by_key(|(rank, _)| *rank);
            let chosen = lead_candidates
                .into_iter()
                .next()
                .or_else(|| name_candidates.into_iter().next())
                .map(|(_, room)| room);
            match chosen {
                Some(room) => self.to_target_room(room).await.map(Some),
                None => Ok(None),
            }
        })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "assembles room, Space, author, runtime, task, and context forensics in one fail-closed pass"
    )]
    fn collect_forensics(
        &self,
        message_id: MessageId,
        context_limit: usize,
    ) -> BoxFuture<'_, Result<Option<CollectedMessageForensics>, OpsHostError>> {
        Box::pin(async move {
            let Some(msg) = self
                .db
                .messages()
                .get(message_id)
                .await
                .map_err(|err| OpsHostError::Internal(err.to_string()))?
            else {
                return Ok(None);
            };
            let is_family = self
                .family
                .person_of(msg.room)
                .await
                .map_err(OpsHostError::Internal)?
                .is_some();
            if is_family {
                return Err(OpsHostError::Forbidden(
                    "Messages from a family room cannot be reported to Ops.".to_owned(),
                ));
            }
            let Some(room) = self
                .db
                .rooms()
                .get(msg.room)
                .await
                .map_err(|err| OpsHostError::Internal(err.to_string()))?
            else {
                return Ok(None);
            };
            if let Some(parent_id) = room.parent
                && self
                    .family
                    .person_of(parent_id)
                    .await
                    .map_err(OpsHostError::Internal)?
                    .is_some()
            {
                return Err(OpsHostError::Forbidden(
                    "Messages from a family room cannot be reported to Ops.".to_owned(),
                ));
            }

            let existing_blocks = self
                .db
                .message_blocks()
                .of_messages(&[message_id])
                .await
                .map_err(|err| OpsHostError::Internal(err.to_string()))?;
            let has_incident_block = existing_blocks
                .get(&message_id)
                .is_some_and(|blocks| blocks.iter().any(|b| b.kind == "incident_report"));
            if has_incident_block {
                return Err(OpsHostError::Invalid(
                    "An Ops incident card cannot be reported again.".to_owned(),
                ));
            }

            let space_id = self
                .db
                .rooms()
                .space_of(room.id)
                .await
                .map_err(|err| OpsHostError::Internal(err.to_string()))?
                .unwrap_or(SpaceId::PERSONAL);
            let space_name = self
                .db
                .spaces()
                .get(space_id)
                .await
                .ok()
                .flatten()
                .map_or_else(|| PERSONAL_SPACE_NAME.to_owned(), |s| s.name);
            let room_kind = self.resolve_room_kind(&room).await;
            let (author_kind, author_label, author_agent_id) =
                self.resolve_author_label(&msg).await;

            let (runtime, run_forensics) = if msg.author == Author::Assistant {
                let trace_row = self
                    .db
                    .message_traces()
                    .session_and_summary(message_id)
                    .await
                    .ok()
                    .flatten();
                let (trace_session, trace_steps) = match trace_row {
                    Some((session, summary_json)) => {
                        let steps = serde_json::from_str::<Value>(&summary_json)
                            .ok()
                            .and_then(|v| v.get("steps").and_then(Value::as_u64))
                            .and_then(|n| u32::try_from(n).ok());
                        (session, steps)
                    }
                    None => (None, None),
                };

                let run_forensics = if let Some(rid) = msg.run_id {
                    self.db
                        .runs()
                        .get_forensics(RunId::new(rid))
                        .await
                        .ok()
                        .flatten()
                } else {
                    None
                };

                let mut session_id = trace_session.or_else(|| {
                    run_forensics
                        .as_ref()
                        .map(|r| r.thread.clone())
                        .filter(|s| !s.is_empty())
                });
                let mut machine = run_forensics
                    .as_ref()
                    .map(|r| r.machine.clone())
                    .filter(|s| !s.is_empty());
                let mut driver = run_forensics
                    .as_ref()
                    .map(|r| r.runtime_kind.clone())
                    .filter(|s| !s.is_empty());
                let mut model: Option<String> = None;

                if let Ok(Some(usage)) = self
                    .db
                    .turn_usage()
                    .nearest_for_room(room.id, session_id.as_deref(), msg.created_at, 60_000)
                    .await
                {
                    if model.is_none() {
                        model = usage.model;
                    }
                    if session_id.is_none() {
                        session_id = usage.session_id;
                    }
                }

                let brain_agent_id: AgentId = msg
                    .author_agent_id
                    .clone()
                    .or_else(|| room.lead_agent_id.clone())
                    .unwrap_or(AgentId::MAIN);
                if let Ok(Some(brain)) = self.db.compute().get_brain(brain_agent_id.as_str()).await
                    && let Some(primary) = brain.primary
                {
                    if model.is_none() && !primary.model.is_empty() {
                        model = Some(primary.model);
                    }
                    if driver.is_none() {
                        driver = Some(format!("{:?}", primary.driver).to_ascii_lowercase());
                    }
                    if machine.is_none() && !primary.device.is_empty() {
                        machine = Some(primary.device);
                    }
                }

                let display_machine = match machine {
                    Some(raw) => Some(self.resolve_machine_display_name(&raw).await),
                    None => None,
                };

                (
                    Some(IncidentRuntimeMeta {
                        run_id: msg.run_id,
                        session_id,
                        model,
                        driver,
                        machine: display_machine,
                        trace_steps,
                    }),
                    run_forensics,
                )
            } else {
                (None, None)
            };

            let task_id = room
                .task
                .or_else(|| run_forensics.as_ref().and_then(|r| r.task));
            let anchored_child = self
                .db
                .rooms()
                .anchored_to(&[message_id])
                .await
                .ok()
                .and_then(|v| v.into_iter().next());
            let parent_room = match room.parent {
                Some(pid) => self.db.rooms().get(pid).await.ok().flatten(),
                None => None,
            };
            let thread_room_id = if room.is_thread() {
                Some(room_to_api(room.id))
            } else {
                anchored_child.map(|child| room_to_api(child.id))
            };
            let linked = if task_id.is_some() || thread_room_id.is_some() || parent_room.is_some() {
                Some(IncidentLinkedWork {
                    task_id: task_id.map(|t| ApiTaskId::new(t.get())),
                    task_key: None,
                    task_title: None,
                    task_status: None,
                    thread_room_id,
                    parent_room_id: parent_room.as_ref().map(|p| room_to_api(p.id)),
                    parent_room_name: parent_room.map(|p| p.name),
                })
            } else {
                None
            };

            let preceding = if context_limit > 0 {
                let page = self
                    .db
                    .messages()
                    .page(
                        room.id,
                        HistoryQuery {
                            before: Some(message_id),
                            after: None,
                        },
                    )
                    .await
                    .map_err(|err| OpsHostError::Internal(err.to_string()))?;
                let mut tail: Vec<Message> = page.into_iter().rev().take(context_limit).collect();
                tail.reverse();
                tail
            } else {
                Vec::new()
            };
            let mut context = Vec::with_capacity(preceding.len());
            let mut raw_context_excerpts = Vec::with_capacity(preceding.len());
            for prev in &preceding {
                let (prev_kind, prev_label, prev_agent) = self.resolve_author_label(prev).await;
                raw_context_excerpts.push((prev.id.get(), prev.text.clone()));
                context.push(IncidentContextMessage {
                    message_id: message_to_api(prev.id),
                    at: timestamp_to_api(prev.created_at),
                    author_kind: prev_kind,
                    author_label: prev_label,
                    author_agent_id: prev_agent,
                    excerpt: truncate_excerpt(&prev.text, MAX_CONTEXT_EXCERPT_CHARS),
                });
            }

            let source = IncidentSourceMeta {
                space_id: space_id.get(),
                space_name,
                room_id: room_to_api(room.id),
                room_name: room.name,
                room_kind,
                message_id: message_to_api(msg.id),
                message_at: timestamp_to_api(msg.created_at),
                author_kind,
                author_label,
                author_agent_id,
                author_is_guest: msg.author_is_guest,
                excerpt: truncate_excerpt(&msg.text, MAX_REPORT_EXCERPT_CHARS),
                deep_link: format!(
                    "opensecond://room/{}?message={}",
                    room.id.get(),
                    msg.id.get()
                ),
            };

            Ok(Some(CollectedMessageForensics {
                source,
                runtime,
                linked,
                context,
                raw_excerpt: msg.text,
                raw_context_excerpts,
            }))
        })
    }

    fn post_incident_and_receipt(
        &self,
        req: PostIncidentRequest,
    ) -> BoxFuture<'_, Result<PostedIncidentResult, OpsHostError>> {
        Box::pin(async move {
            let app = self.upgrade_app()?;
            let posted = app
                .talk()
                .post_owner_message_with_blocks(
                    req.target_room_id,
                    req.fallback_markdown,
                    &[opensecond_api::chat::MessageBlock::IncidentReport(
                        Box::new(req.incident),
                    )],
                )
                .await
                .map_err(|err| OpsHostError::Internal(err.to_string()))?;
            let mut receipt = req.receipt_template;
            receipt.report_message_id = message_to_api(posted.id);
            if let Err(err) = app
                .talk()
                .upsert_block_and_publish(
                    req.source_room_id,
                    req.source_message_id,
                    opensecond_api::chat::MessageBlock::OpsReportReceipt(Box::new(receipt.clone())),
                )
                .await
            {
                tracing::warn!(
                    %err,
                    source_room = %req.source_room_id,
                    source_message = %req.source_message_id,
                    "incident posted to ops, but receipt pill could not be attached"
                );
            }
            Ok(PostedIncidentResult {
                report_message_id: posted.id,
                receipt,
            })
        })
    }

    fn update_incident_and_receipt(
        &self,
        req: UpdateIncidentStatusRequest,
    ) -> BoxFuture<'_, Result<(), OpsHostError>> {
        Box::pin(async move {
            let app = self.upgrade_app()?;
            let incident_json = serde_json::to_string(&req.incident)
                .map_err(|err| OpsHostError::Internal(format!("encode incident_report: {err}")))?;
            let receipt_json = serde_json::to_string(&req.receipt).map_err(|err| {
                OpsHostError::Internal(format!("encode ops_report_receipt: {err}"))
            })?;
            self.db
                .message_blocks()
                .upsert_block_pair_by_kind(
                    (req.report_message_id, "incident_report", &incident_json),
                    (req.source_message_id, "ops_report_receipt", &receipt_json),
                    app.clock().now(),
                )
                .await
                .map_err(|err| OpsHostError::Internal(err.to_string()))?;
            if let Err(err) = app
                .talk()
                .publish_message_update(req.target_room_id, req.report_message_id)
                .await
            {
                tracing::warn!(%err, report_message = %req.report_message_id, "failed to publish updated incident card");
            }
            if let Err(err) = app
                .talk()
                .publish_message_update(req.source_room_id, req.source_message_id)
                .await
            {
                tracing::warn!(%err, source_message = %req.source_message_id, "failed to publish updated report receipt");
            }
            Ok(())
        })
    }

    fn owner_display_name(&self) -> BoxFuture<'_, Result<Option<String>, OpsHostError>> {
        Box::pin(async move { Ok(self.resolve_owner_display_name().await) })
    }

    fn agent_display_name(
        &self,
        agent_id: &str,
    ) -> BoxFuture<'_, Result<Option<String>, OpsHostError>> {
        let Ok(id) = AgentId::parse(agent_id) else {
            return Box::pin(async { Ok(None) });
        };
        Box::pin(async move {
            Ok(self
                .db
                .agents()
                .get(&id)
                .await
                .ok()
                .flatten()
                .map(|a| a.name)
                .filter(|s| !s.trim().is_empty()))
        })
    }
}
