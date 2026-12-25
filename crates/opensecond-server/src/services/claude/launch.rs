//! Launching Claude CLI sessions, resolving permissions, static prompts, and reuse checks.

use opensecond_api as api;
use opensecond_core::RoomId;
use opensecond_core::execution::ExecutionLaneKey;
use opensecond_db::DbError;

use super::ClaudeAssistant;
use super::agent_room;
use super::cli::Launch;
use super::stream::{self, MCP_TOKEN_VAR};
use super::types::{ClaudeError, KeptSession, RULES, Session, TOOL_TIMEOUT_MS, lane_kept_key};
use crate::services::agent_provider::ProviderEnv;
use crate::services::session_envelope::{self as envelope, StaticPrefix};
use crate::services::talk::Turn;

impl ClaudeAssistant {
    /// Resolves effective permissions for the default agent's room session; `None` for
    /// configured agent rooms (which always run in `dontAsk`).
    pub(super) async fn session_permissions(
        &self,
        agent: &agent_room::AgentLaunchSpec,
    ) -> Result<Option<crate::services::agent_permissions::EffectivePermissions>, DbError> {
        match agent {
            agent_room::AgentLaunchSpec::Main => Ok(Some(
                crate::services::agent_permissions::effective_for(
                    &self.settings,
                    self.config.permission_mode.as_deref(),
                )
                .await?,
            )),
            agent_room::AgentLaunchSpec::Configured(_) | agent_room::AgentLaunchSpec::Disabled => {
                Ok(None)
            }
        }
    }

    /// Starts `room`'s session on `account` (on `provider`, when there is one), resuming its
    /// conversation when it has one.
    #[expect(
        clippy::too_many_arguments,
        reason = "room start state: agent, account, provider, resolved model, permissions, effort, and kept session"
    )]
    pub(super) async fn start(
        &self,
        room: RoomId,
        turn: &Turn,
        agent: &agent_room::AgentLaunchSpec,
        account: Option<String>,
        provider: Option<ProviderEnv>,
        model: Option<&str>,
        permissions: Option<crate::services::agent_permissions::EffectivePermissions>,
        effort: Option<&str>,
        kept: &mut KeptSession,
    ) -> Result<Session, ClaudeError> {
        let setup = match agent {
            agent_room::AgentLaunchSpec::Configured(setup) => Some(setup.as_ref()),
            agent_room::AgentLaunchSpec::Main => None,
            // Fails closed: a disabled agent's room never gets the owner's launch.
            agent_room::AgentLaunchSpec::Disabled => return Err(ClaudeError::Disabled),
        };
        self.make_room(&turn.lane);
        let launch = self.launch(
            turn,
            setup,
            account.as_deref(),
            provider.as_ref(),
            model,
            permissions.as_ref(),
            effort,
            kept.id.as_deref(),
        );
        let name = self.ember_name(agent).await?;
        let built = self.static_prefix(setup, name.as_deref());
        let prefix = StaticPrefix::new(
            self.envelope()
                .prefix_text(kept.id.as_deref(), &built)
                .await?,
            built.agent,
        );
        let pipes = self.spawner.spawn(&launch)?;
        let mut session = Session {
            pipes,
            model: model.map(str::to_owned),
            reported_model: None,
            agent: agent.fingerprint().map(str::to_owned),
            name,
            account: account.clone(),
            provider,
            used_at: self.clock.now(),
            requests: 0,
            heard: 0,
            prefix,
            compacted: false,
            context_window: None,
            effort: effort.map(str::to_owned),
            permissions,
        };
        let id = session.request_id("init");
        if !session
            .pipes
            .send(stream::initialize(&id, &session.prefix.text))
        {
            return Err(ClaudeError::SessionEnded);
        }
        if room == RoomId::MAIN
            && matches!(turn.lane, ExecutionLaneKey::DirectDm { .. })
            && let Some(compute) = self.compute.get()
        {
            compute.set_active_assistant_instance(account.as_deref().map(|id| {
                (
                    crate::services::providers::SERVER_DEVICE.to_owned(),
                    id.to_owned(),
                )
            }));
        }
        let fingerprint = agent.fingerprint().map(str::to_owned);
        if kept.account != account || kept.agent != fingerprint {
            kept.account = account;
            kept.agent = fingerprint;
            self.settings.set(&lane_kept_key(&turn.lane), kept).await?;
        }
        Ok(session)
    }

    fn base_launch_args(
        &self,
        model: Option<&str>,
        agent: Option<&agent_room::AgentSetup>,
        owner_permissions: Option<&crate::services::agent_permissions::EffectivePermissions>,
        effort: Option<&str>,
        resume: Option<&str>,
    ) -> Vec<String> {
        let mut args: Vec<String> = [
            "--output-format",
            "stream-json",
            "--verbose",
            "--input-format",
            "stream-json",
            "--include-partial-messages",
            "--thinking=adaptive",
            "--thinking-display=summarized",
        ]
        .map(str::to_owned)
        .to_vec();
        if let Some(model) = model.or(self.config.model.as_deref()) {
            args.push(format!("--model={model}"));
        }
        if let Some(effort) = effort {
            args.push(format!("--effort={effort}"));
        }
        if let Some(effective) = owner_permissions {
            args.push(format!(
                "--permission-mode={}",
                effective.cli_permission_mode
            ));
        } else {
            args.push(format!("--permission-mode={}", agent_room::AGENT_MODE));
        }
        if agent.is_some() {
            args.extend(
                ["--setting-sources=", "--tools=", "--strict-mcp-config"].map(str::to_owned),
            );
        }
        if let Some(resume) = resume {
            args.push(format!("--resume={resume}"));
        }
        args
    }

    fn apply_mcp_and_account_env(
        &self,
        turn: &Turn,
        agent: Option<&agent_room::AgentSetup>,
        account: Option<&str>,
        owner_permissions: Option<&crate::services::agent_permissions::EffectivePermissions>,
        launch: &mut Launch,
    ) {
        let config = &self.config;
        if let Some(token) = &turn.agent_token {
            let own = stream::mcp_config(opensecond_api::mcp::SERVER_NAME, &config.mcp_url);
            launch.args.push("--mcp-config".to_owned());
            launch
                .args
                .push(agent.map_or_else(|| own.clone(), |setup| setup.mcp_config(&own)));
            launch
                .env
                .push((MCP_TOKEN_VAR.to_owned(), token.as_str().to_owned()));
            let mut allowed = vec![format!("mcp__{}__*", opensecond_api::mcp::SERVER_NAME)];
            if let Some(effective) = owner_permissions {
                allowed.extend(effective.extra_allowed_tools.iter().cloned());
            }
            allowed.extend(agent.into_iter().flat_map(agent_room::AgentSetup::allowed));
            launch
                .args
                .push(format!("--allowedTools={}", allowed.join(",")));
        } else if let Some(effective) = owner_permissions
            && !effective.extra_allowed_tools.is_empty()
        {
            launch.args.push(format!(
                "--allowedTools={}",
                effective.extra_allowed_tools.join(",")
            ));
        }
        match agent {
            Some(setup) => launch.env.extend(setup.env.iter().cloned()),
            None => launch.args.extend(config.args.iter().cloned()),
        }
        let dir = account.and_then(|id| {
            config
                .accounts
                .iter()
                .find(|known| known.id == id)
                .and_then(|known| known.config_dir.clone())
        });
        match dir {
            Some(dir) => launch
                .env
                .push(("CLAUDE_CONFIG_DIR".to_owned(), dir.display().to_string())),
            None if account.is_some() => launch.env_remove.push("CLAUDE_CONFIG_DIR".to_owned()),
            None => {}
        }
    }

    /// What the CLI runs with for a session of `turn`'s room on `account`, on `provider` when
    /// there is one; `agent`: a configured agent's room's setup.
    #[expect(clippy::too_many_arguments, reason = "passes launch options cleanly")]
    fn launch(
        &self,
        turn: &Turn,
        agent: Option<&agent_room::AgentSetup>,
        account: Option<&str>,
        provider: Option<&ProviderEnv>,
        model: Option<&str>,
        permissions: Option<&crate::services::agent_permissions::EffectivePermissions>,
        effort: Option<&str>,
        resume: Option<&str>,
    ) -> Launch {
        let config = &self.config;
        let owner_permissions = if agent.is_none() {
            Some(permissions.cloned().unwrap_or_else(|| {
                crate::services::agent_permissions::resolve(
                    &api::agent_permissions::AgentPermissionMode::Full,
                    config.permission_mode.as_deref(),
                )
            }))
        } else {
            None
        };
        let args = self.base_launch_args(model, agent, owner_permissions.as_ref(), effort, resume);
        let mut launch = Launch {
            program: config.command.clone(),
            args,
            env: vec![("MCP_TOOL_TIMEOUT".to_owned(), TOOL_TIMEOUT_MS.to_owned())],
            env_remove: vec!["CLAUDECODE".to_owned()],
            env_remove_prefixed: Vec::new(),
            cwd: agent.map_or_else(
                || config.workdir.clone(),
                |setup| Some(setup.folder.clone()),
            ),
            bridge: None,
        };
        self.apply_mcp_and_account_env(
            turn,
            agent,
            account,
            owner_permissions.as_ref(),
            &mut launch,
        );
        if let Some(provider) = provider {
            provider.apply(&mut launch);
        }
        launch
    }

    /// The static system prompt a session of the default agent starts with (the one another
    /// engine's session is given too: the same for every room); none when a configured agent
    /// answers in `room`, or nothing does.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the agents or the ember's name could not be read.
    pub async fn default_prompt(&self, room: RoomId) -> Result<Option<String>, DbError> {
        Ok(self.default_prefix(room).await?.map(|prefix| prefix.text))
    }

    /// [`Self::default_prompt`] with the key of the Agent it is (what the ledger compares).
    ///
    /// # Errors
    ///
    /// [`DbError`] when the agents or the ember's name could not be read.
    pub async fn default_prefix(&self, room: RoomId) -> Result<Option<StaticPrefix>, DbError> {
        let agent = self
            .lane_agent(&opensecond_core::agents::AgentId::MAIN, room, false)
            .await?;
        if !matches!(agent, agent_room::AgentLaunchSpec::Main) {
            return Ok(None);
        }
        let name = self.ember_name(&agent).await?;
        Ok(Some(self.static_prefix(None, name.as_deref())))
    }

    /// Everything a session of the default agent in `room` was told before ADR 0045 moved the
    /// changing part into the turns: the static prompt, then the rooms, rules, profile and
    /// cards. For an engine that only takes a system prompt once (a hut's session).
    ///
    /// # Errors
    ///
    /// [`DbError`] when the agents, rooms, rules or cards could not be read.
    pub async fn inline_prompt(&self, room: RoomId) -> Result<Option<String>, DbError> {
        let Some(prefix) = self.default_prompt(room).await? else {
            return Ok(None);
        };
        let context = self.envelope().inline_context(room).await?;
        Ok(Some(if context.is_empty() {
            prefix
        } else {
            format!("{prefix}\n\n{context}")
        }))
    }

    /// Reads the inline system prompt for `agent` in `room`, preserving `inline_prompt` for
    /// [`AgentId::MAIN`](opensecond_core::agents::AgentId::MAIN), returning
    /// `agent_room::guest_prompt` for guest sessions, building a specialist prompt with room
    /// context for internal specialists, and preserving `agent_room::prompt` for external
    /// principals.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the agents, rooms, rules or cards could not be read.
    pub async fn inline_prompt_for(
        &self,
        room: RoomId,
        agent: &opensecond_core::agents::AgentId,
        is_guest: bool,
    ) -> Result<Option<String>, DbError> {
        if agent.is_main() && !is_guest {
            return self.inline_prompt(room).await;
        }
        let Some(agents) = &self.agents else {
            return if is_guest {
                Ok(None)
            } else {
                self.inline_prompt(room).await
            };
        };
        let Some(record) = agents.get(agent).await? else {
            return Ok(None);
        };
        if !record.enabled {
            return Ok(None);
        }
        let mut prompt = agent_room::base_prompt_for(&record, is_guest);
        if !is_guest
            && matches!(
                record.principal_kind,
                opensecond_core::agents::AgentPrincipalKind::InternalSpecialist
            )
        {
            let context = self.envelope().inline_context(room).await?;
            if !context.is_empty() {
                prompt.push_str("\n\n");
                prompt.push_str(&context);
            }
        }
        Ok(Some(prompt))
    }

    /// SHA-256 hex fingerprint of the static base system prompt for `agent` (excluding dynamic
    /// room context such as active thread lists). Returns `None` for non-guest `main`, missing
    /// agent stores, missing agents, or disabled agents.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the agent record could not be read.
    pub async fn prompt_fingerprint_for(
        &self,
        agent: &opensecond_core::agents::AgentId,
        is_guest: bool,
    ) -> Result<Option<String>, DbError> {
        if agent.is_main() && !is_guest {
            return Ok(None);
        }
        let Some(agents) = &self.agents else {
            return Ok(None);
        };
        let Some(record) = agents.get(agent).await? else {
            return Ok(None);
        };
        if !record.enabled {
            return Ok(None);
        }
        let base = agent_room::base_prompt_for(&record, is_guest);
        Ok(Some(
            opensecond_core::approvals::Sha256Digest::of(base.as_bytes()).to_hex(),
        ))
    }

    /// How the session on `lane` was last kept.
    pub(super) async fn kept(&self, lane: &ExecutionLaneKey) -> Result<KeptSession, DbError> {
        Ok(self
            .settings
            .get(&lane_kept_key(lane))
            .await?
            .unwrap_or_default())
    }

    /// The name the owner gave their ember, for a session of the default agent (a configured
    /// agent has its own); none when they gave none.
    pub(super) async fn ember_name(
        &self,
        agent: &agent_room::AgentLaunchSpec,
    ) -> Result<Option<String>, DbError> {
        match agent {
            agent_room::AgentLaunchSpec::Main => {
                crate::services::ember_name::custom_name(&self.settings).await
            }
            _ => Ok(None),
        }
    }

    /// The static system prompt after the CLI's own (ADR 0045 Section 5): the same bytes for
    /// every room of one Agent on one build.
    fn static_prefix(
        &self,
        agent: Option<&agent_room::AgentSetup>,
        name: Option<&str>,
    ) -> StaticPrefix {
        if let Some(setup) = agent {
            return StaticPrefix::new(
                setup.prompt.clone(),
                envelope::agent_key("agent", &[&setup.fingerprint]),
            );
        }
        let plans = if self.config.task_plans {
            format!(" {}", crate::services::tasks::ASSISTANT_RULE)
        } else {
            String::new()
        };
        let named = name.map_or_else(String::new, crate::services::ember_name::told);
        let mut prompt = format!("{RULES}{plans}{named}");
        if let Some(more) = &self.config.prompt {
            prompt.push_str("\n\n");
            prompt.push_str(more);
        }
        let key = envelope::agent_key(
            "ember",
            &[
                if self.config.task_plans { "plans" } else { "" },
                name.unwrap_or_default(),
                self.config.prompt.as_deref().unwrap_or_default(),
            ],
        );
        StaticPrefix::new(prompt, key)
    }
}

/// Checks whether a previously open session can be reused for the upcoming turn.
#[expect(
    clippy::too_many_arguments,
    reason = "checks all session reuse invariants in one place"
)]
pub(super) fn reusable(
    room: RoomId,
    agent: &agent_room::AgentLaunchSpec,
    kept: &mut KeptSession,
    taken: Option<Session>,
    pinned: Option<&str>,
    provider: Option<&ProviderEnv>,
    name: Option<&str>,
    permissions: Option<&crate::services::agent_permissions::EffectivePermissions>,
    effort: Option<&str>,
) -> Option<Session> {
    let now = agent.fingerprint();
    if kept.agent.as_deref() != now && kept.id.is_some() {
        tracing::info!(%room, "the room's agent changed: its conversation starts afresh");
        kept.id = None;
    }
    let open = taken?;
    if open.agent.as_deref() != now {
        tracing::info!(%room, "the room's agent changed: closing its session");
        return None;
    }
    if let Some(pin) = pinned
        && open.account.as_deref() != Some(pin)
    {
        tracing::info!(%room, to = pin, "moving the session to the pinned account");
        return None;
    }
    if open.provider.as_ref() != provider {
        tracing::info!(%room, "the model provider changed: restarting the session on it");
        return None;
    }
    if open.name.as_deref() != name {
        tracing::info!(%room, "the ember was renamed: restarting the session");
        return None;
    }
    if open.permissions.as_ref() != permissions {
        tracing::info!(%room, "agent permissions changed: restarting the session");
        return None;
    }
    if open.effort.as_deref() != effort {
        tracing::info!(%room, "the room's effort changed: restarting the session");
        return None;
    }
    Some(open)
}

/// The owner's permissions with the room's access mode from the picker: it can only narrow
/// full access (`bypassPermissions`), never widen a stricter setting.
pub(super) fn with_mode(
    mut effective: crate::services::agent_permissions::EffectivePermissions,
    mode: Option<opensecond_core::providers::RuntimeMode>,
) -> crate::services::agent_permissions::EffectivePermissions {
    if let Some(mode) = mode
        && effective.allows_all()
    {
        mode.claude_permission_mode()
            .clone_into(&mut effective.cli_permission_mode);
    }
    effective
}
