//! The server's agent permission mode (`full`, `web_and_tools`, `strict`): persisted in
//! settings (`agentPermissions`) and resolved together with any explicit `--agent-permission-mode` /
//! `OPENSECOND_AGENT_PERMISSION_MODE` operator override.
//!
//! Rooms and task workers default to `full` (`--permission-mode bypassPermissions`), allowing
//! `WebSearch`, `WebFetch`, `Bash`, and file tools alongside the server's `MCP` tools.
//! `web_and_tools` runs in `dontAsk` with `WebSearch` and `WebFetch` in `--allowedTools`;
//! `strict` runs in `dontAsk` with only `mcp__opensecond__*`. Configured agent rooms and agent
//! workers always stay isolated in `dontAsk` regardless of this setting.

use std::sync::Arc;

use opensecond_api::agent_permissions::{
    AgentPermissionMode, AgentPermissions, AgentPermissionsRequest,
};
use opensecond_api::time::Timestamp;
use opensecond_core::Clock;
use opensecond_db::{DbError, LogStore, SettingKey, SettingStore};
use serde::{Deserialize, Serialize};

use opensecond_server_foundation::convert::timestamp_to_api;

/// Default Claude CLI permission mode (`Full Access`).
pub const DEFAULT_CLI_PERMISSION_MODE: &str = "bypassPermissions";

/// Non-interactive permission mode that refuses tools outside `--allowedTools`.
pub const DONT_ASK_CLI_PERMISSION_MODE: &str = "dontAsk";

/// Built-in web tools explicitly permitted under `web_and_tools`.
pub const WEB_TOOLS: [&str; 2] = ["WebSearch", "WebFetch"];

/// Setting key storing the persisted agent permission mode.
const PERMISSIONS: SettingKey<Saved> = SettingKey::new("agentPermissions");

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    mode: AgentPermissionMode,
    #[serde(default)]
    updated_at: Option<Timestamp>,
}

/// The resolved Claude CLI `--permission-mode` flag and extra built-in `--allowedTools` entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectivePermissions {
    /// Value passed to `--permission-mode=...`.
    pub cli_permission_mode: String,
    /// Built-in tools (such as `WebSearch` and `WebFetch`) appended to `--allowedTools`.
    pub extra_allowed_tools: Vec<String>,
}

impl EffectivePermissions {
    /// Whether the effective mode lets all built-in tools run without asking (`bypassPermissions`).
    #[must_use]
    pub fn allows_all(&self) -> bool {
        self.cli_permission_mode == DEFAULT_CLI_PERMISSION_MODE
    }
}

/// Trims an operator `--agent-permission-mode` / `OPENSECOND_AGENT_PERMISSION_MODE` override,
/// returning `None` when unset or blank.
#[must_use]
pub fn normalize_override(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|value| !value.is_empty())
}

/// Resolves the effective CLI flags from a persisted [`AgentPermissionMode`] and an optional
/// operator override (`--agent-permission-mode` / `OPENSECOND_AGENT_PERMISSION_MODE`).
#[must_use]
pub fn resolve(
    persisted: &AgentPermissionMode,
    override_mode: Option<&str>,
) -> EffectivePermissions {
    if let Some(raw) = normalize_override(override_mode) {
        return match raw {
            "full" => EffectivePermissions {
                cli_permission_mode: DEFAULT_CLI_PERMISSION_MODE.to_owned(),
                extra_allowed_tools: Vec::new(),
            },
            "web_and_tools" => EffectivePermissions {
                cli_permission_mode: DONT_ASK_CLI_PERMISSION_MODE.to_owned(),
                extra_allowed_tools: WEB_TOOLS.iter().map(|tool| (*tool).to_owned()).collect(),
            },
            "strict" => EffectivePermissions {
                cli_permission_mode: DONT_ASK_CLI_PERMISSION_MODE.to_owned(),
                extra_allowed_tools: Vec::new(),
            },
            other => EffectivePermissions {
                cli_permission_mode: other.to_owned(),
                extra_allowed_tools: Vec::new(),
            },
        };
    }

    match persisted {
        AgentPermissionMode::WebAndTools => EffectivePermissions {
            cli_permission_mode: DONT_ASK_CLI_PERMISSION_MODE.to_owned(),
            extra_allowed_tools: WEB_TOOLS.iter().map(|tool| (*tool).to_owned()).collect(),
        },
        AgentPermissionMode::Strict => EffectivePermissions {
            cli_permission_mode: DONT_ASK_CLI_PERMISSION_MODE.to_owned(),
            extra_allowed_tools: Vec::new(),
        },
        AgentPermissionMode::Full | AgentPermissionMode::Other(_) | _ => EffectivePermissions {
            cli_permission_mode: DEFAULT_CLI_PERMISSION_MODE.to_owned(),
            extra_allowed_tools: Vec::new(),
        },
    }
}

/// Reads the persisted [`AgentPermissionMode`] from `settings`, defaulting to
/// [`AgentPermissionMode::Full`] when unset or unrecognized.
///
/// # Errors
///
/// [`DbError`] when reading settings fails.
pub async fn saved_mode(settings: &SettingStore) -> Result<AgentPermissionMode, DbError> {
    let saved = settings.get(&PERMISSIONS).await?.unwrap_or_default();
    Ok(if saved.mode.is_known() {
        saved.mode
    } else {
        AgentPermissionMode::Full
    })
}

/// Reads the persisted setting and resolves effective CLI flags with `override_mode`.
///
/// # Errors
///
/// [`DbError`] when reading settings fails.
pub async fn effective_for(
    settings: &SettingStore,
    override_mode: Option<&str>,
) -> Result<EffectivePermissions, DbError> {
    let persisted = saved_mode(settings).await?;
    Ok(resolve(&persisted, override_mode))
}

/// Why updating agent permissions failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AgentPermissionsError {
    /// Mode is not one of `full`, `web_and_tools`, or `strict`.
    #[error("mode: must be one of full, web_and_tools, strict")]
    InvalidMode(String),
    /// Database read or write failed.
    #[error("database error")]
    Database(#[from] DbError),
}

/// Reads and updates the persisted agent permission mode.
#[derive(Clone, Debug)]
pub struct AgentPermissionsService {
    settings: SettingStore,
    log: LogStore,
    clock: Arc<dyn Clock>,
    override_mode: Option<String>,
}

impl AgentPermissionsService {
    /// Creates the service over `settings`, logging changes in `log`, with optional operator
    /// `override_mode` (`--agent-permission-mode` / `OPENSECOND_AGENT_PERMISSION_MODE`).
    #[must_use]
    pub fn new(
        settings: SettingStore,
        log: LogStore,
        clock: Arc<dyn Clock>,
        override_mode: Option<&str>,
    ) -> Self {
        let override_mode = normalize_override(override_mode).map(str::to_owned);
        Self {
            settings,
            log,
            clock,
            override_mode,
        }
    }

    /// Reads the saved permission mode and the effective CLI flags.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading settings fails.
    pub async fn get(&self) -> Result<AgentPermissions, DbError> {
        let saved = self.settings.get(&PERMISSIONS).await?.unwrap_or_default();
        let mode = if saved.mode.is_known() {
            saved.mode
        } else {
            AgentPermissionMode::Full
        };
        let effective = resolve(&mode, self.override_mode.as_deref());
        Ok(AgentPermissions {
            mode,
            cli_permission_mode: effective.cli_permission_mode,
            allowed_tools: effective.extra_allowed_tools,
            override_mode: self.override_mode.clone(),
            updated_at: saved.updated_at,
        })
    }

    /// Persists a new [`AgentPermissionMode`] and returns the resulting [`AgentPermissions`].
    ///
    /// # Errors
    ///
    /// [`AgentPermissionsError::InvalidMode`] for an unsupported mode;
    /// [`AgentPermissionsError::Database`] when persistence fails.
    pub async fn set(
        &self,
        request: &AgentPermissionsRequest,
    ) -> Result<AgentPermissions, AgentPermissionsError> {
        if !request.mode.is_known() {
            return Err(AgentPermissionsError::InvalidMode(
                request.mode.as_str().to_owned(),
            ));
        }
        let now = self.clock.now();
        let saved = Saved {
            mode: request.mode.clone(),
            updated_at: Some(timestamp_to_api(now)),
        };
        self.settings.set(&PERMISSIONS, &saved).await?;
        let label = match request.mode {
            AgentPermissionMode::WebAndTools => "Web + OpenSecond tools",
            AgentPermissionMode::Strict => "Strict (OpenSecond-only)",
            AgentPermissionMode::Full | AgentPermissionMode::Other(_) | _ => "Full Access",
        };
        self.log
            .add(format!("Agent permissions set to {label}"), now)
            .await?;
        let effective = resolve(&saved.mode, self.override_mode.as_deref());
        Ok(AgentPermissions {
            mode: saved.mode,
            cli_permission_mode: effective.cli_permission_mode,
            allowed_tools: effective.extra_allowed_tools,
            override_mode: self.override_mode.clone(),
            updated_at: saved.updated_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_persisted_modes_without_override() {
        let full = resolve(&AgentPermissionMode::Full, None);
        assert_eq!(full.cli_permission_mode, "bypassPermissions");
        assert_eq!(full.extra_allowed_tools, Vec::<String>::new());
        assert!(full.allows_all());

        let web = resolve(&AgentPermissionMode::WebAndTools, None);
        assert_eq!(web.cli_permission_mode, "dontAsk");
        assert_eq!(web.extra_allowed_tools, ["WebSearch", "WebFetch"]);
        assert!(!web.allows_all());

        let strict = resolve(&AgentPermissionMode::Strict, None);
        assert_eq!(strict.cli_permission_mode, "dontAsk");
        assert_eq!(strict.extra_allowed_tools, Vec::<String>::new());
        assert!(!strict.allows_all());
    }

    #[test]
    fn operator_override_takes_precedence_for_named_and_raw_modes() {
        assert_eq!(
            resolve(&AgentPermissionMode::Full, Some("   ")).cli_permission_mode,
            "bypassPermissions"
        );
        let strict_override = resolve(&AgentPermissionMode::Full, Some("strict"));
        assert_eq!(strict_override.cli_permission_mode, "dontAsk");
        assert_eq!(strict_override.extra_allowed_tools, Vec::<String>::new());

        let web_override = resolve(&AgentPermissionMode::Strict, Some(" web_and_tools "));
        assert_eq!(web_override.cli_permission_mode, "dontAsk");
        assert_eq!(web_override.extra_allowed_tools, ["WebSearch", "WebFetch"]);

        let full_override = resolve(&AgentPermissionMode::Strict, Some("full"));
        assert_eq!(full_override.cli_permission_mode, "bypassPermissions");
        assert_eq!(full_override.extra_allowed_tools, Vec::<String>::new());

        let raw_dont_ask = resolve(&AgentPermissionMode::Full, Some("dontAsk"));
        assert_eq!(raw_dont_ask.cli_permission_mode, "dontAsk");
        assert_eq!(raw_dont_ask.extra_allowed_tools, Vec::<String>::new());

        let raw_accept_edits = resolve(&AgentPermissionMode::Strict, Some("acceptEdits"));
        assert_eq!(raw_accept_edits.cli_permission_mode, "acceptEdits");
        assert_eq!(raw_accept_edits.extra_allowed_tools, Vec::<String>::new());
    }
}
