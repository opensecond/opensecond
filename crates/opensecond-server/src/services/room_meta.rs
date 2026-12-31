//! Batched enrichment helper for unified room switcher rows (`RoomRow`).
//!
//! Populates live turn state (`busy`, `doing`, `working`), canonical thread projection metadata
//! (`assigned_agent_id`, `settled`, `needs`/`ask`, `pr_number`, `pr_state`), execution device and
//! workspace labels (`device_name`, `device_online`, `device_last_seen`, `device_is_cloud`,
//! `project_name`, `branch`, `worktree`), and normalized `provider_driver` slugs without any
//! Core-to-plugin SQL JOINs.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use jiff::Timestamp;
use opensecond_api::canonical_threads::{ThreadAssigneeKind, ThreadSummary};
use opensecond_api::execution::{ExecutionActivity, ThreadStatus};
use opensecond_api::ids::ConfiguredAgentId;
use opensecond_api::room_target::RoomTarget;
use opensecond_api::rooms::RoomRow;
use opensecond_api::tasks::ProjectStatus;
use opensecond_api::work::RunnerSession;
use opensecond_api::work_items::WorkStatus;
use opensecond_core::compute::RoomComputeOverride;
use opensecond_core::room_target::{HutStatus, Pinned, folder_last_part};
use opensecond_core::tree::MAX_TREE_DEPTH;
use opensecond_core::{RoomId as CoreRoomId, SpaceId};

use crate::convert::timestamp_to_api;
use crate::services::live::LiveHub;
use crate::services::room_target::RoomTargetService;
use crate::services::runners::{Filter, RunnerLook, RunnerService};

/// Pre-fetched context used by [`enrich_room_rows`] to populate unified-list fields.
#[derive(Debug)]
pub(crate) struct RoomMetaContext<'a> {
    /// Live turn hub supplying `busy`, `doing`, and `working`.
    pub(crate) live: &'a LiveHub,
    /// Execution target resolver supplying runner hut statuses and saved targets.
    pub(crate) room_targets: &'a RoomTargetService,
    /// Runner service supplying machine display labels, look timestamps, and sessions.
    pub(crate) runners: &'a RunnerService,
    /// Canonical thread summaries matched against `RoomRow::id`.
    pub(crate) threads: &'a [ThreadSummary],
    /// Per-room compute overrides loaded once for the whole batch (zero per-room queries).
    pub(crate) room_overrides: &'a BTreeMap<CoreRoomId, RoomComputeOverride>,
    /// Default model provider driver or model identifier when a row has no override.
    pub(crate) default_provider_driver: Option<&'a str>,
    /// Evaluation instant used to determine whether runner machines are online.
    pub(crate) now: Timestamp,
}

/// Pre-fetched snapshots consumed by the pure enrichment pass.
#[derive(Debug, Default)]
struct EnrichmentData {
    huts: BTreeMap<String, HutStatus>,
    looks: BTreeMap<String, RunnerLook>,
    sessions: Vec<RunnerSession>,
    space_targets: BTreeMap<i64, Pinned>,
    room_pins: BTreeMap<i64, Pinned>,
    machine_places: BTreeMap<String, String>,
}

/// Pre-indexed lookups built once from [`EnrichmentData`] and [`RoomMetaContext::threads`].
struct RowLookups<'a> {
    threads_by_id: BTreeMap<i64, &'a ThreadSummary>,
    sessions_by_id: BTreeMap<&'a str, &'a RunnerSession>,
    sessions_by_thread_room: BTreeMap<i64, &'a RunnerSession>,
    sessions_by_task: BTreeMap<i64, &'a RunnerSession>,
    sessions_by_room: BTreeMap<i64, &'a RunnerSession>,
    parent_of: BTreeMap<i64, i64>,
    space_of: BTreeMap<i64, i64>,
}

/// Enriches `rows` in place with live turn state, canonical thread metadata, resolved execution
/// device/workspace labels, normalized `provider_driver`, PR metadata, and `settled` state.
///
/// Existing `needs`, `ask`, and `ask_id` values populated earlier (for example by
/// `room_asks::fill`) are preserved.
pub(crate) async fn enrich_room_rows(rows: &mut [RoomRow], ctx: &RoomMetaContext<'_>) {
    if rows.is_empty() {
        return;
    }

    let huts_vec = match ctx.room_targets.hut_statuses().await {
        Ok(list) => list,
        Err(error) => {
            tracing::debug!(%error, "room_meta: failed to read runner hut statuses");
            Vec::new()
        }
    };
    let looks = ctx.runners.looks();
    let sessions = match ctx.runners.sessions(Filter::default()).await {
        Ok(list) => list,
        Err(error) => {
            tracing::debug!(%error, "room_meta: failed to read runner sessions");
            Vec::new()
        }
    };

    let space_targets = load_space_targets(rows, ctx.room_targets).await;
    let room_pins = load_room_pins(rows, ctx.room_targets).await;
    let huts: BTreeMap<String, HutStatus> = huts_vec
        .into_iter()
        .map(|hut| (hut.machine.clone(), hut))
        .collect();
    let machine_places = collect_machine_places(
        &huts,
        &space_targets,
        &room_pins,
        &sessions,
        ctx.room_overrides,
        ctx.runners,
    );

    let data = EnrichmentData {
        huts,
        looks,
        sessions,
        space_targets,
        room_pins,
        machine_places,
    };

    enrich_room_rows_with_data(
        rows,
        ctx.live,
        ctx.threads,
        ctx.room_overrides,
        ctx.default_provider_driver,
        ctx.now,
        &data,
    );
}

async fn load_space_targets(
    rows: &[RoomRow],
    room_targets: &RoomTargetService,
) -> BTreeMap<i64, Pinned> {
    let unique_spaces: BTreeSet<i64> = rows.iter().filter_map(|row| row.space).collect();
    let mut space_targets = BTreeMap::new();
    for space_id in unique_spaces {
        match room_targets
            .saved_space_target(SpaceId::new(space_id))
            .await
        {
            Ok(Some(pinned)) => {
                space_targets.insert(space_id, pinned);
            }
            Ok(None) => {}
            Err(error) => {
                tracing::debug!(space_id, %error, "room_meta: failed to read space target");
            }
        }
    }
    space_targets
}

async fn load_room_pins(
    rows: &[RoomRow],
    room_targets: &RoomTargetService,
) -> BTreeMap<i64, Pinned> {
    // RoomTargetService does not yet expose a single batch `list_prefix("roomTarget:")` query,
    // so read each non-Main, non-direct room's saved target once and resolve parent-chain
    // inheritance purely in memory below.
    let mut room_pins = BTreeMap::new();
    for row in rows {
        if row.is_main() || row.kind.as_deref() == Some("direct") {
            continue;
        }
        let room_id = row.id.get();
        if room_pins.contains_key(&room_id) {
            continue;
        }
        match room_targets.saved_target(CoreRoomId::new(room_id)).await {
            Ok(RoomTarget::Pinned(pinned)) => {
                room_pins.insert(
                    room_id,
                    Pinned {
                        machine: pinned.machine.as_str().to_owned(),
                        cwd: pinned.cwd,
                        worktree: pinned.worktree,
                    },
                );
            }
            Ok(RoomTarget::Auto) => {}
            Err(error) => {
                tracing::debug!(room_id, %error, "room_meta: failed to read room target");
            }
        }
    }
    room_pins
}

fn collect_machine_places(
    huts: &BTreeMap<String, HutStatus>,
    space_targets: &BTreeMap<i64, Pinned>,
    room_pins: &BTreeMap<i64, Pinned>,
    sessions: &[RunnerSession],
    room_overrides: &BTreeMap<CoreRoomId, RoomComputeOverride>,
    runners: &RunnerService,
) -> BTreeMap<String, String> {
    let mut machine_places = BTreeMap::new();
    for pinned in space_targets.values().chain(room_pins.values()) {
        if !huts.contains_key(&pinned.machine) && !machine_places.contains_key(&pinned.machine) {
            machine_places.insert(pinned.machine.clone(), runners.place(&pinned.machine));
        }
    }
    for session in sessions {
        let machine = session.machine.as_str();
        if !huts.contains_key(machine) && !machine_places.contains_key(machine) {
            let place = if session.place.is_empty() {
                runners.place(machine)
            } else {
                session.place.clone()
            };
            machine_places.insert(machine.to_owned(), place);
        }
    }
    for ov in room_overrides.values() {
        let device = ov.target.device.as_str();
        if !device.is_empty()
            && device != "server"
            && !huts.contains_key(device)
            && !machine_places.contains_key(device)
        {
            machine_places.insert(device.to_owned(), runners.place(device));
        }
    }
    machine_places
}

/// Pure enrichment pass over `rows` given already-fetched [`EnrichmentData`].
fn enrich_room_rows_with_data(
    rows: &mut [RoomRow],
    live_hub: &LiveHub,
    threads: &[ThreadSummary],
    room_overrides: &BTreeMap<CoreRoomId, RoomComputeOverride>,
    default_provider_driver: Option<&str>,
    now: Timestamp,
    data: &EnrichmentData,
) {
    let lookups = build_lookups(rows, threads, &data.sessions);

    for row in rows {
        let room_id = row.id.get();
        let thread = lookups.threads_by_id.get(&room_id).copied();
        let session = match_session(row, thread, &lookups);
        let room_override = room_overrides.get(&CoreRoomId::new(room_id));

        apply_live_state(row, live_hub, session);
        apply_thread_projection(row, thread, session);
        apply_device_and_workspace(row, thread, session, room_override, &lookups, data, now);
        apply_provider_driver(row, thread, session, room_override, default_provider_driver);
        apply_pr_metadata(row, thread, session);
    }
}

fn build_lookups<'a>(
    rows: &[RoomRow],
    threads: &'a [ThreadSummary],
    sessions: &'a [RunnerSession],
) -> RowLookups<'a> {
    let threads_by_id: BTreeMap<i64, &'a ThreadSummary> = threads
        .iter()
        .map(|thread| (thread.id.get(), thread))
        .collect();

    let mut sessions_by_id: BTreeMap<&'a str, &'a RunnerSession> = BTreeMap::new();
    let mut sessions_by_thread_room: BTreeMap<i64, &'a RunnerSession> = BTreeMap::new();
    let mut sessions_by_task: BTreeMap<i64, &'a RunnerSession> = BTreeMap::new();
    let mut sessions_by_room: BTreeMap<i64, &'a RunnerSession> = BTreeMap::new();

    // `RunnerService::sessions` returns newest first, so `.entry().or_insert` keeps the latest.
    for session in sessions {
        sessions_by_id.entry(session.id.as_str()).or_insert(session);
        if let Some(thread_room) = session.thread_room {
            sessions_by_thread_room
                .entry(thread_room.get())
                .or_insert(session);
        }
        for task in &session.tasks {
            sessions_by_task.entry(task.get()).or_insert(session);
        }
        if !session.room.is_main() {
            sessions_by_room
                .entry(session.room.get())
                .or_insert(session);
        }
    }

    let mut parent_of = BTreeMap::new();
    let mut space_of = BTreeMap::new();
    for row in rows {
        let id = row.id.get();
        if let Some(parent) = row.parent {
            parent_of.insert(id, parent.get());
        }
        if let Some(space) = row.space {
            space_of.insert(id, space);
        }
    }

    RowLookups {
        threads_by_id,
        sessions_by_id,
        sessions_by_thread_room,
        sessions_by_task,
        sessions_by_room,
        parent_of,
        space_of,
    }
}

fn match_session<'a>(
    row: &RoomRow,
    thread: Option<&ThreadSummary>,
    lookups: &RowLookups<'a>,
) -> Option<&'a RunnerSession> {
    if let Some(exec_id) = thread
        .and_then(|t| t.execution.as_ref())
        .and_then(|exec| exec.session_id.as_ref())
        && let Some(session) = lookups.sessions_by_id.get(exec_id.as_str())
    {
        return Some(*session);
    }
    if let Some(session) = lookups.sessions_by_thread_room.get(&row.id.get()) {
        return Some(*session);
    }
    if let Some(task) = row.task
        && let Some(session) = lookups.sessions_by_task.get(&task.get())
    {
        return Some(*session);
    }
    if !row.is_main()
        && let Some(session) = lookups.sessions_by_room.get(&row.id.get())
    {
        return Some(*session);
    }
    None
}

fn apply_live_state(row: &mut RoomRow, live_hub: &LiveHub, session: Option<&RunnerSession>) {
    let core_room_id = CoreRoomId::new(row.id.get());
    let live = live_hub.now(core_room_id);
    let working: Vec<String> = live
        .iter()
        .chain(live_hub.lanes(core_room_id).iter())
        .filter_map(|entry| entry.agent_id.clone())
        .collect();
    let live_busy = live.is_some() || !working.is_empty();
    row.busy = row.busy || live_busy;
    if let Some(doing) = live.and_then(|entry| entry.doing) {
        row.doing = Some(doing);
    }
    if !working.is_empty() {
        row.working = working;
    }
    if let Some(sess) = session
        && sess.is_running()
    {
        row.busy = true;
        if row.doing.is_none() {
            row.doing = non_empty(sess.doing.as_deref());
        }
    }
}

fn apply_thread_projection(
    row: &mut RoomRow,
    thread: Option<&ThreadSummary>,
    session: Option<&RunnerSession>,
) {
    if let Some(thread) = thread {
        if let Some(agent_id) = thread.assignee_agent_id.as_ref() {
            if thread.assignee_kind != Some(ThreadAssigneeKind::Human) {
                row.assigned_agent_id = Some(agent_id.clone());
            }
        } else if row.assigned_agent_id.is_none()
            && thread.assignee_kind != Some(ThreadAssigneeKind::Human)
        {
            row.assigned_agent_id = single_non_main_dm_bot(row);
        }

        if thread.status == ThreadStatus::NeedsYou {
            row.needs = row.needs.max(1);
            if row.ask.is_none() {
                row.ask = thread_ask_line(thread);
            }
        }
    } else if row.assigned_agent_id.is_none() {
        row.assigned_agent_id = single_non_main_dm_bot(row);
    }

    if let Some(sess) = session {
        let question = non_empty(sess.question.as_deref());
        if question.is_some() || sess.is_waiting() {
            row.needs = row.needs.max(1);
            if row.ask.is_none() {
                row.ask = question.or_else(|| non_empty(sess.ask.as_deref()));
            }
        }
    }

    row.settled = row.status == ProjectStatus::Archived
        || thread
            .is_some_and(|t| t.status == ThreadStatus::Done || t.status == ThreadStatus::Archived);
}

fn single_non_main_dm_bot(row: &RoomRow) -> Option<ConfiguredAgentId> {
    if row.kind.as_deref() != Some("direct") {
        return None;
    }
    let agents = row.agents.as_deref()?;
    let mut non_main = agents
        .iter()
        .filter(|entry| !entry.agent.is_empty() && entry.agent != ConfiguredAgentId::MAIN);
    let first = non_main.next()?;
    if non_main.next().is_some() {
        return None;
    }
    Some(ConfiguredAgentId::new(first.agent.as_str()))
}

fn thread_ask_line(thread: &ThreadSummary) -> Option<String> {
    thread
        .work
        .as_ref()
        .and_then(|work| non_empty(work.action.as_deref()))
        .or_else(|| {
            thread
                .work
                .as_ref()
                .and_then(|work| work.decision.as_ref())
                .and_then(|decision| non_empty(Some(decision.question.as_str())))
        })
        .or_else(|| {
            thread
                .work_item
                .as_ref()
                .and_then(|wi| non_empty(wi.needs_decision_reason.as_deref()))
        })
        .or_else(|| non_empty(Some(thread.status_summary.as_str())))
        .or_else(|| {
            (thread.activity == ExecutionActivity::WaitingInput)
                .then(|| "Waiting for your reply".to_owned())
        })
}

fn apply_device_and_workspace(
    row: &mut RoomRow,
    thread: Option<&ThreadSummary>,
    session: Option<&RunnerSession>,
    room_override: Option<&RoomComputeOverride>,
    lookups: &RowLookups<'_>,
    data: &EnrichmentData,
    now: Timestamp,
) {
    let pinned = if row.is_main() {
        None
    } else {
        resolve_pinned_in_memory(row, lookups, data)
    };

    if let Some(pin) = pinned {
        apply_machine_status(row, &pin.machine, data, now);
        row.project_name = short_project_name(&pin.cwd);
        row.worktree = pin.worktree;
    } else if let Some(sess) = session {
        apply_machine_status(row, sess.machine.as_str(), data, now);
        row.project_name = sess
            .cwd
            .as_deref()
            .and_then(short_project_name)
            .or_else(|| non_empty(Some(sess.project.as_str())));
    } else if let Some(exec) = thread.and_then(|t| t.execution.as_ref())
        && !exec.worker
        && let Some(machine) = exec.machine.as_ref()
    {
        apply_machine_status(row, machine.as_str(), data, now);
        if row.device_name.as_deref() == Some(machine.as_str())
            && let Some(place) = non_empty(exec.place.as_deref())
        {
            row.device_name = Some(place);
        }
    } else {
        row.device_name = Some("Cloud".to_owned());
        row.device_online = Some(true);
        row.device_last_seen = None;
        row.device_is_cloud = true;
    }

    if let Some(ov) = room_override
        && !ov.target.device.is_empty()
        && ov.target.device != "server"
        && (row.device_is_cloud || row.device_name.is_none())
    {
        apply_machine_status(row, &ov.target.device, data, now);
    }

    if let Some(sess) = session {
        if let Some(branch) = non_empty(sess.branch.as_deref()) {
            row.branch = Some(branch);
        }
        if let Some(cwd_name) = sess.cwd.as_deref().and_then(short_project_name) {
            row.project_name = Some(cwd_name);
        } else if row.project_name.is_none() {
            row.project_name = non_empty(Some(sess.project.as_str()));
        }
    }
}

fn resolve_pinned_in_memory<'a>(
    row: &RoomRow,
    lookups: &RowLookups<'_>,
    data: &'a EnrichmentData,
) -> Option<&'a Pinned> {
    let is_direct = row.kind.as_deref() == Some("direct");
    let room_id = row.id.get();

    if !is_direct && let Some(pin) = data.room_pins.get(&room_id) {
        return Some(pin);
    }

    let mut visited = HashSet::new();
    visited.insert(room_id);
    let mut current = lookups.parent_of.get(&room_id).copied();
    let mut fallback_space = row.space;

    for _ in 0..=MAX_TREE_DEPTH {
        let Some(ancestor) = current else {
            break;
        };
        if !visited.insert(ancestor) {
            break;
        }
        if fallback_space.is_none() {
            fallback_space = lookups.space_of.get(&ancestor).copied();
        }
        if ancestor == CoreRoomId::MAIN.get() {
            break;
        }
        if let Some(pin) = data.room_pins.get(&ancestor) {
            return Some(pin);
        }
        current = lookups.parent_of.get(&ancestor).copied();
    }

    let space_id = fallback_space?;
    data.space_targets.get(&space_id)
}

fn apply_machine_status(row: &mut RoomRow, machine: &str, data: &EnrichmentData, now: Timestamp) {
    let hut = data.huts.get(machine);
    let display = hut.map_or_else(
        || {
            data.machine_places
                .get(machine)
                .cloned()
                .unwrap_or_else(|| machine.to_owned())
        },
        |entry| entry.label.clone(),
    );
    let online = hut.is_some_and(|entry| entry.is_online(now));
    let last_seen = hut
        .and_then(|entry| entry.last_sample_at)
        .or_else(|| data.looks.get(machine).and_then(|look| look.at))
        .map(timestamp_to_api);

    row.device_name = Some(display);
    row.device_online = Some(online);
    row.device_last_seen = if online { None } else { last_seen };
    row.device_is_cloud = false;
}

fn provider_driver_from_override(ov: &RoomComputeOverride) -> Option<&'static str> {
    let inst = ov.target.instance_id.trim().to_ascii_lowercase();
    if inst == "openrouter" || inst.starts_with("openrouter/") || inst.starts_with("openrouter-") {
        return Some("openrouter");
    }
    if inst == "ollama" || inst.starts_with("ollama/") || inst.starts_with("ollama-") {
        return Some("ollama");
    }
    normalize_provider_driver(&ov.target.model)
        .or_else(|| normalize_provider_driver(&ov.target.instance_id))
        .or(match ov.target.driver {
            opensecond_core::compute::DriverKind::Claude => Some("claude"),
            opensecond_core::compute::DriverKind::Codex => Some("openai"),
            opensecond_core::compute::DriverKind::Acp => Some("gemini"),
            opensecond_core::compute::DriverKind::OpenCode
            | opensecond_core::compute::DriverKind::Http => None,
        })
}

fn apply_provider_driver(
    row: &mut RoomRow,
    thread: Option<&ThreadSummary>,
    session: Option<&RunnerSession>,
    room_override: Option<&RoomComputeOverride>,
    default_provider_driver: Option<&str>,
) {
    let resolved = room_override
        .and_then(provider_driver_from_override)
        .or_else(|| {
            session
                .and_then(|sess| sess.model.as_deref())
                .and_then(normalize_provider_driver)
        })
        .or_else(|| {
            thread
                .and_then(|t| t.work.as_ref())
                .and_then(|work| work.model.as_deref())
                .and_then(normalize_provider_driver)
        })
        .or_else(|| default_provider_driver.and_then(normalize_provider_driver));

    if let Some(driver) = resolved {
        row.provider_driver = Some(driver.to_owned());
    }
}

fn apply_pr_metadata(
    row: &mut RoomRow,
    thread: Option<&ThreadSummary>,
    session: Option<&RunnerSession>,
) {
    if row.pr_number.is_some() {
        return;
    }

    let mut found: Option<(u64, Option<&'static str>)> = None;

    if let Some(work_item) = thread.and_then(|t| t.work_item.as_ref()) {
        if let Some(next_missing) = work_item.proof_summary.next_missing_proof.as_deref() {
            found = extract_pr_from_text(next_missing);
        }
        if found.is_none() {
            found = extract_pr_from_text(&work_item.status_line);
        }
    }

    if found.is_none()
        && let Some(thread) = thread
    {
        found = extract_pr_from_text(&thread.status_summary)
            .or_else(|| extract_pr_from_text(&thread.title));
    }

    if found.is_none()
        && let Some(sess) = session
    {
        found = sess
            .branch
            .as_deref()
            .and_then(extract_pr_from_text)
            .or_else(|| extract_pr_from_text(&sess.title));
    }

    let Some((number, mut state)) = found else {
        return;
    };

    if state.is_none() {
        if let Some(work_item) = thread.and_then(|t| t.work_item.as_ref()) {
            state = infer_pr_state(&work_item.status_line);
            if state.is_none() && work_item.stage == WorkStatus::InReview {
                state = Some("open");
            }
        }
        if state.is_none()
            && let Some(thread) = thread
        {
            state = infer_pr_state(&thread.status_summary);
        }
    }

    row.pr_number = Some(number);
    if row.pr_state.is_none() {
        row.pr_state = state.map(str::to_owned);
    }
}

/// Returns the short folder basename from a Unix, tilde, or Windows working directory path.
#[must_use]
pub(crate) fn short_project_name(cwd: &str) -> Option<String> {
    let last = folder_last_part(cwd);
    if last.is_empty() || last == "~" {
        None
    } else {
        Some(last.to_owned())
    }
}

/// Normalizes a provider driver slug or model identifier to its canonical lowercase family slug:
/// `"claude"`, `"openai"`, `"gemini"`, `"openrouter"`, or `"ollama"`.
#[must_use]
pub(crate) fn normalize_provider_driver(raw: &str) -> Option<&'static str> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    if normalized == "openrouter" || normalized.starts_with("openrouter/") {
        return Some("openrouter");
    }
    if normalized == "ollama"
        || normalized.starts_with("ollama/")
        || normalized.starts_with("ollama:")
    {
        return Some("ollama");
    }
    if matches!(
        normalized.as_str(),
        "gemini" | "google" | "antigravity" | "acp"
    ) || normalized.contains("gemini")
    {
        return Some("gemini");
    }
    if matches!(
        normalized.as_str(),
        "claude" | "anthropic" | "anthropic-compatible"
    ) || normalized.contains("claude")
        || normalized.contains("sonnet")
        || normalized.contains("opus")
        || normalized.contains("haiku")
    {
        return Some("claude");
    }
    if matches!(
        normalized.as_str(),
        "openai" | "openai-compatible" | "codex"
    ) || normalized.starts_with("gpt")
        || normalized.starts_with("o1")
        || normalized.starts_with("o3")
        || normalized.starts_with("o4")
        || normalized.starts_with("chatgpt")
    {
        return Some("openai");
    }
    None
}

/// Extracts a pull request number and optional state (`"open"`, `"merged"`, `"closed"`) from
/// structured status lines, titles, URLs, or branch names.
#[must_use]
pub(crate) fn extract_pr_from_text(text: &str) -> Option<(u64, Option<&'static str>)> {
    let number = extract_pull_path_number(text).or_else(|| extract_hash_pr_number(text))?;
    let state = infer_pr_state(text);
    Some((number, state))
}

fn extract_pull_path_number(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    let needle = b"pull/";
    let mut i = 0;
    while i + needle.len() < bytes.len() {
        let Some(slice) = bytes.get(i..i + needle.len()) else {
            break;
        };
        if slice.eq_ignore_ascii_case(needle) {
            let valid_before =
                i == 0 || bytes.get(i - 1).is_some_and(|b| !b.is_ascii_alphanumeric());
            if valid_before && let Some(num) = parse_leading_pr_number(&bytes[i + needle.len()..]) {
                return Some(num);
            }
        }
        i += 1;
    }
    None
}

fn extract_hash_pr_number(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    for (idx, &byte) in bytes.iter().enumerate() {
        if byte != b'#' {
            continue;
        }
        let prefix = &bytes[..idx];
        let valid_before = idx == 0
            || prefix
                .last()
                .is_some_and(|prev| !prev.is_ascii_alphanumeric())
            || ends_with_ascii_ci(prefix, b"pr")
            || prefix_has_github_ref(prefix);
        if valid_before && let Some(num) = parse_leading_pr_number(&bytes[idx + 1..]) {
            return Some(num);
        }
    }
    None
}

fn parse_leading_pr_number(rest: &[u8]) -> Option<u64> {
    let end = rest
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    if let Some(&after) = rest.get(end)
        && after.is_ascii_alphanumeric()
    {
        return None;
    }
    let digits = std::str::from_utf8(&rest[..end]).ok()?;
    let value = digits.parse::<u64>().ok()?;
    (value > 0).then_some(value)
}

fn ends_with_ascii_ci(bytes: &[u8], suffix: &[u8]) -> bool {
    let Some(start) = bytes.len().checked_sub(suffix.len()) else {
        return false;
    };
    let tail = &bytes[start..];
    tail.eq_ignore_ascii_case(suffix)
        && (start == 0
            || bytes
                .get(start - 1)
                .is_some_and(|prev| !prev.is_ascii_alphanumeric()))
}

fn prefix_has_github_ref(prefix: &[u8]) -> bool {
    let token_start = prefix
        .iter()
        .rposition(u8::is_ascii_whitespace)
        .map_or(0, |pos| pos + 1);
    let token = &prefix[token_start..];
    token.len() > 7 && token[..7].eq_ignore_ascii_case(b"github:") && token.contains(&b'/')
}

fn infer_pr_state(text: &str) -> Option<&'static str> {
    if contains_ascii_phrase(text, b"merged") {
        Some("merged")
    } else if contains_ascii_phrase(text, b"closed") {
        Some("closed")
    } else if contains_ascii_phrase(text, b"draft")
        || contains_ascii_phrase(text, b"in review")
        || contains_ascii_phrase(text, b"in_review")
        || contains_ascii_phrase(text, b"open")
    {
        Some("open")
    } else {
        None
    }
}

fn contains_ascii_phrase(text: &str, phrase: &[u8]) -> bool {
    let bytes = text.as_bytes();
    if phrase.is_empty() || phrase.len() > bytes.len() {
        return false;
    }
    let last_start = bytes.len() - phrase.len();
    for i in 0..=last_start {
        let Some(window) = bytes.get(i..i + phrase.len()) else {
            break;
        };
        if !window.eq_ignore_ascii_case(phrase) {
            continue;
        }
        let ok_before = i == 0
            || bytes
                .get(i - 1)
                .is_some_and(|b| !b.is_ascii_alphanumeric() && *b != b'_');
        let ok_after = i + phrase.len() == bytes.len()
            || bytes
                .get(i + phrase.len())
                .is_some_and(|b| !b.is_ascii_alphanumeric() && *b != b'_');
        if ok_before && ok_after {
            return true;
        }
    }
    false
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;
    use opensecond_api::execution::{
        AttentionSurface, SuperviseWorkState, ThreadGroup, ThreadState,
    };
    use opensecond_api::ids::{MachineId, RoomId, SessionId, TaskId};
    use opensecond_api::scopes::ScopeAgent;
    use opensecond_api::time::Timestamp as ApiTimestamp;

    use super::*;
    use crate::services::live::LiveAgent;

    fn ts(offset_secs: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + offset_secs).unwrap_or(Timestamp::UNIX_EPOCH)
    }

    fn sample_row(id: i64) -> RoomRow {
        RoomRow {
            id: RoomId::new(id),
            name: format!("Room {id}"),
            project: None,
            goal: None,
            active: true,
            status: ProjectStatus::Active,
            paused_until: None,
            unread: 0,
            needs: 0,
            ask: None,
            ask_id: None,
            busy: false,
            doing: None,
            working: Vec::new(),
            last: None,
            last_at: None,
            last_mine: false,
            last_id: None,
            parent: None,
            task: None,
            anchor: None,
            notifications: None,
            space: Some(1),
            visibility: Some("private".to_owned()),
            kind: Some("bounded".to_owned()),
            starred: Some(false),
            agents: None,
            external_connections: None,
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
            can_report: false,
            assigned_agent_id: None,
            provider_driver: None,
            project_name: None,
            device_name: None,
            device_online: None,
            device_last_seen: None,
            device_is_cloud: false,
            branch: None,
            worktree: false,
            diff_added: None,
            diff_removed: None,
            diff_files: None,
            pr_number: None,
            pr_state: None,
            settled: false,
        }
    }

    fn sample_thread(id: i64, title: &str, status: ThreadStatus) -> ThreadSummary {
        let at = timestamp_to_api(ts(0));
        ThreadSummary {
            id: RoomId::new(id),
            handle: format!("thread-{id}"),
            title: title.to_owned(),
            space_id: 1,
            channel_id: RoomId::new(1),
            parent_thread_id: None,
            anchor_message_id: None,
            anchor_preview: None,
            status,
            activity: ExecutionActivity::Idle,
            work_state: Some(SuperviseWorkState::Working),
            thread_group: ThreadGroup::Idle,
            thread_state: ThreadState::Ready,
            surface: AttentionSurface::HomeDirect,
            drawer_lead: None,
            status_label: "Open".to_owned(),
            status_summary: String::new(),
            phase: None,
            agent_id: None,
            assignee_kind: None,
            assignee_agent_id: None,
            fence_token: None,
            pinned: false,
            unread: 0,
            replies: 0,
            last_message: None,
            last_at: None,
            created_at: at.clone(),
            updated_at: at,
            work: None,
            execution: None,
            work_item: None,
        }
    }

    fn sample_session(id: &str, machine: &str, room_id: i64) -> RunnerSession {
        RunnerSession {
            id: SessionId::new(id),
            machine: MachineId::new(machine),
            title: "Fix auth".to_owned(),
            project: "fallback-proj".to_owned(),
            status: "running".to_owned(),
            updated_at: timestamp_to_api(ts(0)),
            place: "Laptop".to_owned(),
            doing: Some("Editing middleware".to_owned()),
            account: None,
            account_name: None,
            ask: None,
            last: None,
            direct: true,
            model: Some("claude-opus-4-6".to_owned()),
            cwd: Some("~/code/billing-api/".to_owned()),
            branch: Some("feat/auth-refresh".to_owned()),
            status_line: None,
            since: Some(timestamp_to_api(ts(-30))),
            effort: None,
            question: None,
            tasks: Vec::new(),
            room: RoomId::new(room_id),
            thread_room: Some(RoomId::new(room_id)),
        }
    }

    fn hut(machine: &str, label: &str, connected: bool, sample_at: Option<Timestamp>) -> HutStatus {
        HutStatus {
            machine: machine.to_owned(),
            label: label.to_owned(),
            connected,
            has_address: false,
            address_reachable: false,
            last_sample_at: sample_at,
            acp: false,
        }
    }

    #[test]
    fn short_project_name_extracts_folder_basename() {
        assert_eq!(
            short_project_name("~/src/calico-billing/").as_deref(),
            Some("calico-billing")
        );
        assert_eq!(
            short_project_name("C:\\repos\\web-app\\").as_deref(),
            Some("web-app")
        );
        assert_eq!(short_project_name("/"), None);
        assert_eq!(short_project_name("~"), None);
        assert_eq!(short_project_name("   "), None);
    }

    #[test]
    fn normalize_provider_driver_maps_known_families() {
        assert_eq!(normalize_provider_driver("claude"), Some("claude"));
        assert_eq!(normalize_provider_driver("Anthropic"), Some("claude"));
        assert_eq!(normalize_provider_driver("claude-opus-4-6"), Some("claude"));
        assert_eq!(normalize_provider_driver("openai"), Some("openai"));
        assert_eq!(normalize_provider_driver("gpt-5.4"), Some("openai"));
        assert_eq!(normalize_provider_driver("codex"), Some("openai"));
        assert_eq!(normalize_provider_driver("gemini"), Some("gemini"));
        assert_eq!(normalize_provider_driver("google"), Some("gemini"));
        assert_eq!(normalize_provider_driver("acp"), Some("gemini"));
        assert_eq!(normalize_provider_driver("openrouter"), Some("openrouter"));
        assert_eq!(
            normalize_provider_driver("openrouter/anthropic/claude-sonnet-4"),
            Some("openrouter")
        );
        assert_eq!(normalize_provider_driver("ollama"), Some("ollama"));
        assert_eq!(normalize_provider_driver("ollama/llama3"), Some("ollama"));
        assert_eq!(normalize_provider_driver("custom-local"), None);
        assert_eq!(normalize_provider_driver(""), None);
    }

    #[test]
    fn extract_pr_from_text_handles_common_formats_and_boundaries() {
        assert_eq!(
            extract_pr_from_text("Fix login bug (#412)"),
            Some((412, None))
        );
        assert_eq!(
            extract_pr_from_text("PR #412 merged"),
            Some((412, Some("merged")))
        );
        assert_eq!(
            extract_pr_from_text("github:owner/repo#88 closed"),
            Some((88, Some("closed")))
        );
        assert_eq!(
            extract_pr_from_text("https://github.com/org/repo/pull/99 open"),
            Some((99, Some("open")))
        );
        assert_eq!(extract_pr_from_text("PR#7 draft"), Some((7, Some("open"))));
        assert_eq!(extract_pr_from_text("color #123abc"), None);
        assert_eq!(extract_pr_from_text("unmerged #10"), Some((10, None)));
        assert_eq!(extract_pr_from_text("reopened #11"), Some((11, None)));
    }

    #[test]
    fn enrich_direct_coding_thread_populates_device_workspace_driver_and_pr() {
        let now = ts(120);
        let live_hub = LiveHub::default();
        let _turn = live_hub.begin_turn_as(
            CoreRoomId::new(10),
            ApiTimestamp::new("2026-12-31T10:00:00Z"),
            Some("Running tests".to_owned()),
            Some(&LiveAgent::new("main", None)),
        );
        let _lane = live_hub.begin_lane_turn(
            CoreRoomId::new(10),
            &LiveAgent::new("reviewer", None),
            ApiTimestamp::new("2026-12-31T10:00:05Z"),
            None,
        );

        let mut rows = vec![sample_row(10)];
        let mut thread =
            sample_thread(10, "Ship auth refresh PR #412 merged", ThreadStatus::Active);
        thread.assignee_kind = Some(ThreadAssigneeKind::Human);

        let data = EnrichmentData {
            huts: BTreeMap::from([("mac".to_owned(), hut("mac", "MacBook", true, Some(now)))]),
            sessions: vec![sample_session("r-1a2b3c4d", "mac", 10)],
            room_pins: BTreeMap::from([(
                10,
                Pinned {
                    machine: "mac".to_owned(),
                    cwd: "~/code/billing-api".to_owned(),
                    worktree: true,
                },
            )]),
            ..EnrichmentData::default()
        };

        enrich_room_rows_with_data(
            &mut rows,
            &live_hub,
            &[thread],
            &BTreeMap::new(),
            Some("openai"),
            now,
            &data,
        );

        let row = &rows[0];
        assert!(row.busy);
        assert_eq!(row.doing.as_deref(), Some("Running tests"));
        assert_eq!(row.working, vec!["main", "reviewer"]);
        assert_eq!(row.assigned_agent_id, None);
        assert_eq!(row.provider_driver.as_deref(), Some("claude"));
        assert_eq!(row.device_name.as_deref(), Some("MacBook"));
        assert_eq!(row.device_online, Some(true));
        assert_eq!(row.device_last_seen, None);
        assert!(!row.device_is_cloud);
        assert_eq!(row.project_name.as_deref(), Some("billing-api"));
        assert_eq!(row.branch.as_deref(), Some("feat/auth-refresh"));
        assert!(row.worktree);
        assert_eq!(row.pr_number, Some(412));
        assert_eq!(row.pr_state.as_deref(), Some("merged"));
        assert!(!row.settled);
    }

    #[test]
    fn enrich_bot_owned_thread_sets_assigned_agent_id() {
        let now = ts(120);
        let live_hub = LiveHub::default();

        let assigned_row = sample_row(20);
        let mut assigned_thread = sample_thread(20, "Weekly digest", ThreadStatus::Active);
        assigned_thread.assignee_kind = Some(ThreadAssigneeKind::Agent);
        assigned_thread.assignee_agent_id = Some(ConfiguredAgentId::new("digest-bot"));

        let mut dm_row = sample_row(21);
        dm_row.kind = Some("direct".to_owned());
        dm_row.agents = Some(vec![ScopeAgent {
            agent: "researcher".to_owned(),
            name: Some("Researcher".to_owned()),
            mode: "active".to_owned(),
            is_lead: None,
            lane_policy: "per_channel".to_owned(),
            role: "member".to_owned(),
            share_past_messages: None,
            is_guest: None,
            home_space: None,
            home_space_name: None,
            joined_at: None,
            principal_kind: None,
        }]);

        let mut rows = vec![assigned_row, dm_row];
        enrich_room_rows_with_data(
            &mut rows,
            &live_hub,
            &[assigned_thread],
            &BTreeMap::new(),
            Some("openai"),
            now,
            &EnrichmentData::default(),
        );

        assert_eq!(
            rows[0]
                .assigned_agent_id
                .as_ref()
                .map(ConfiguredAgentId::as_str),
            Some("digest-bot")
        );
        assert_eq!(
            rows[1]
                .assigned_agent_id
                .as_ref()
                .map(ConfiguredAgentId::as_str),
            Some("researcher")
        );
    }

    #[test]
    fn enrich_offline_device_reports_offline_and_last_seen() {
        let now = ts(300);
        let last_seen = now - SignedDuration::from_mins(10);
        let live_hub = LiveHub::default();

        let mut rows = vec![sample_row(30)];
        let data = EnrichmentData {
            huts: BTreeMap::from([(
                "office".to_owned(),
                hut("office", "Office PC", false, Some(last_seen)),
            )]),
            room_pins: BTreeMap::from([(
                30,
                Pinned {
                    machine: "office".to_owned(),
                    cwd: "/srv/app".to_owned(),
                    worktree: false,
                },
            )]),
            ..EnrichmentData::default()
        };

        enrich_room_rows_with_data(
            &mut rows,
            &live_hub,
            &[],
            &BTreeMap::new(),
            None,
            now,
            &data,
        );

        let row = &rows[0];
        assert_eq!(row.device_name.as_deref(), Some("Office PC"));
        assert_eq!(row.device_online, Some(false));
        assert_eq!(row.device_last_seen, Some(timestamp_to_api(last_seen)));
        assert!(!row.device_is_cloud);
        assert_eq!(row.project_name.as_deref(), Some("app"));
        assert!(!row.worktree);
    }

    #[test]
    fn enrich_cloud_fallback_and_settled_states_and_preserves_existing_asks() {
        let now = ts(120);
        let live_hub = LiveHub::default();

        let mut cloud_row = sample_row(40);
        cloud_row.needs = 2;
        cloud_row.ask = Some("Existing ask".to_owned());
        cloud_row.ask_id = Some(TaskId::new(99));

        let needs_row = sample_row(41);
        let mut needs_thread = sample_thread(41, "Approve deploy", ThreadStatus::NeedsYou);
        needs_thread.status_summary = "Waiting for approval".to_owned();

        let done_row = sample_row(42);
        let done_thread = sample_thread(42, "Finished job", ThreadStatus::Done);

        let mut archived_row = sample_row(43);
        archived_row.status = ProjectStatus::Archived;
        archived_row.active = false;

        let mut rows = vec![cloud_row, needs_row, done_row, archived_row];
        enrich_room_rows_with_data(
            &mut rows,
            &live_hub,
            &[needs_thread, done_thread],
            &BTreeMap::new(),
            Some("gemini"),
            now,
            &EnrichmentData::default(),
        );

        assert_eq!(rows[0].device_name.as_deref(), Some("Cloud"));
        assert_eq!(rows[0].device_online, Some(true));
        assert_eq!(rows[0].device_last_seen, None);
        assert!(rows[0].device_is_cloud);
        assert_eq!(rows[0].provider_driver.as_deref(), Some("gemini"));
        assert_eq!(rows[0].needs, 2);
        assert_eq!(rows[0].ask.as_deref(), Some("Existing ask"));
        assert_eq!(rows[0].ask_id, Some(TaskId::new(99)));
        assert!(!rows[0].settled);

        assert_eq!(rows[1].needs, 1);
        assert_eq!(rows[1].ask.as_deref(), Some("Waiting for approval"));
        assert!(!rows[1].settled);

        assert!(rows[2].settled);
        assert!(rows[3].settled);
    }

    #[test]
    fn enrich_inherits_parent_pin_without_extra_queries() {
        let now = ts(120);
        let live_hub = LiveHub::default();

        let parent = sample_row(50);
        let mut child = sample_row(51);
        child.parent = Some(RoomId::new(50));

        let data = EnrichmentData {
            huts: BTreeMap::from([("mac".to_owned(), hut("mac", "MacBook", true, Some(now)))]),
            room_pins: BTreeMap::from([(
                50,
                Pinned {
                    machine: "mac".to_owned(),
                    cwd: "~/repos/parent-app".to_owned(),
                    worktree: true,
                },
            )]),
            ..EnrichmentData::default()
        };

        let mut rows = vec![parent, child];
        enrich_room_rows_with_data(
            &mut rows,
            &live_hub,
            &[],
            &BTreeMap::new(),
            None,
            now,
            &data,
        );

        assert_eq!(rows[1].device_name.as_deref(), Some("MacBook"));
        assert_eq!(rows[1].project_name.as_deref(), Some("parent-app"));
        assert!(rows[1].worktree);
        assert!(!rows[1].device_is_cloud);
    }

    #[test]
    fn enrich_room_overrides_set_driver_for_ollama_openrouter_and_openai_and_device() {
        use opensecond_core::compute::{ComputeTarget, CostClass, DriverKind};

        let now = ts(120);
        let live_hub = LiveHub::default();

        let make_ov = |id: i64,
                       device: &str,
                       instance_id: &str,
                       driver: DriverKind,
                       model: &str|
         -> (CoreRoomId, RoomComputeOverride) {
            let room_id = CoreRoomId::new(id);
            (
                room_id,
                RoomComputeOverride {
                    room_id,
                    target: ComputeTarget {
                        device: device.to_owned(),
                        instance_id: instance_id.to_owned(),
                        driver,
                        continuation_family: "family".to_owned(),
                        model: model.to_owned(),
                        options: BTreeMap::new(),
                        cost_class: CostClass::IncludedQuota,
                        supports_native_swarm: false,
                        supports_guarded_gate: true,
                    },
                    options: BTreeMap::new(),
                    mode: None,
                    updated_at: Some(now),
                },
            )
        };

        let overrides: BTreeMap<CoreRoomId, RoomComputeOverride> = [
            make_ov(
                60,
                "macbook",
                "ollama",
                DriverKind::Http,
                "qwen2.5-coder:32b",
            ),
            make_ov(
                61,
                "server",
                "openrouter",
                DriverKind::Http,
                "anthropic/claude-sonnet-4",
            ),
            make_ov(
                62,
                "server",
                "codex-work",
                DriverKind::Codex,
                "custom-model",
            ),
        ]
        .into_iter()
        .collect();

        let data = EnrichmentData {
            huts: BTreeMap::from([(
                "macbook".to_owned(),
                hut("macbook", "MacBook Pro", true, Some(now)),
            )]),
            ..EnrichmentData::default()
        };

        let mut rows = vec![sample_row(60), sample_row(61), sample_row(62)];
        enrich_room_rows_with_data(
            &mut rows,
            &live_hub,
            &[],
            &overrides,
            Some("claude"),
            now,
            &data,
        );

        assert_eq!(rows[0].provider_driver.as_deref(), Some("ollama"));
        assert_eq!(rows[0].device_name.as_deref(), Some("MacBook Pro"));
        assert_eq!(rows[0].device_online, Some(true));
        assert!(!rows[0].device_is_cloud);

        assert_eq!(rows[1].provider_driver.as_deref(), Some("openrouter"));
        assert!(rows[1].device_is_cloud);

        assert_eq!(rows[2].provider_driver.as_deref(), Some("openai"));
        assert!(rows[2].device_is_cloud);
    }
}
