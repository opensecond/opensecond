//! Where each room's turns run (ADR 0038): resolving `auto` or pinned hut targets, building
//! header badges and picker pages, rejecting pins on Main/agent/family rooms, and persisting
//! target changes.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use opensecond_api::engine_setup::SetupEngine;
use opensecond_api::room_target::{
    PinnedTarget, RoomTarget, RoomTargetChange, RoomTargetPage, TargetBadge, TargetHut,
    UnavailableModel,
};
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::room_target::{
    HutStatus, Pinned, ResolvedTarget, RoomKind, Target, can_pin, changed_line,
    resolve_with_space_default,
};
#[cfg(test)]
use opensecond_core::tree::RoomTree;
use opensecond_core::{Clock, RoomId, SpaceId};
use opensecond_db::{
    AgentStore, DbError, FamilyStore, MessageStore, RoomStore, SettingStore, SpaceStore, TurnMark,
    hut_unattended_key, room_target_key, space_target_key,
};

use crate::convert::room_to_api;
use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::ember_model::{EmberModels, Provider};
use crate::services::machines::MachineService;
use crate::services::runner_links::RunnerLinks;
use crate::services::runners::RunnerService;
use crate::services::talk::TalkService;

/// Why reading or changing a room's execution target was refused or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RoomTargetError {
    /// The request cannot be applied (`Main`, agent room, family room, unknown hut, or blank cwd).
    #[error("{0}")]
    Refused(String),
    /// The requested room does not exist.
    #[error("no such room")]
    NotFound,
    /// Reading or writing settings failed.
    #[error("database error")]
    Database(#[from] DbError),
}

/// Dependencies needed to construct [`RoomTargetService`].
#[derive(Clone, Debug)]
pub struct RoomTargetParts {
    /// Target settings (`roomTarget:<room>`, `hutUnattended:<machine>`).
    pub settings: SettingStore,
    /// Rooms list and existence checks.
    pub rooms: RoomStore,
    /// Waiting message checks and target-changed chat event lines.
    pub messages: MessageStore,
    /// Configured agents (their own rooms cannot be pinned).
    pub agents: AgentStore,
    /// Family member rooms (cannot be pinned).
    pub family: FamilyStore,
    /// Spaces store (for Space default runner target fallback).
    pub spaces: SpaceStore,
    /// Configured and paired runners, looks, and engine capabilities.
    pub runners: RunnerService,
    /// Live WebSocket connections to runners.
    pub links: RunnerLinks,
    /// Machine telemetry samples.
    pub machines: MachineService,
    /// Catalog of available models.
    pub models: EmberModels,
    /// Scoped execution token registry revoked on target change.
    pub execution_tokens: ExecutionTokenRegistry,
    /// Server clock.
    pub clock: Arc<dyn Clock>,
}

/// Manages room execution targets (`Server` vs runner huts). Cheap to clone.
#[derive(Clone, Debug)]
pub struct RoomTargetService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    parts: RoomTargetParts,
    talk: OnceLock<TalkService>,
    server_once: Mutex<HashSet<RoomId>>,
    handover_needed: Mutex<HashSet<RoomId>>,
}

impl RoomTargetService {
    /// Creates a new service from `parts`.
    #[must_use]
    pub fn new(parts: RoomTargetParts) -> Self {
        Self {
            inner: Arc::new(Inner {
                parts,
                talk: OnceLock::new(),
                server_once: Mutex::default(),
                handover_needed: Mutex::default(),
            }),
        }
    }

    /// Binds [`TalkService`] after construction so target changes can drain waiting messages.
    pub fn use_talk(&self, talk: TalkService) {
        drop(self.inner.talk.set(talk));
    }

    /// Whether `machine` is a configured or paired runner hut.
    #[must_use]
    pub fn has_runner(&self, machine: &str) -> bool {
        self.inner.parts.runners.is_runner(machine)
    }

    /// Reads `room`'s persisted Space id, if present.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn room_space(&self, room: RoomId) -> Result<Option<SpaceId>, DbError> {
        self.inner.parts.rooms.space_of(room).await
    }

    async fn room_chain(&self, room: RoomId) -> Result<(RoomId, Vec<RoomId>), DbError> {
        if room == RoomId::MAIN {
            return Ok((RoomId::MAIN, Vec::new()));
        }
        let mut chain = Vec::new();
        let mut visited = HashSet::new();
        let mut top = None;
        let mut cur = room;
        for _ in 0..=opensecond_core::tree::MAX_TREE_DEPTH {
            if !visited.insert(cur) {
                break;
            }
            if cur == RoomId::MAIN {
                top.get_or_insert(RoomId::MAIN);
                break;
            }
            let Some(row) = self.inner.parts.rooms.get(cur).await? else {
                top = Some(RoomId::MAIN);
                break;
            };
            chain.push(cur);
            if row.task.is_none() {
                top.get_or_insert(cur);
                if row.parent.is_none() || row.parent == Some(RoomId::MAIN) {
                    break;
                }
            }
            cur = row.parent.unwrap_or(RoomId::MAIN);
        }
        Ok((top.unwrap_or(RoomId::MAIN), chain))
    }

    async fn room_kind_in_chain(
        &self,
        room: RoomId,
        ancestor: RoomId,
    ) -> Result<RoomKind, DbError> {
        if room == RoomId::MAIN {
            return Ok(RoomKind::Main);
        }
        if self.inner.parts.family.person_of(room).await?.is_some()
            || (ancestor != room && self.inner.parts.family.person_of(ancestor).await?.is_some())
        {
            return Ok(RoomKind::Family);
        }
        if self.inner.parts.agents.list().await?.iter().any(|agent| {
            !agent.id.is_main()
                && agent
                    .dm_room_id
                    .is_some_and(|dm| dm == room || dm == ancestor)
        }) {
            return Ok(RoomKind::Agent);
        }
        Ok(RoomKind::Normal)
    }

    /// Returns whether `room` is Main, a configured agent's room (or a thread under one), a
    /// family room (or a thread under one), or pinnable.
    ///
    /// # Errors
    ///
    /// [`DbError`] when querying family, agent, or room stores fails.
    pub async fn room_kind(&self, room: RoomId) -> Result<RoomKind, DbError> {
        if room == RoomId::MAIN {
            return Ok(RoomKind::Main);
        }
        let (top, _chain) = self.room_chain(room).await?;
        self.room_kind_in_chain(room, top).await
    }

    /// Current online/offline status for every known runner hut.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading latest machine telemetry fails.
    pub async fn hut_statuses(&self) -> Result<Vec<HutStatus>, DbError> {
        let looks = self.inner.parts.runners.looks();
        let samples = self.inner.parts.machines.latest_times().await?;
        let mut out = Vec::new();
        for machine in self.inner.parts.runners.machines() {
            let connected = self.inner.parts.links.is_connected(&machine);
            let has_address = self.inner.parts.runners.api().address(&machine).is_some();
            let look = looks.get(&machine);
            let address_reachable = has_address && look.is_some_and(|l| l.error.is_none());
            let last_sample_at = match (samples.get(&machine).copied(), look.and_then(|l| l.at)) {
                (Some(a), Some(b)) => Some(if a > b { a } else { b }),
                (a, b) => a.or(b),
            };
            let engines = self.inner.parts.runners.engines(&machine);
            out.push(HutStatus {
                label: self.inner.parts.runners.place(&machine),
                machine,
                connected,
                has_address,
                address_reachable,
                last_sample_at,
                acp: engines.acp,
            });
        }
        Ok(out)
    }

    /// Reads the saved target preference for `room` (defaulting to [`RoomTarget::Auto`]).
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading settings fails.
    pub async fn saved_target(&self, room: RoomId) -> Result<RoomTarget, DbError> {
        Ok(self
            .inner
            .parts
            .settings
            .get(&room_target_key::<RoomTarget>(room))
            .await?
            .unwrap_or(RoomTarget::Auto))
    }

    /// Reads the default runner target configured for `space`, falling back to the Space's home
    /// Channel target when that Channel is not `RoomId::MAIN`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading settings or Space metadata fails.
    pub async fn saved_space_target(&self, space: SpaceId) -> Result<Option<Pinned>, DbError> {
        if let Some(RoomTarget::Pinned(pinned)) = self
            .inner
            .parts
            .settings
            .get(&space_target_key::<RoomTarget>(space))
            .await?
        {
            return Ok(Some(Pinned {
                machine: pinned.machine.as_str().to_owned(),
                cwd: pinned.cwd,
                worktree: pinned.worktree,
            }));
        }
        if let Some(sp) = self.inner.parts.spaces.get(space).await?
            && let Some(home) = sp.home
            && home != RoomId::MAIN
            && let RoomTarget::Pinned(pinned) = self.saved_target(home).await?
        {
            return Ok(Some(Pinned {
                machine: pinned.machine.as_str().to_owned(),
                cwd: pinned.cwd,
                worktree: pinned.worktree,
            }));
        }
        Ok(None)
    }

    /// Saves or clears the default runner target for `space`.
    ///
    /// # Errors
    ///
    /// [`RoomTargetError::Refused`] for unknown runners/blank cwd or [`RoomTargetError::Database`]
    /// on storage failure.
    pub async fn set_space_target(
        &self,
        space: SpaceId,
        target: Option<RoomTarget>,
    ) -> Result<(), RoomTargetError> {
        let key = space_target_key::<RoomTarget>(space);
        match target {
            Some(RoomTarget::Pinned(pinned)) => {
                if !self.has_runner(pinned.machine.as_str()) {
                    return Err(RoomTargetError::Refused(format!(
                        "unknown runner '{}'",
                        pinned.machine.as_str()
                    )));
                }
                if pinned.cwd.trim().is_empty() {
                    return Err(RoomTargetError::Refused(
                        "working folder cannot be blank".to_owned(),
                    ));
                }
                self.inner
                    .parts
                    .settings
                    .set(&key, &RoomTarget::Pinned(pinned))
                    .await?;
            }
            Some(RoomTarget::Auto) | None => {
                self.inner.parts.settings.remove(&key).await?;
            }
        }
        Ok(())
    }

    async fn inherited_pinned_in_chain(
        &self,
        room: RoomId,
        chain: &[RoomId],
    ) -> Result<Option<Pinned>, DbError> {
        for &ancestor in chain {
            if ancestor == room {
                continue;
            }
            if let RoomTarget::Pinned(pinned) = self.saved_target(ancestor).await? {
                return Ok(Some(Pinned {
                    machine: pinned.machine.as_str().to_owned(),
                    cwd: pinned.cwd,
                    worktree: pinned.worktree,
                }));
            }
        }
        Ok(None)
    }

    async fn resolve_with(
        &self,
        room: RoomId,
        huts: &[HutStatus],
    ) -> Result<(RoomKind, RoomTarget, ResolvedTarget), DbError> {
        let (top, chain) = if room == RoomId::MAIN {
            (RoomId::MAIN, Vec::new())
        } else {
            self.room_chain(room).await?
        };
        let kind = self.room_kind_in_chain(room, top).await?;
        let saved = self.saved_target(room).await?;
        let inherited = if matches!(saved, RoomTarget::Auto) || kind == RoomKind::Agent {
            self.inherited_pinned_in_chain(room, &chain).await?
        } else {
            None
        };
        let space_default = if matches!(saved, RoomTarget::Auto) || kind == RoomKind::Agent {
            let space_id = self
                .inner
                .parts
                .rooms
                .space_of(room)
                .await?
                .unwrap_or(SpaceId::PERSONAL);
            self.saved_space_target(space_id).await?
        } else {
            None
        };
        let core_target = to_core_target(&saved);
        let resolved = resolve_with_space_default(
            kind,
            &core_target,
            inherited.as_ref(),
            space_default.as_ref(),
            huts,
            self.inner.parts.clock.now(),
        );
        Ok((kind, saved, resolved))
    }

    /// Resolves `room`'s current effective execution target.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading settings or hut status fails.
    pub async fn resolve_for(&self, room: RoomId) -> Result<ResolvedTarget, DbError> {
        let huts = self.hut_statuses().await?;
        let (_, _, resolved) = self.resolve_with(room, &huts).await?;
        Ok(resolved)
    }

    async fn is_waiting(&self, room: RoomId, resolved: &ResolvedTarget) -> Result<bool, DbError> {
        if !resolved.is_offline_hut() || self.is_server_once(room) {
            return Ok(false);
        }
        if self.inner.talk.get().is_some_and(|talk| talk.busy(room)) {
            return Ok(false);
        }
        self.inner
            .parts
            .messages
            .has_marked_in_room(room, TurnMark::Waiting)
            .await
    }

    /// Builds the header badge (`state.roomTarget`) for `room`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading settings, status, or waiting turns fails.
    pub async fn badge(&self, room: RoomId) -> Result<TargetBadge, DbError> {
        let resolved = self.resolve_for(room).await?;
        let waiting = self.is_waiting(room, &resolved).await?;
        Ok(badge_of(&resolved, waiting))
    }

    /// Builds `GET /api/rooms/{id}/target` for `room`.
    ///
    /// # Errors
    ///
    /// [`RoomTargetError::NotFound`] if `room` does not exist; [`RoomTargetError::Database`] on
    /// DB errors.
    pub async fn page(&self, room: RoomId) -> Result<RoomTargetPage, RoomTargetError> {
        self.ensure_room_exists(room).await?;
        let huts_status = self.hut_statuses().await?;
        let (kind, target, resolved) = self.resolve_with(room, &huts_status).await?;
        let (pinnable, why) = match can_pin(kind) {
            Ok(()) => (true, None),
            Err(reason) => (false, Some(reason.to_owned())),
        };
        let waiting = self.is_waiting(room, &resolved).await?;
        let current = badge_of(&resolved, waiting);
        let unavailable = self.unavailable_models(&resolved);
        let now = self.inner.parts.clock.now();
        let huts = huts_status
            .iter()
            .map(|hut| TargetHut {
                machine: hut.machine.clone().into(),
                label: hut.label.clone(),
                online: hut.is_online(now),
                acp: hut.acp,
            })
            .collect();
        Ok(RoomTargetPage {
            room: room_to_api(room),
            target,
            current,
            pinnable,
            why,
            huts,
            unavailable,
        })
    }

    /// Applies `change` (`POST /api/rooms/{id}/target`) for `room` and returns the updated page.
    ///
    /// # Errors
    ///
    /// [`RoomTargetError::NotFound`] for unknown rooms, [`RoomTargetError::Refused`] for invalid
    /// changes or non-pinnable rooms, [`RoomTargetError::Database`] on storage failures.
    pub async fn change(
        &self,
        room: RoomId,
        change: RoomTargetChange,
    ) -> Result<RoomTargetPage, RoomTargetError> {
        self.ensure_room_exists(room).await?;
        if change.server_once {
            self.server_once_set().insert(room);
            if let Some(talk) = self.inner.talk.get() {
                talk.drain_waiting(room).await;
            }
            return self.page(room).await;
        }
        let Some(target) = change.target else {
            return Err(RoomTargetError::Refused(
                "Specify a target or serverOnce".to_owned(),
            ));
        };
        let kind = self.room_kind(room).await?;
        let normalized = match target {
            RoomTarget::Auto => RoomTarget::Auto,
            RoomTarget::Pinned(mut pinned) => {
                if let Err(why) = can_pin(kind) {
                    return Err(RoomTargetError::Refused(why.to_owned()));
                }
                if !self.inner.parts.runners.is_runner(pinned.machine.as_str()) {
                    return Err(RoomTargetError::Refused(format!(
                        "No runner called {}",
                        pinned.machine
                    )));
                }
                pinned.cwd = pinned.cwd.trim().to_owned();
                if pinned.cwd.is_empty() {
                    return Err(RoomTargetError::Refused(
                        "Choose a folder on the hut".to_owned(),
                    ));
                }
                RoomTarget::Pinned(pinned)
            }
        };
        let before = self.resolve_for(room).await?;
        self.inner
            .parts
            .settings
            .set(&room_target_key(room), &normalized)
            .await?;
        self.inner.parts.execution_tokens.revoke_scope(room).await;
        self.server_once_set().remove(&room);
        let after = self.resolve_for(room).await?;
        if resolved_differs(&before, &after) {
            self.handover_set().insert(room);
            let line = changed_line(&after);
            self.inner
                .parts
                .messages
                .append(
                    NewMessage {
                        room,
                        author: Author::Event,
                        text: line,
                        reply_to: None,
                    },
                    self.inner.parts.clock.now(),
                )
                .await?;
        }
        if after.is_online()
            && let Some(talk) = self.inner.talk.get()
        {
            talk.drain_waiting(room).await;
        }
        self.page(room).await
    }

    /// Returns all rooms currently resolved to `machine`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when listing rooms or resolving targets fails.
    pub async fn rooms_pinned_to(&self, machine: &str) -> Result<Vec<RoomId>, DbError> {
        let rooms = self.inner.parts.rooms.list().await?;
        let mut out = Vec::new();
        for room in rooms {
            if let ResolvedTarget::Hut { pinned, .. } = self.resolve_for(room.id).await?
                && pinned.machine == machine
            {
                out.push(room.id);
            }
        }
        Ok(out)
    }

    /// Returns whether `room` is temporarily allowed to answer once from the server.
    #[must_use]
    pub fn is_server_once(&self, room: RoomId) -> bool {
        self.server_once_set().contains(&room)
    }

    /// Consumes the `serverOnce` flag for `room`, returning whether it was set.
    #[must_use]
    pub fn take_server_once(&self, room: RoomId) -> bool {
        self.server_once_set().remove(&room)
    }

    /// Consumes whether `room` needs a recent-conversation handover on its next session start.
    #[must_use]
    pub fn take_handover(&self, room: RoomId) -> bool {
        self.handover_set().remove(&room)
    }

    /// Whether unattended turns on `machine` use the room's usual mode instead of `dontAsk`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading settings fails.
    pub async fn unattended_allowed(&self, machine: &str) -> Result<bool, DbError> {
        Ok(self
            .inner
            .parts
            .settings
            .get(&hut_unattended_key(machine))
            .await?
            .unwrap_or(false))
    }

    /// Models from the server catalog that cannot run on `resolved`, paired with reasons.
    #[must_use]
    pub fn unavailable_models(&self, resolved: &ResolvedTarget) -> Vec<UnavailableModel> {
        let options = self.inner.parts.models.options();
        match resolved {
            ResolvedTarget::Server => options
                .into_iter()
                .filter(|opt| !opt.available)
                .map(|opt| UnavailableModel {
                    model: opt.model,
                    why: opt
                        .why
                        .unwrap_or_else(|| "Unavailable on the server".to_owned()),
                    ..UnavailableModel::default()
                })
                .collect(),
            ResolvedTarget::Hut {
                pinned,
                hut_label,
                online,
                ..
            } => {
                let machine = pinned.machine.as_str();
                let engines = self.inner.parts.runners.engines(machine);
                options
                    .into_iter()
                    .filter_map(|opt| {
                        let (engine, why) = match opt.provider {
                            Provider::Gemini if !engines.acp => (
                                SetupEngine::Acp,
                                format!("Gemini isn't set up on {hut_label} yet"),
                            ),
                            Provider::Gemini
                                if !engines.acp_models.is_empty()
                                    && !engines.acp_models.contains(&opt.model) =>
                            {
                                return Some(UnavailableModel {
                                    why: format!(
                                        "{} isn't offered by Gemini on {hut_label}",
                                        opt.label
                                    ),
                                    machine: Some(machine.to_owned().into()),
                                    device_label: Some(hut_label.clone()),
                                    ..self.fallback(machine, SetupEngine::Acp, opt.model)
                                });
                            }
                            Provider::Claude if engines.claude_installed == Some(false) => (
                                SetupEngine::Claude,
                                format!("Claude isn't set up on {hut_label} yet"),
                            ),
                            Provider::Claude if engines.claude_accounts == Some(false) => (
                                SetupEngine::Claude,
                                format!("Claude isn't signed in on {hut_label}"),
                            ),
                            _ => return None,
                        };
                        Some(UnavailableModel {
                            why,
                            missing_engine: Some(engine),
                            machine: Some(machine.to_owned().into()),
                            device_label: Some(hut_label.clone()),
                            can_auto_setup: *online,
                            ..self.fallback(machine, engine, opt.model)
                        })
                    })
                    .collect()
            }
        }
    }

    /// `model` unavailable, with another online device than `machine` that runs `engine`'s
    /// models already, when there is one.
    fn fallback(&self, machine: &str, engine: SetupEngine, model: String) -> UnavailableModel {
        let runners = &self.inner.parts.runners;
        let ready = runners.machines().into_iter().find(|other| {
            if other == machine || !self.inner.parts.links.is_connected(other) {
                return false;
            }
            let engines = runners.engines(other);
            match engine {
                SetupEngine::Acp | SetupEngine::Antigravity => engines.acp,
                SetupEngine::Claude => {
                    engines.claude_accounts == Some(true) && engines.claude_installed != Some(false)
                }
                SetupEngine::Codex => engines.advert.iter().any(|e| {
                    e.kind == opensecond_api::providers::ProviderDriver::Codex && e.available
                }),
            }
        });
        UnavailableModel {
            model,
            fallback_label: ready.as_deref().map(|other| runners.place(other)),
            fallback_machine: ready.map(Into::into),
            ..UnavailableModel::default()
        }
    }

    async fn ensure_room_exists(&self, room: RoomId) -> Result<(), RoomTargetError> {
        if room == RoomId::MAIN || self.inner.parts.rooms.get(room).await?.is_some() {
            Ok(())
        } else {
            Err(RoomTargetError::NotFound)
        }
    }

    fn server_once_set(&self) -> MutexGuard<'_, HashSet<RoomId>> {
        self.inner
            .server_once
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn handover_set(&self) -> MutexGuard<'_, HashSet<RoomId>> {
        self.inner
            .handover_needed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

fn to_core_target(target: &RoomTarget) -> Target {
    match target {
        RoomTarget::Auto => Target::Auto,
        RoomTarget::Pinned(PinnedTarget {
            machine,
            cwd,
            worktree,
        }) => Target::Pinned(Pinned {
            machine: machine.as_str().to_owned(),
            cwd: cwd.clone(),
            worktree: *worktree,
        }),
    }
}

fn badge_of(resolved: &ResolvedTarget, waiting: bool) -> TargetBadge {
    match resolved {
        ResolvedTarget::Server => TargetBadge::server(),
        ResolvedTarget::Hut {
            pinned,
            badge_label,
            online,
            own,
            ..
        } => TargetBadge {
            label: badge_label.clone(),
            machine: Some(pinned.machine.clone().into()),
            folder: Some(pinned.cwd.clone()),
            online: *online,
            own: *own,
            waiting: !*online && waiting,
        },
    }
}

fn resolved_differs(before: &ResolvedTarget, after: &ResolvedTarget) -> bool {
    match (before, after) {
        (ResolvedTarget::Server, ResolvedTarget::Server) => false,
        (ResolvedTarget::Hut { pinned: a, .. }, ResolvedTarget::Hut { pinned: b, .. }) => a != b,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use futures_util::future::BoxFuture;
    use jiff::Timestamp;
    use opensecond_core::agents::AgentId;
    use opensecond_core::{OsRandom, RandomSource};
    use opensecond_db::Database;
    use serde_json::{Value, json};

    use super::*;
    use crate::services::activity::ActivityLog;
    use crate::services::coding_app::NoCodingApp;
    use crate::services::ember_model::{Catalog, CatalogModel, Provider};
    use crate::services::runner_api::{ByteStream, RunnerApi, RunnerError, Verb};
    use crate::services::runners::RunnerParts;
    use crate::services::tasks::{ArtifactFiles, NoWorkers, TaskParts, TaskService, Thumbnailer};
    use crate::services::threads::ThreadService;
    use crate::services::transfer::{Roots, TransferParts, TransferService};

    #[derive(Debug)]
    struct FixedClock(Timestamp);
    impl Clock for FixedClock {
        fn now(&self) -> Timestamp {
            self.0
        }
    }

    #[derive(Debug)]
    struct NoThumbs;
    impl Thumbnailer for NoThumbs {
        fn make<'a>(
            &'a self,
            _: &'a Path,
            _: &'a Path,
            _: bool,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Err("none".to_owned()) })
        }
    }

    #[derive(Debug)]
    struct StubRunner {
        reachable: bool,
    }
    impl RunnerApi for StubRunner {
        fn machines(&self) -> Vec<String> {
            vec!["workstation".to_owned()]
        }
        fn place(&self, _machine: &str) -> String {
            "workstation".to_owned()
        }
        fn address(&self, _machine: &str) -> Option<String> {
            self.reachable.then(|| "http://127.0.0.1:9999".to_owned())
        }
        fn tokens(&self) -> BoxFuture<'_, std::collections::BTreeMap<String, String>> {
            Box::pin(async { std::collections::BTreeMap::new() })
        }
        fn call<'a>(
            &'a self,
            _machine: &'a str,
            _verb: Verb,
            _path: &'a str,
            _body: Option<Value>,
        ) -> BoxFuture<'a, Result<Value, RunnerError>> {
            Box::pin(async {
                Ok(json!({
                    "accounts": [{ "id": "a1", "name": "Primary", "enabled": true, "loggedIn": true }],
                    "engines": [{ "kind": "claude", "available": true }, { "kind": "acp", "available": false }]
                }))
            })
        }
        fn stream<'a>(
            &'a self,
            _machine: &'a str,
            _path: &'a str,
        ) -> BoxFuture<'a, Result<ByteStream, RunnerError>> {
            Box::pin(async { Err(RunnerError::Unknown("stub".to_owned())) })
        }
        fn upload<'a>(
            &'a self,
            _machine: &'a str,
            _path: &'a str,
            _file: &'a Path,
        ) -> BoxFuture<'a, Result<Value, RunnerError>> {
            Box::pin(async { Ok(json!({})) })
        }
        fn download<'a>(
            &'a self,
            _machine: &'a str,
            _path: &'a str,
            _file: &'a Path,
            _limit: u64,
        ) -> BoxFuture<'a, Result<u64, RunnerError>> {
            Box::pin(async { Ok(0) })
        }
        fn health<'a>(&'a self, _machine: &'a str) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    async fn setup(
        db: &Database,
        now: Timestamp,
    ) -> (RoomTargetService, RoomId, ExecutionTokenRegistry) {
        setup_with(db, now, true).await
    }

    async fn setup_with(
        db: &Database,
        now: Timestamp,
        reachable: bool,
    ) -> (RoomTargetService, RoomId, ExecutionTokenRegistry) {
        let clock: Arc<dyn Clock> = Arc::new(FixedClock(now));
        let random: Arc<dyn RandomSource> = Arc::new(OsRandom);
        let api: Arc<dyn RunnerApi> = Arc::new(StubRunner { reachable });
        let activity = ActivityLog::new(db.clone(), Arc::clone(&clock));
        let threads = ThreadService::new(db.threads(), Arc::clone(&clock), Arc::new(NoCodingApp));
        let plan =
            crate::services::plan::PlanService::new(db.settings(), db.log(), Arc::clone(&clock));
        let tasks = TaskService::new(TaskParts {
            db: db.clone(),
            clock: Arc::clone(&clock),
            zone: jiff::tz::TimeZone::UTC,
            plan,
            activity: activity.clone(),
            files: ArtifactFiles::new(
                None,
                Path::new("/tmp"),
                std::path::PathBuf::from("/tmp/thumbs"),
                Arc::new(NoThumbs),
            ),
            workers: Arc::new(NoWorkers),
            task_plans: false,
            stall_after: jiff::SignedDuration::from_hours(1),
        });
        let transfer = TransferService::new(TransferParts {
            api: Arc::clone(&api),
            pulls: db.pulls(),
            activity: activity.clone(),
            roots: Roots {
                uploads: std::path::PathBuf::from("/tmp"),
                home: None,
                private: crate::services::private::PrivatePaths::default(),
            },
            clock: Arc::clone(&clock),
            random: Arc::clone(&random),
        });
        let runners = RunnerService::new(RunnerParts {
            api,
            threads,
            store: db.threads(),
            usage: db.usage(),
            activity,
            transfer,
            clock: Arc::clone(&clock),
            tasks,
        });
        if reachable {
            runners.tick_one("workstation").await;
        }

        let machines = MachineService::new(
            db.machines(),
            db.threads(),
            db.usage(),
            runners.clone(),
            Arc::clone(&clock),
        );
        let mut catalog = Catalog::default();
        catalog.models.push(CatalogModel {
            provider: Provider::Claude,
            model: "claude-sonnet-4-6".to_owned(),
            label: "Sonnet 4.6".to_owned(),
        });
        catalog.models.push(CatalogModel {
            provider: Provider::Gemini,
            model: "gemini-3-pro".to_owned(),
            label: "Gemini 3 Pro".to_owned(),
        });
        let models = EmberModels::new(
            db.settings(),
            db.rooms(),
            db.messages(),
            Arc::clone(&clock),
            catalog,
            None,
        );
        let execution_tokens =
            ExecutionTokenRegistry::new(random, Arc::clone(&clock), db.token_leases(), db.rooms());
        let service = RoomTargetService::new(RoomTargetParts {
            settings: db.settings(),
            rooms: db.rooms(),
            messages: db.messages(),
            agents: db.agents(),
            family: db.family(),
            spaces: db.spaces(),
            runners,
            links: RunnerLinks::new(),
            machines,
            models,
            execution_tokens: execution_tokens.clone(),
            clock,
        });
        let room = db.rooms().create("api", now).await.unwrap();
        (service, room.id, execution_tokens)
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies pinning rules, MAIN/agent protection, and token revocation together"
    )]
    async fn pins_normal_room_rejects_main_and_greys_gemini_without_acp() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_770_000_000).unwrap();
        let (service, room, execution_tokens) = setup(&db, now).await;

        // Main cannot be pinned.
        let err = service
            .change(
                RoomId::MAIN,
                RoomTargetChange {
                    target: Some(RoomTarget::Pinned(PinnedTarget {
                        machine: "workstation".into(),
                        cwd: "~/api".to_owned(),
                        worktree: false,
                    })),
                    server_once: false,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, RoomTargetError::Refused(_)));

        let tok = execution_tokens
            .issue_or_reuse_chat(
                opensecond_core::execution::ExecutionIdentity {
                    actor_agent_id: AgentId::MAIN,
                    space_id: SpaceId::PERSONAL,
                    scope_id: room,
                    thread_id: Some(room),
                    run_id: None,
                    session_id: None,
                    runtime_kind: opensecond_core::execution::RuntimeKind::ChatTurn,
                    policy: opensecond_core::execution::ExecutionPolicy::Interactive,
                    lane: crate::services::agent_turns::direct_dm_lane(room, AgentId::MAIN),
                    fence_token: 1,
                    delegation: None,
                    is_guest: false,
                },
                opensecond_core::execution::EndpointKind::Hut,
                None,
                Some("workstation".to_owned()),
            )
            .unwrap();
        let page = service
            .change(
                room,
                RoomTargetChange {
                    target: Some(RoomTarget::Pinned(PinnedTarget {
                        machine: "workstation".into(),
                        cwd: "~/src/api".to_owned(),
                        worktree: true,
                    })),
                    server_once: false,
                },
            )
            .await
            .unwrap();
        assert!(page.pinnable);
        assert_eq!(page.current.label, "workstation · api");
        assert!(page.current.online);
        assert!(page.current.own);
        assert!(service.take_handover(room));
        assert_eq!(
            execution_tokens.resolve(tok.as_str(), opensecond_core::execution::EndpointKind::Hut),
            None
        );
        assert_eq!(
            page.unavailable,
            vec![UnavailableModel {
                model: "gemini-3-pro".to_owned(),
                why: "Gemini isn't set up on workstation yet".to_owned(),
                missing_engine: Some(SetupEngine::Acp),
                machine: Some("workstation".to_owned().into()),
                device_label: Some("workstation".to_owned()),
                can_auto_setup: true,
                ..UnavailableModel::default()
            }]
        );
        let history = db
            .messages()
            .page(room, opensecond_core::message::HistoryQuery::default())
            .await
            .unwrap();
        assert_eq!(
            history.last().unwrap().text,
            "Now running on workstation, in api."
        );

        // Non-default agent rooms stay on the server too.
        let agent_room = db.rooms().create("researcher", now).await.unwrap();
        let agent = opensecond_core::agents::Agent {
            id: AgentId::parse("researcher").unwrap(),
            name: "Researcher".to_owned(),
            avatar: None,
            accent: None,
            persona: Some("Help".to_owned()),
            principal: "the owner".to_owned(),
            dm_room_id: Some(agent_room.id),
            home_space: SpaceId::PERSONAL,
            principal_kind: opensecond_core::compute::PrincipalKind::InternalSpecialist,
            project: None,
            spend_cap: None,
            enabled: true,
            worker_shell: false,
            reports_to: None,
            budget_limit_cents: None,
            budget_spent_cents: 0,
            visibility_mode: opensecond_core::agents::VisibilityMode::Auto,
            escalation_policy: opensecond_core::agents::EscalationPolicy::OneHop,
            escalation_note: None,
            max_concurrent_threads: opensecond_core::agents::DEFAULT_MAX_CONCURRENT_THREADS,
            role: None,
            notification_mode: opensecond_core::room_notifications::NotificationMode::All,
        };
        db.agents().create(&agent, now).await.unwrap();
        let agent_page = service.page(agent_room.id).await.unwrap();
        assert!(!agent_page.pinnable);
    }

    #[test]
    fn badge_of_never_sets_waiting_for_server_or_online_hut() {
        let pinned = Pinned {
            machine: "workstation".to_owned(),
            cwd: "~/src/api".to_owned(),
            worktree: false,
        };
        assert_eq!(
            badge_of(&ResolvedTarget::Server, true),
            TargetBadge::server()
        );
        let online_badge = badge_of(
            &ResolvedTarget::Hut {
                pinned: pinned.clone(),
                hut_label: "workstation".to_owned(),
                badge_label: "workstation · api".to_owned(),
                online: true,
                own: true,
            },
            true,
        );
        assert!(online_badge.online);
        assert!(!online_badge.waiting);
        let offline_waiting = badge_of(
            &ResolvedTarget::Hut {
                pinned: pinned.clone(),
                hut_label: "workstation".to_owned(),
                badge_label: "workstation · api".to_owned(),
                online: false,
                own: true,
            },
            true,
        );
        assert!(!offline_waiting.online);
        assert!(offline_waiting.waiting);
        let offline_idle = badge_of(
            &ResolvedTarget::Hut {
                pinned,
                hut_label: "workstation".to_owned(),
                badge_label: "workstation · api".to_owned(),
                online: false,
                own: true,
            },
            false,
        );
        assert!(!offline_idle.online);
        assert!(!offline_idle.waiting);
    }

    #[tokio::test]
    async fn active_turn_on_server_or_online_hut_does_not_set_waiting_badge() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("online.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_770_000_000).unwrap();
        let (service, room, _) = setup_with(&db, now, true).await;

        let msg = db
            .messages()
            .append(
                NewMessage {
                    room,
                    author: Author::User,
                    text: "Active turn".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        db.messages()
            .mark_turns(&[msg.id], Some(TurnMark::Waiting))
            .await
            .unwrap();

        assert_eq!(service.badge(room).await.unwrap(), TargetBadge::server());
        assert_eq!(
            service.page(room).await.unwrap().current,
            TargetBadge::server()
        );

        let pinned_page = service
            .change(
                room,
                RoomTargetChange {
                    target: Some(RoomTarget::Pinned(PinnedTarget {
                        machine: "workstation".into(),
                        cwd: "~/src/api".to_owned(),
                        worktree: false,
                    })),
                    server_once: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(pinned_page.current.machine, Some("workstation".into()));
        assert!(pinned_page.current.online);
        assert!(!pinned_page.current.waiting);
        let online_badge = service.badge(room).await.unwrap();
        assert!(online_badge.online);
        assert!(!online_badge.waiting);
    }

    #[tokio::test]
    async fn offline_hut_waiting_badge_clears_on_server_once() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("offline.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_770_000_000).unwrap();
        let (service, room, _) = setup_with(&db, now, false).await;

        let pinned = service
            .change(
                room,
                RoomTargetChange {
                    target: Some(RoomTarget::Pinned(PinnedTarget {
                        machine: "workstation".into(),
                        cwd: "~/src/api".to_owned(),
                        worktree: false,
                    })),
                    server_once: false,
                },
            )
            .await
            .unwrap();
        assert!(!pinned.current.online);
        assert!(!pinned.current.waiting);

        let held = db
            .messages()
            .append(
                NewMessage {
                    room,
                    author: Author::User,
                    text: "Held for offline hut".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        db.messages()
            .mark_turns(&[held.id], Some(TurnMark::Waiting))
            .await
            .unwrap();

        let held_badge = service.badge(room).await.unwrap();
        assert!(!held_badge.online);
        assert!(held_badge.waiting);
        let held_page = service.page(room).await.unwrap();
        assert!(!held_page.current.online);
        assert!(held_page.current.waiting);

        let once_page = service
            .change(
                room,
                RoomTargetChange {
                    target: None,
                    server_once: true,
                },
            )
            .await
            .unwrap();
        assert!(!once_page.current.online);
        assert!(!once_page.current.waiting);
        let after_once = service.badge(room).await.unwrap();
        assert!(!after_once.online);
        assert!(!after_once.waiting);
    }

    #[tokio::test]
    async fn room_chain_matches_room_tree_root_and_inheritance() {
        let now = "2026-12-23T09:00:00Z".parse::<Timestamp>().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let db = Database::connect(
            &opensecond_db::DatabaseUrl::from_path(&dir.path().join("chain.db")).unwrap(),
        )
        .await
        .unwrap();
        let (service, room, _) = setup(&db, now).await;
        let (_task, child) = db
            .tasks()
            .create_with_thread(
                opensecond_db::NewTask {
                    title: "child".to_owned(),
                    room: Some(room),
                    thread: Some(opensecond_db::NewTaskThread {
                        parent: room,
                        anchor: None,
                        name: Some("child".to_owned()),
                    }),
                    ..Default::default()
                },
                opensecond_core::task::Who::Person,
                now,
            )
            .await
            .unwrap();
        let child = child.unwrap();
        let all = db.rooms().list().await.unwrap();
        let tree = RoomTree::from_rooms(&all);
        for check in [RoomId::MAIN, room, child.id] {
            let (top, chain) = service.room_chain(check).await.unwrap();
            assert_eq!(top, tree.root_room(check), "root for {check:?}");
            assert_eq!(
                chain,
                tree.inheritance_chain(check, false),
                "chain for {check:?}"
            );
        }
        let missing = RoomId::new(999_999);
        assert_eq!(service.room_chain(missing).await.unwrap().0, RoomId::MAIN);
    }
}
