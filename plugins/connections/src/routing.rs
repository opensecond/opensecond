//! Per-connector multi-account routing rules and starter policy helpers.
//!
//! Selection order (matching the UI summary):
//! 1. An explicit account named by the owner/caller always wins.
//! 2. Replies keep the original account when `reply_uses_original` is enabled.
//! 3. Tasks/messages in a mapped project or space use `project_defaults[project_key]`.
//! 4. Otherwise reads fall back to the default (`priority_order[0]`), while writes/sends ask
//!    when `when_unsure` is `ask` or fall back to the default when `when_unsure` is `default`.

use std::collections::{BTreeMap, BTreeSet};

use crate::host::{StoredConnectorRouting, StoredPolicy};
use opensecond_api::connections::{
    ConnectionEvent, ConnectorRoutingPatch, ConnectorRoutingView, ConnectorRoutingWrite,
    StarterRulePreset, WhenUnsurePolicy,
};

use crate::catalog::{Policy, Source};
use crate::gate::{scoped_rule, stored_policy};
use crate::service::{ConnectionError, ConnectionService};
use opensecond_plugin_sdk::timestamp_to_api;

/// Context passed into [`resolve_connector_account`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountResolutionInput<'a> {
    /// Explicit connection ID requested by the owner or caller.
    pub explicit_connection_id: Option<&'a str>,
    /// Connection ID that received the message being replied to.
    pub reply_to_connection_id: Option<&'a str>,
    /// Project, channel, or space key associated with the action.
    pub project_key: Option<&'a str>,
    /// `true` for read/search calls; `false` for drafts, mutations, or sends.
    pub is_read: bool,
    /// Available live connection IDs for this connector.
    pub available_connections: &'a [String],
}

/// Result of resolving which account of a connector to use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoutingDecision {
    /// Use the selected connection ID and brief reason code.
    Selected {
        /// Chosen connection ID.
        connection_id: String,
        /// Rule that picked it (`explicit`, `reply`, `project_default`, `default`).
        reason: &'static str,
    },
    /// Ask the owner which account to use.
    Ask {
        /// Candidate connection IDs in priority order.
        candidates: Vec<String>,
    },
    /// No connected accounts exist for this connector.
    NoneAvailable,
}

/// Validates that `connector` is a safe slug (`[a-z0-9-]`, 1..=40 chars).
///
/// # Errors
///
/// [`ConnectionError::Invalid`] if the connector slug is malformed.
pub fn validate_connector_slug(connector: &str) -> Result<String, ConnectionError> {
    let trimmed = connector.trim();
    let valid = !trimmed.is_empty()
        && trimmed.len() <= 40
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !valid {
        return Err(ConnectionError::Invalid(
            "connector must be 1..=40 lowercase letters, digits, or dashes.".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Pure 4-step account selection helper used by routing logic and unit tests.
#[must_use]
pub fn resolve_connector_account(
    routing: &ConnectorRoutingView,
    input: &AccountResolutionInput<'_>,
) -> RoutingDecision {
    if input.available_connections.is_empty() {
        return RoutingDecision::NoneAvailable;
    }
    let has = |id: &str| input.available_connections.iter().any(|c| c == id);

    // 1. Explicit account named by the owner always wins.
    if let Some(explicit) = input.explicit_connection_id
        && has(explicit)
    {
        return RoutingDecision::Selected {
            connection_id: explicit.to_owned(),
            reason: "explicit",
        };
    }

    // 2. Replies keep the original account when enabled.
    if routing.reply_uses_original
        && let Some(original) = input.reply_to_connection_id
        && has(original)
    {
        return RoutingDecision::Selected {
            connection_id: original.to_owned(),
            reason: "reply",
        };
    }

    // 3. Project/channel/space default mapping.
    if let Some(project) = input.project_key
        && let Some(mapped) = routing.project_defaults.get(project)
        && has(mapped)
    {
        return RoutingDecision::Selected {
            connection_id: mapped.clone(),
            reason: "project_default",
        };
    }

    // Order candidates by persisted priority first, then any remaining live accounts.
    let mut candidates = Vec::with_capacity(input.available_connections.len());
    for id in &routing.priority_order {
        if has(id) && !candidates.contains(id) {
            candidates.push(id.clone());
        }
    }
    for id in input.available_connections {
        if !candidates.contains(id) {
            candidates.push(id.clone());
        }
    }

    // 4. Fallback: reads use default; writes/sends ask when configured and ambiguous.
    if input.is_read || routing.when_unsure == WhenUnsurePolicy::Default || candidates.len() == 1 {
        return RoutingDecision::Selected {
            connection_id: candidates[0].clone(),
            reason: "default",
        };
    }
    RoutingDecision::Ask { candidates }
}

fn parse_when_unsure(raw: &str) -> WhenUnsurePolicy {
    if raw == "default" {
        WhenUnsurePolicy::Default
    } else {
        WhenUnsurePolicy::Ask
    }
}

fn format_when_unsure(policy: WhenUnsurePolicy) -> String {
    match policy {
        WhenUnsurePolicy::Ask => "ask".to_owned(),
        WhenUnsurePolicy::Default => "default".to_owned(),
    }
}

fn belongs_to_connector(connection_id: &str, connector: &str) -> bool {
    if connection_id.trim().is_empty() || connection_id.contains(char::is_whitespace) {
        return false;
    }
    if let Some(prefix) = connection_id.split(':').next()
        && prefix == connector
    {
        return connection_id.len() > connector.len() + 1;
    }
    false
}

fn dedupe_order(ids: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(ids.len());
    for raw in ids {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

fn hydrate_view(
    connector: &str,
    stored: Option<StoredConnectorRouting>,
    live_ids: &[String],
) -> ConnectorRoutingView {
    let stored = stored.unwrap_or_else(|| StoredConnectorRouting {
        connector: connector.to_owned(),
        ..StoredConnectorRouting::default()
    });
    let live_set: BTreeSet<&str> = live_ids.iter().map(String::as_str).collect();
    let mut order = Vec::with_capacity(live_ids.len());
    for id in &stored.priority_order {
        if (live_set.is_empty() || live_set.contains(id.as_str())) && !order.contains(id) {
            order.push(id.clone());
        }
    }
    let mut extras: Vec<String> = live_ids
        .iter()
        .filter(|id| !order.contains(id))
        .cloned()
        .collect();
    extras.sort();
    order.extend(extras);

    ConnectorRoutingView {
        connector: connector.to_owned(),
        priority_order: order,
        reply_uses_original: stored.reply_uses_original,
        project_defaults: stored.project_defaults,
        when_unsure: parse_when_unsure(&stored.when_unsure),
        updated_at: stored.updated_at.map(timestamp_to_api),
    }
}

impl ConnectionService {
    async fn live_connector_ids(&self, connector: &str) -> Result<Vec<String>, ConnectionError> {
        let mut ids: Vec<String> = self
            .inner
            .storage
            .connector_list()
            .await?
            .into_iter()
            .filter(|c| c.connector == connector)
            .map(|c| c.id)
            .collect();
        ids.sort();
        Ok(ids)
    }

    fn validate_routing_ids(
        connector: &str,
        priority_order: &[String],
        project_defaults: &BTreeMap<String, String>,
        live_ids: &[String],
    ) -> Result<(), ConnectionError> {
        let valid_id = |id: &str| {
            live_ids.iter().any(|live| live == id) || belongs_to_connector(id, connector)
        };
        for id in priority_order {
            if !valid_id(id) {
                return Err(ConnectionError::Invalid(format!(
                    "Connection {id} does not belong to connector {connector}."
                )));
            }
        }
        for (project, id) in project_defaults {
            if project.trim().is_empty() || project.len() > 120 {
                return Err(ConnectionError::Invalid(
                    "projectDefaults keys must be 1..=120 non-blank characters.".to_owned(),
                ));
            }
            if !valid_id(id) {
                return Err(ConnectionError::Invalid(format!(
                    "Connection {id} for project {project} does not belong to connector {connector}."
                )));
            }
        }
        Ok(())
    }

    /// Reads the multi-account routing rules for `connector`, hydrated with live account IDs.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::Invalid`] or [`ConnectionError::Database`].
    pub async fn get_routing(
        &self,
        connector: &str,
    ) -> Result<ConnectorRoutingView, ConnectionError> {
        let slug = validate_connector_slug(connector)?;
        let stored = self.inner.storage.connector_routing(&slug).await?;
        let live_ids = self.live_connector_ids(&slug).await?;
        Ok(hydrate_view(&slug, stored, &live_ids))
    }

    /// Replaces the multi-account routing rules for `connector`.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::Invalid`] or [`ConnectionError::Database`].
    pub async fn put_routing(
        &self,
        connector: &str,
        write: &ConnectorRoutingWrite,
    ) -> Result<ConnectorRoutingView, ConnectionError> {
        let slug = validate_connector_slug(connector)?;
        let live_ids = self.live_connector_ids(&slug).await?;
        let priority_order = dedupe_order(&write.priority_order);
        let project_defaults: BTreeMap<String, String> = write
            .project_defaults
            .iter()
            .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
            .collect();
        Self::validate_routing_ids(&slug, &priority_order, &project_defaults, &live_ids)?;

        let now = self.now();
        let stored = StoredConnectorRouting {
            connector: slug.clone(),
            priority_order,
            reply_uses_original: write.reply_uses_original,
            project_defaults,
            when_unsure: format_when_unsure(write.when_unsure),
            updated_at: Some(now),
        };
        self.inner
            .storage
            .put_connector_routing(&stored, now)
            .await?;
        let view = hydrate_view(&slug, Some(stored), &live_ids);
        self.tell(ConnectionEvent {
            id: slug,
            connection: None,
            flow: None,
            lifecycle: None,
            routing: Some(view.clone()),
        });
        Ok(view)
    }

    /// Partially updates the multi-account routing rules for `connector`.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::Invalid`] or [`ConnectionError::Database`].
    pub async fn patch_routing(
        &self,
        connector: &str,
        patch: &ConnectorRoutingPatch,
    ) -> Result<ConnectorRoutingView, ConnectionError> {
        let slug = validate_connector_slug(connector)?;
        let live_ids = self.live_connector_ids(&slug).await?;
        let current = hydrate_view(
            &slug,
            self.inner.storage.connector_routing(&slug).await?,
            &live_ids,
        );

        let priority_order = match &patch.priority_order {
            Some(order) => dedupe_order(order),
            None => current.priority_order,
        };
        let reply_uses_original = patch
            .reply_uses_original
            .unwrap_or(current.reply_uses_original);
        let when_unsure = patch.when_unsure.unwrap_or(current.when_unsure);
        let mut project_defaults = current.project_defaults;
        if let Some(clear) = &patch.clear_project_defaults {
            for key in clear {
                project_defaults.remove(key.trim());
            }
        }
        if let Some(set) = &patch.set_project_defaults {
            for (k, v) in set {
                project_defaults.insert(k.trim().to_owned(), v.trim().to_owned());
            }
        }
        Self::validate_routing_ids(&slug, &priority_order, &project_defaults, &live_ids)?;

        let now = self.now();
        let stored = StoredConnectorRouting {
            connector: slug.clone(),
            priority_order,
            reply_uses_original,
            project_defaults,
            when_unsure: format_when_unsure(when_unsure),
            updated_at: Some(now),
        };
        self.inner
            .storage
            .put_connector_routing(&stored, now)
            .await?;
        let view = hydrate_view(&slug, Some(stored), &live_ids);
        self.tell(ConnectionEvent {
            id: slug,
            connection: None,
            flow: None,
            lifecycle: None,
            routing: Some(view.clone()),
        });
        Ok(view)
    }

    /// Validates `copy_rules_from` when `starter_rules == Some(CopyFrom)` and reports whether
    /// copied rules imply elevated send permissions for mail connectors.
    pub(crate) async fn resolve_starter_policies(
        &self,
        connector: &str,
        preset: Option<StarterRulePreset>,
        copy_rules_from: Option<&str>,
    ) -> Result<(Vec<(String, Policy)>, bool), ConnectionError> {
        let Some(preset) = preset else {
            if copy_rules_from.is_some() {
                return Err(ConnectionError::Invalid(
                    "copyRulesFrom requires starterRules to be copy_from.".to_owned(),
                ));
            }
            return Ok((Vec::new(), false));
        };
        match preset {
            StarterRulePreset::ReadOnly => Ok((Vec::new(), false)),
            StarterRulePreset::CopyFrom => {
                let Some(from_id) = copy_rules_from.map(str::trim).filter(|s| !s.is_empty()) else {
                    return Err(ConnectionError::Invalid(
                        "copyRulesFrom is required when starterRules is copy_from.".to_owned(),
                    ));
                };
                let Some(from_conn) = self.inner.storage.connector_get(from_id).await? else {
                    return Err(ConnectionError::Invalid(format!(
                        "No existing connection {from_id} to copy rules from."
                    )));
                };
                if from_conn.connector != connector {
                    return Err(ConnectionError::Invalid(format!(
                        "Connection {from_id} belongs to {}, not {connector}.",
                        from_conn.connector
                    )));
                }
                let Some(source) = Source::of(from_id) else {
                    return Err(ConnectionError::Invalid(format!(
                        "Unknown connection {from_id}."
                    )));
                };
                let kept: BTreeMap<String, Policy> = self
                    .inner
                    .storage
                    .policies()
                    .await?
                    .into_iter()
                    .filter(|p| p.connection_id == from_id)
                    .filter_map(|p| stored_policy(&p.rule).map(|pol| (p.action_group, pol)))
                    .collect();
                let mut resolved = Vec::new();
                let mut send_enabled = false;
                for spec in source.groups() {
                    let pol = kept.get(spec.id).copied().unwrap_or(spec.default);
                    if spec.id == "send" && pol != Policy::Never {
                        send_enabled = true;
                    }
                    resolved.push((spec.id.to_owned(), pol));
                }
                Ok((resolved, send_enabled))
            }
        }
    }

    /// Persists starter policies and optional project default mappings for a newly added account
    /// without displacing any existing default at `priority_order[0]`.
    pub(crate) async fn apply_starter_rules_and_projects(
        &self,
        connector: &str,
        new_id: &str,
        preset: Option<StarterRulePreset>,
        copied: &[(String, Policy)],
        projects: Option<&[String]>,
    ) -> Result<(), ConnectionError> {
        let now = self.now();
        let source = Source::of(new_id).ok_or(ConnectionError::NotFound)?;

        if let Some(preset) = preset {
            match preset {
                StarterRulePreset::ReadOnly => {
                    for spec in source.groups() {
                        let pol = if spec.id == "read" {
                            Policy::Allow
                        } else {
                            Policy::Never
                        };
                        let rule = scoped_rule(&source, spec, pol)
                            .and_then(|r| serde_json::to_string(&r).map_err(|e| e.to_string()))
                            .map_err(ConnectionError::FixedCore)?;
                        self.inner
                            .storage
                            .set_policy(&StoredPolicy {
                                connection_id: new_id.to_owned(),
                                action_group: spec.id.to_owned(),
                                policy: pol.as_str().to_owned(),
                                rule,
                                updated_at: now,
                            })
                            .await?;
                    }
                }
                StarterRulePreset::CopyFrom => {
                    for (group_id, pol) in copied {
                        if let Some(spec) = source.group(group_id) {
                            let rule = scoped_rule(&source, spec, *pol)
                                .and_then(|r| serde_json::to_string(&r).map_err(|e| e.to_string()))
                                .map_err(ConnectionError::FixedCore)?;
                            self.inner
                                .storage
                                .set_policy(&StoredPolicy {
                                    connection_id: new_id.to_owned(),
                                    action_group: spec.id.to_owned(),
                                    policy: pol.as_str().to_owned(),
                                    rule,
                                    updated_at: now,
                                })
                                .await?;
                        }
                    }
                }
            }
        }

        if let Some(project_keys) = projects {
            let clean_keys: Vec<String> = project_keys
                .iter()
                .map(|p| p.trim())
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect();
            if !clean_keys.is_empty() {
                let live_ids = self.live_connector_ids(connector).await?;
                let existing = self.inner.storage.connector_routing(connector).await?;
                let mut view = hydrate_view(connector, existing, &live_ids);
                if !view.priority_order.iter().any(|id| id == new_id) {
                    view.priority_order.push(new_id.to_owned());
                }
                for key in clean_keys {
                    if key.len() > 120 {
                        return Err(ConnectionError::Invalid(
                            "projects entries must be 1..=120 characters.".to_owned(),
                        ));
                    }
                    view.project_defaults.insert(key, new_id.to_owned());
                }
                let stored = StoredConnectorRouting {
                    connector: connector.to_owned(),
                    priority_order: view.priority_order,
                    reply_uses_original: view.reply_uses_original,
                    project_defaults: view.project_defaults,
                    when_unsure: format_when_unsure(view.when_unsure),
                    updated_at: Some(now),
                };
                self.inner
                    .storage
                    .put_connector_routing(&stored, now)
                    .await?;
            }
        }
        Ok(())
    }

    /// Removes a deleted connection ID from its connector's persisted routing rules.
    pub(crate) async fn prune_from_routing(&self, connector: &str, connection_id: &str) {
        let Ok(Some(mut stored)) = self.inner.storage.connector_routing(connector).await else {
            return;
        };
        let prev_len = stored.priority_order.len();
        let prev_map_len = stored.project_defaults.len();
        stored.priority_order.retain(|id| id != connection_id);
        stored.project_defaults.retain(|_, v| v != connection_id);
        if stored.priority_order.len() == prev_len && stored.project_defaults.len() == prev_map_len
        {
            return;
        }
        if let Err(error) = self
            .inner
            .storage
            .put_connector_routing(&stored, self.now())
            .await
        {
            tracing::warn!(%error, %connector, %connection_id, "failed to prune deleted connection from routing");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn routing(order: &[&str], reply: bool, unsure: WhenUnsurePolicy) -> ConnectorRoutingView {
        let mut projects = BTreeMap::new();
        projects.insert("kitchen".to_owned(), "gmail:work".to_owned());
        projects.insert("lisbon".to_owned(), "gmail:personal".to_owned());
        ConnectorRoutingView {
            connector: "gmail".to_owned(),
            priority_order: order.iter().map(|s| (*s).to_owned()).collect(),
            reply_uses_original: reply,
            project_defaults: projects,
            when_unsure: unsure,
            updated_at: None,
        }
    }

    #[test]
    fn resolution_prefers_explicit_reply_then_project_default() {
        let avail = vec!["gmail:personal".to_owned(), "gmail:work".to_owned()];
        let rules = routing(
            &["gmail:personal", "gmail:work"],
            true,
            WhenUnsurePolicy::Ask,
        );

        // 1. Explicit always wins over reply and project.
        assert_eq!(
            resolve_connector_account(
                &rules,
                &AccountResolutionInput {
                    explicit_connection_id: Some("gmail:work"),
                    reply_to_connection_id: Some("gmail:personal"),
                    project_key: Some("lisbon"),
                    is_read: false,
                    available_connections: &avail,
                }
            ),
            RoutingDecision::Selected {
                connection_id: "gmail:work".to_owned(),
                reason: "explicit",
            }
        );

        // 2. Reply uses original when enabled.
        assert_eq!(
            resolve_connector_account(
                &rules,
                &AccountResolutionInput {
                    reply_to_connection_id: Some("gmail:work"),
                    project_key: Some("lisbon"),
                    is_read: false,
                    available_connections: &avail,
                    ..AccountResolutionInput::default()
                }
            ),
            RoutingDecision::Selected {
                connection_id: "gmail:work".to_owned(),
                reason: "reply",
            }
        );

        // 3. Project default wins when reply_uses_original is off.
        let no_reply = routing(
            &["gmail:personal", "gmail:work"],
            false,
            WhenUnsurePolicy::Ask,
        );
        assert_eq!(
            resolve_connector_account(
                &no_reply,
                &AccountResolutionInput {
                    reply_to_connection_id: Some("gmail:personal"),
                    project_key: Some("kitchen"),
                    is_read: false,
                    available_connections: &avail,
                    ..AccountResolutionInput::default()
                }
            ),
            RoutingDecision::Selected {
                connection_id: "gmail:work".to_owned(),
                reason: "project_default",
            }
        );
    }

    #[test]
    fn resolution_falls_back_to_default_or_ask_when_unsure() {
        let avail = vec!["gmail:personal".to_owned(), "gmail:work".to_owned()];
        let rules = routing(
            &["gmail:personal", "gmail:work"],
            true,
            WhenUnsurePolicy::Ask,
        );

        // 4a. Reads fall back to default.
        assert_eq!(
            resolve_connector_account(
                &rules,
                &AccountResolutionInput {
                    is_read: true,
                    available_connections: &avail,
                    ..AccountResolutionInput::default()
                }
            ),
            RoutingDecision::Selected {
                connection_id: "gmail:personal".to_owned(),
                reason: "default",
            }
        );

        // 4b. Writes ask when unsure policy is Ask and multiple accounts exist.
        assert_eq!(
            resolve_connector_account(
                &rules,
                &AccountResolutionInput {
                    is_read: false,
                    available_connections: &avail,
                    ..AccountResolutionInput::default()
                }
            ),
            RoutingDecision::Ask {
                candidates: vec!["gmail:personal".to_owned(), "gmail:work".to_owned()],
            }
        );

        // 4c. Writes use default when unsure policy is Default.
        let use_default = routing(
            &["gmail:work", "gmail:personal"],
            true,
            WhenUnsurePolicy::Default,
        );
        assert_eq!(
            resolve_connector_account(
                &use_default,
                &AccountResolutionInput {
                    is_read: false,
                    available_connections: &avail,
                    ..AccountResolutionInput::default()
                }
            ),
            RoutingDecision::Selected {
                connection_id: "gmail:work".to_owned(),
                reason: "default",
            }
        );
    }
}
