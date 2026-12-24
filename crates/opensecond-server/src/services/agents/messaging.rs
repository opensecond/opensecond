//! Direct Agent-to-Agent messaging (`agent_send`), cleanly separated from Room membership.
//!
//! Agents are not rooms: internal agents reach any other internal agent (including `main`,
//! `reports_to`, and cross-Space peers) directly by `agent_id` or display name without joining
//! that agent's private DM room or reading its private DM history. External-principal agents
//! remain strictly bounded to their own non-Personal Space.

use opensecond_core::RoomId;
use opensecond_core::agent_message::{
    AGENT_SEND_WINDOW, AgentMessageAccessInput, AgentMessageDecision, MAX_AGENT_SEND_TEXT_LEN,
    MAX_AGENT_SENDS_PER_HOUR, MAX_MAIN_AGENT_SENDS_PER_HOUR, evaluate_agent_message_access,
    format_agent_message_event,
};
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::room_post::{RateLimitDecision, check_unprompted_post_rate};
use opensecond_db::{AgentStoreError, DbError};

use super::conversations::AgentConversations;

/// Receipt returned after delivering a direct `agent_send` event.
///
/// Intentionally omits the recipient's private `dm_room_id` so callers never learn or address an
/// agent's DM room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSendReceipt {
    /// Canonical recipient agent id.
    pub target_id: AgentId,
    /// Recipient display name.
    pub target_name: String,
}

/// Why a direct `agent_send` call was refused or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AgentSendError {
    /// Message text is blank after trimming.
    #[error("message text cannot be blank")]
    Blank,
    /// Message text exceeds [`MAX_AGENT_SEND_TEXT_LEN`] Unicode scalar values.
    #[error("message text exceeds {MAX_AGENT_SEND_TEXT_LEN} characters")]
    TooLong,
    /// No agent matched `selector`.
    #[error("no agent matching '{selector}'{hint_suffix}", hint_suffix = .hint.as_deref().map_or_else(String::new, |h| format!(". {h}")))]
    NotFound {
        /// Selector provided by the caller.
        selector: String,
        /// Optional list of reachable agents formatted as `id (Name)`.
        hint: Option<String>,
    },
    /// More than one agent matched a display name selector.
    #[error("multiple agents match '{selector}': {}", .candidates.join(", "))]
    Ambiguous {
        /// Selector provided by the caller.
        selector: String,
        /// Matching agent ids formatted as `id (Name)`.
        candidates: Vec<String>,
    },
    /// Policy refused the send.
    #[error("{reason}")]
    Denied {
        /// Stable machine-readable error code.
        code: &'static str,
        /// Human-readable reason for refusal.
        reason: String,
    },
    /// Rolling hourly rate limit reached.
    #[error("{0}")]
    RateLimited(String),
    /// Database error.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl AgentSendError {
    /// Stable machine-readable error code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Blank | Self::TooLong => "invalid_text",
            Self::NotFound { .. } => "agent_not_found",
            Self::Ambiguous { .. } => "ambiguous_agent",
            Self::Denied { code, .. } => code,
            Self::RateLimited(_) => "rate_limited",
            Self::Db(_) => "internal_error",
        }
    }
}

impl AgentConversations {
    /// Returns the agent whose primary DM inbox is `room` (`Agent::main()` for [`RoomId::MAIN`]).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn agent_for_dm_room(&self, room: RoomId) -> Result<Option<Agent>, DbError> {
        if room == RoomId::MAIN {
            return Ok(Some(Agent::main()));
        }
        self.inner.agents.by_dm_room(room).await
    }

    /// Sends `text` directly from `sender` to the agent named by `target_selector` (id or display
    /// name) by enqueueing an urgent `"agent"` wake event in the target's inbox without adding
    /// `sender` to the target's private DM room.
    ///
    /// # Errors
    ///
    /// [`AgentSendError`].
    pub async fn send_to_agent(
        &self,
        sender: &Agent,
        sender_is_guest: bool,
        target_selector: &str,
        text: &str,
    ) -> Result<AgentSendReceipt, AgentSendError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(AgentSendError::Blank);
        }
        if trimmed.chars().count() > MAX_AGENT_SEND_TEXT_LEN {
            return Err(AgentSendError::TooLong);
        }

        let selector = target_selector.trim();
        let selector = selector.strip_prefix('@').unwrap_or(selector).trim();
        let all = self.inner.agents.list().await?;
        let mut candidates = Vec::with_capacity(all.len() + 1);
        candidates.push(Agent::main());
        for agent in all {
            if !agent.id.is_main() {
                candidates.push(agent);
            }
        }

        let target = resolve_target(sender, sender_is_guest, selector, &candidates)?;
        match evaluate_agent_message_access(&AgentMessageAccessInput {
            sender_id: sender.id.clone(),
            sender_principal_kind: sender.principal_kind,
            sender_home_space: sender.home_space,
            sender_enabled: sender.enabled,
            sender_is_guest,
            target_id: target.id.clone(),
            target_principal_kind: target.principal_kind,
            target_home_space: target.home_space,
            target_enabled: target.enabled,
        }) {
            AgentMessageDecision::AllowDirect => {}
            AgentMessageDecision::Deny { code, reason } => {
                return Err(AgentSendError::Denied { code, reason });
            }
        }

        self.check_and_record_agent_send(&sender.id)?;

        let now = self.inner.clock.now();
        let target_inbox = if target.id.is_main() {
            RoomId::MAIN
        } else if let Some(dm) = target.dm_room_id {
            dm
        } else {
            let (dm, _created) = self
                .inner
                .agents
                .ensure_dm_room(&target.id, now)
                .await
                .map_err(|err| match err {
                    AgentStoreError::NoAgent(_) => AgentSendError::NotFound {
                        selector: selector.to_owned(),
                        hint: None,
                    },
                    AgentStoreError::Db(db) => AgentSendError::Db(db),
                    other => AgentSendError::Denied {
                        code: "target_inbox_unavailable",
                        reason: other.to_string(),
                    },
                })?;
            dm
        };

        let body =
            format_agent_message_event(&sender.id, &sender.name, sender.principal_kind, trimmed);
        self.inner.wake.event(target_inbox, "agent", &body).await?;
        if self.inner.wake.is_on().await.unwrap_or(true)
            && let Err(err) = self.inner.wake.nudge(target_inbox).await
        {
            tracing::warn!(%err, target = %target.id, "failed waking target agent after agent_send");
        }

        Ok(AgentSendReceipt {
            target_id: target.id,
            target_name: target.name,
        })
    }

    fn check_and_record_agent_send(&self, sender: &AgentId) -> Result<(), AgentSendError> {
        let now = self.inner.clock.now();
        let cap = if sender.is_main() {
            MAX_MAIN_AGENT_SENDS_PER_HOUR
        } else {
            MAX_AGENT_SENDS_PER_HOUR
        };
        let mut map = self
            .send_rate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let history = map.entry(sender.clone()).or_default();
        history.retain(|&at| at <= now && now.duration_since(at) < AGENT_SEND_WINDOW);
        match check_unprompted_post_rate(history, now, AGENT_SEND_WINDOW, cap) {
            RateLimitDecision::Allowed { .. } => {
                history.push(now);
                Ok(())
            }
            RateLimitDecision::Exceeded {
                count,
                cap,
                retry_after_secs,
            } => Err(AgentSendError::RateLimited(format!(
                "Agent '{sender}' hit the direct message limit ({count}/{cap} per hour). Retry in {retry_after_secs}s."
            ))),
        }
    }
}

fn resolve_target(
    sender: &Agent,
    sender_is_guest: bool,
    selector: &str,
    candidates: &[Agent],
) -> Result<Agent, AgentSendError> {
    if !selector.is_empty()
        && let Some(exact_id) = candidates
            .iter()
            .find(|agent| agent.id.as_str().eq_ignore_ascii_case(selector))
    {
        return Ok(exact_id.clone());
    }
    if !selector.is_empty() {
        let by_name: Vec<&Agent> = candidates
            .iter()
            .filter(|agent| agent.name.trim().eq_ignore_ascii_case(selector))
            .collect();
        match by_name.as_slice() {
            [only] => return Ok((*only).clone()),
            [] => {}
            many => {
                let mut names: Vec<String> = many
                    .iter()
                    .map(|agent| format!("{} ({})", agent.id, agent.name))
                    .collect();
                names.sort();
                return Err(AgentSendError::Ambiguous {
                    selector: selector.to_owned(),
                    candidates: names,
                });
            }
        }
    }
    let mut reachable: Vec<String> = candidates
        .iter()
        .filter(|agent| {
            matches!(
                evaluate_agent_message_access(&AgentMessageAccessInput {
                    sender_id: sender.id.clone(),
                    sender_principal_kind: sender.principal_kind,
                    sender_home_space: sender.home_space,
                    sender_enabled: sender.enabled,
                    sender_is_guest,
                    target_id: agent.id.clone(),
                    target_principal_kind: agent.principal_kind,
                    target_home_space: agent.home_space,
                    target_enabled: agent.enabled,
                }),
                AgentMessageDecision::AllowDirect
            )
        })
        .map(|agent| format!("{} ({})", agent.id, agent.name))
        .collect();
    reachable.sort();
    let hint =
        (!reachable.is_empty()).then(|| format!("Reachable agents: {}.", reachable.join(", ")));
    Err(AgentSendError::NotFound {
        selector: selector.to_owned(),
        hint,
    })
}
