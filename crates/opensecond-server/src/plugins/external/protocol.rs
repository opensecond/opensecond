//! Wire manifest parsing, capability/hook validation, MCP tool schema validation, and safe
//! declarative UI slot payload sanitization (`ADR 0042` Phase 3).

use std::borrow::Cow;
use std::collections::HashSet;

use opensecond_api::plugins::{
    ExternalPluginToolInfo, ExternalSlotBlock, ExternalSlotPayload, PluginSlotKind as ApiSlotKind,
    PluginUiSlot,
};
use opensecond_plugin_sdk::{
    Capability, HookKind, PluginManifest, PluginSlotKind, ToolScope, UiSlotDecl, is_valid_plugin_id,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use super::ssrf::{
    ExternalPluginError, join_endpoint_path, validate_loopback_base_url, validate_relative_path,
};

const MAX_SLOT_BLOCKS: usize = 32;
const MAX_SLOT_LIST_ITEMS: usize = 50;
const MAX_SLOT_STRING_LEN: usize = 2000;

/// Wire JSON representation of a UI slot returned by an external plugin's `/manifest`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExternalUiSlotWire {
    pub(crate) slot: String,
    pub(crate) slot_id: String,
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) description: Option<String>,
    #[serde(default)]
    pub(crate) route: Option<String>,
    #[serde(default)]
    pub(crate) priority: i16,
}

/// Wire JSON representation of an MCP tool advertised by `/manifest` or MCP `tools/list`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExternalToolWire {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) description: String,
    #[serde(default)]
    pub(crate) scopes: Vec<String>,
    #[serde(default)]
    pub(crate) input_schema: Option<Value>,
}

/// Wire JSON manifest served by an external plugin's `GET /manifest` endpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExternalManifestWire {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) version: String,
    #[serde(default)]
    pub(crate) description: String,
    #[serde(default)]
    pub(crate) capabilities: Vec<String>,
    #[serde(default)]
    pub(crate) hooks: Vec<String>,
    #[serde(default)]
    pub(crate) ui_slots: Vec<ExternalUiSlotWire>,
    #[serde(default)]
    pub(crate) mcp_endpoint: Option<String>,
    #[serde(default)]
    pub(crate) tools: Vec<ExternalToolWire>,
    #[serde(default)]
    pub(crate) settings_schema: Option<String>,
}

/// Validated UI slot contribution owned by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidatedUiSlot {
    pub(crate) slot: PluginSlotKind,
    pub(crate) slot_id: String,
    pub(crate) title: String,
    pub(crate) description: Option<String>,
    pub(crate) route: Option<String>,
    pub(crate) priority: i16,
}

impl ValidatedUiSlot {
    pub(crate) fn to_sdk(&self) -> UiSlotDecl {
        UiSlotDecl {
            slot: self.slot,
            slot_id: Cow::Owned(self.slot_id.clone()),
            title: Cow::Owned(self.title.clone()),
            description: self.description.clone().map(Cow::Owned),
            route: self.route.clone().map(Cow::Owned),
            priority: self.priority,
        }
    }

    pub(crate) fn to_api(&self) -> PluginUiSlot {
        PluginUiSlot {
            slot: match self.slot {
                PluginSlotKind::ChatRightRail => ApiSlotKind::ChatRightRail,
                PluginSlotKind::SidebarSection => ApiSlotKind::SidebarSection,
                PluginSlotKind::TaskBadge => ApiSlotKind::TaskBadge,
                PluginSlotKind::CommandPalette => ApiSlotKind::CommandPalette,
                PluginSlotKind::SettingsPanel => ApiSlotKind::SettingsPanel,
            },
            slot_id: self.slot_id.clone(),
            title: self.title.clone(),
            description: self.description.clone(),
            route: self.route.clone(),
            priority: self.priority,
        }
    }
}

/// Validated MCP tool descriptor owned by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidatedExternalTool {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) scopes: Vec<ToolScope>,
    pub(crate) input_schema: Value,
}

impl ValidatedExternalTool {
    pub(crate) fn to_api(&self) -> ExternalPluginToolInfo {
        ExternalPluginToolInfo {
            name: self.name.clone(),
            description: self.description.clone(),
            scopes: self
                .scopes
                .iter()
                .map(|scope| scope.as_str().to_owned())
                .collect(),
        }
    }
}

/// Stored snapshot persisted inside `external_plugins.manifest_json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredManifestSnapshot {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) description: String,
    #[serde(default)]
    pub(crate) capabilities: Vec<String>,
    #[serde(default)]
    pub(crate) hooks: Vec<String>,
    #[serde(default)]
    pub(crate) ui_slots: Vec<ExternalUiSlotWire>,
    #[serde(default)]
    pub(crate) mcp_endpoint: Option<String>,
    #[serde(default)]
    pub(crate) tools: Vec<ExternalToolWire>,
    #[serde(default)]
    pub(crate) settings_schema: Option<String>,
}

/// Fully validated external manifest ready for DB persistence or `ExternalPluginAdapter`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidatedExternalManifest {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) description: String,
    pub(crate) capabilities: Vec<Capability>,
    pub(crate) hooks: Vec<HookKind>,
    pub(crate) ui_slots: Vec<ValidatedUiSlot>,
    pub(crate) mcp_endpoint: Option<Url>,
    pub(crate) tools: Vec<ValidatedExternalTool>,
    pub(crate) settings_schema: Option<String>,
}

impl ValidatedExternalManifest {
    pub(crate) fn capability_names(&self) -> Vec<String> {
        self.capabilities
            .iter()
            .map(|c| c.as_str().to_owned())
            .collect()
    }

    pub(crate) fn hook_names(&self) -> Vec<String> {
        self.hooks.iter().map(|h| h.as_str().to_owned()).collect()
    }

    pub(crate) fn to_snapshot_json(&self) -> Result<String, ExternalPluginError> {
        let snapshot = StoredManifestSnapshot {
            id: self.id.clone(),
            name: self.name.clone(),
            version: self.version.clone(),
            description: self.description.clone(),
            capabilities: self.capability_names(),
            hooks: self.hook_names(),
            ui_slots: self
                .ui_slots
                .iter()
                .map(|slot| ExternalUiSlotWire {
                    slot: slot.slot.as_str().to_owned(),
                    slot_id: slot.slot_id.clone(),
                    title: slot.title.clone(),
                    description: slot.description.clone(),
                    route: slot.route.clone(),
                    priority: slot.priority,
                })
                .collect(),
            mcp_endpoint: self.mcp_endpoint.as_ref().map(|u| u.as_str().to_owned()),
            tools: self
                .tools
                .iter()
                .map(|tool| ExternalToolWire {
                    name: tool.name.clone(),
                    description: tool.description.clone(),
                    scopes: tool.scopes.iter().map(|s| s.as_str().to_owned()).collect(),
                    input_schema: Some(tool.input_schema.clone()),
                })
                .collect(),
            settings_schema: self.settings_schema.clone(),
        };
        serde_json::to_string(&snapshot)
            .map_err(|err| ExternalPluginError::InvalidManifest(err.to_string()))
    }

    pub(crate) fn from_snapshot_json(
        raw: &str,
        base_url: &Url,
        mcp_override: Option<&str>,
    ) -> Result<Self, ExternalPluginError> {
        let wire: ExternalManifestWire = serde_json::from_str(raw)
            .map_err(|err| ExternalPluginError::InvalidManifest(err.to_string()))?;
        validate_manifest(wire, base_url, mcp_override, &HashSet::new())
    }

    /// Builds an SDK [`PluginManifest`] filtered strictly to the explicitly `approved`
    /// capability list. Unapproved plugins expose zero capabilities and zero hooks.
    pub(crate) fn to_approved_sdk_manifest(&self, approved_names: &[String]) -> PluginManifest {
        let approved_set: HashSet<&str> = approved_names.iter().map(String::as_str).collect();
        let approved_caps: Vec<Capability> = self
            .capabilities
            .iter()
            .copied()
            .filter(|cap| approved_set.contains(cap.as_str()))
            .collect();
        let approved_hooks: Vec<HookKind> = self
            .hooks
            .iter()
            .copied()
            .filter(|hook| approved_caps.contains(&hook.required_capability()))
            .collect();
        let ui_slots: Vec<UiSlotDecl> = self.ui_slots.iter().map(ValidatedUiSlot::to_sdk).collect();

        PluginManifest {
            id: Cow::Owned(self.id.clone()),
            name: Cow::Owned(self.name.clone()),
            version: Cow::Owned(self.version.clone()),
            description: Cow::Owned(self.description.clone()),
            capabilities: Cow::Owned(approved_caps),
            hooks: Cow::Owned(approved_hooks),
            migrations: Cow::Borrowed(&[]),
            ui_slots: Cow::Owned(ui_slots),
            settings_schema: self.settings_schema.clone().map(Cow::Owned),
            default_enabled: false,
        }
    }
}

/// Validates an external manifest wire payload against microkernel rules, built-in reserved IDs,
/// hook/capability consistency, and loopback MCP URL constraints.
///
/// # Errors
///
/// [`ExternalPluginError`] when any field, capability, hook, slot, tool, or URL is invalid.
pub(crate) fn validate_manifest(
    wire: ExternalManifestWire,
    base_url: &Url,
    mcp_override: Option<&str>,
    reserved_ids: &HashSet<String>,
) -> Result<ValidatedExternalManifest, ExternalPluginError> {
    let id = wire.id.trim().to_owned();
    if !is_valid_plugin_id(&id) {
        return Err(ExternalPluginError::InvalidManifest(format!(
            "invalid plugin id '{id}'; expected [a-z0-9][a-z0-9_-]*"
        )));
    }
    if id == "external" || reserved_ids.contains(&id) {
        return Err(ExternalPluginError::AlreadyInstalled(id));
    }

    let name = trim_bounded(&wire.name, "name", 1, 120)?;
    let version = trim_bounded(&wire.version, "version", 1, 64)?;
    let description = trim_bounded(&wire.description, "description", 0, 500)?;

    let (capabilities, cap_set) = parse_manifest_capabilities(wire.capabilities)?;
    let hooks = parse_manifest_hooks(wire.hooks, &cap_set)?;
    let ui_slots = parse_manifest_slots(wire.ui_slots)?;

    let mcp_raw = mcp_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            wire.mcp_endpoint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let mcp_endpoint = match mcp_raw {
        Some(raw) if raw.starts_with('/') => Some(join_endpoint_path(base_url, raw)?),
        Some(raw) => Some(validate_loopback_base_url(raw)?),
        None if cap_set.contains(&Capability::RegisterTools) => {
            Some(join_endpoint_path(base_url, "/mcp")?)
        }
        None => None,
    };

    let tools = validate_tools(wire.tools, cap_set.contains(&Capability::RegisterTools))?;
    let settings_schema = wire.settings_schema.and_then(|s| {
        let trimmed = s.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    });

    Ok(ValidatedExternalManifest {
        id,
        name,
        version,
        description,
        capabilities,
        hooks,
        ui_slots,
        mcp_endpoint,
        tools,
        settings_schema,
    })
}

fn parse_manifest_capabilities(
    raw_caps: Vec<String>,
) -> Result<(Vec<Capability>, HashSet<Capability>), ExternalPluginError> {
    let mut capabilities = Vec::new();
    let mut cap_set = HashSet::new();
    for raw_cap in raw_caps {
        let trimmed = raw_cap.trim();
        let Some(cap) = Capability::from_str_name(trimmed) else {
            return Err(ExternalPluginError::InvalidManifest(format!(
                "unknown capability '{trimmed}'"
            )));
        };
        if cap == Capability::WriteWorkEvidence {
            return Err(ExternalPluginError::InvalidManifest(
                "capability 'write_work_evidence' is for built-in inbound connectors only"
                    .to_owned(),
            ));
        }
        if cap_set.insert(cap) {
            capabilities.push(cap);
        }
    }
    Ok((capabilities, cap_set))
}

fn parse_manifest_hooks(
    raw_hooks: Vec<String>,
    cap_set: &HashSet<Capability>,
) -> Result<Vec<HookKind>, ExternalPluginError> {
    let mut hooks = Vec::new();
    let mut hook_set = HashSet::new();
    for raw_hook in raw_hooks {
        let trimmed = raw_hook.trim();
        let Some(hook) = HookKind::from_str_name(trimmed) else {
            return Err(ExternalPluginError::InvalidManifest(format!(
                "unknown hook '{trimmed}'"
            )));
        };
        if hook == HookKind::WakeGate {
            return Err(ExternalPluginError::InvalidManifest(
                "hook 'wake_gate' is for built-in plugins only".to_owned(),
            ));
        }
        if hook == HookKind::BeforeTurnCompact {
            return Err(ExternalPluginError::InvalidManifest(
                "hook 'before_turn_compact' is for built-in plugins only".to_owned(),
            ));
        }
        let req_cap = hook.required_capability();
        if !cap_set.contains(&req_cap) {
            return Err(ExternalPluginError::InvalidManifest(format!(
                "hook '{}' requires capability '{}'",
                hook.as_str(),
                req_cap.as_str()
            )));
        }
        if hook_set.insert(hook) {
            hooks.push(hook);
        }
    }
    Ok(hooks)
}

fn parse_manifest_slots(
    raw_slots: Vec<ExternalUiSlotWire>,
) -> Result<Vec<ValidatedUiSlot>, ExternalPluginError> {
    let mut ui_slots = Vec::with_capacity(raw_slots.len());
    let mut slot_ids = HashSet::new();
    for slot_wire in raw_slots {
        let slot_name = slot_wire.slot.trim();
        let Some(slot_kind) = PluginSlotKind::from_str_name(slot_name) else {
            return Err(ExternalPluginError::InvalidManifest(format!(
                "unknown ui_slot kind '{slot_name}'"
            )));
        };
        let slot_id = trim_bounded(&slot_wire.slot_id, "slotId", 1, 64)?;
        if !slot_ids.insert(slot_id.clone()) {
            return Err(ExternalPluginError::InvalidManifest(format!(
                "duplicate slotId '{slot_id}'"
            )));
        }
        let title = trim_bounded(&slot_wire.title, "slot.title", 1, 120)?;
        let slot_desc = match slot_wire.description {
            Some(d) if !d.trim().is_empty() => Some(trim_bounded(&d, "slot.description", 1, 500)?),
            _ => None,
        };
        let route = match slot_wire.route {
            Some(r) if !r.trim().is_empty() => Some(validate_relative_path(r.trim())?),
            _ => None,
        };
        ui_slots.push(ValidatedUiSlot {
            slot: slot_kind,
            slot_id,
            title,
            description: slot_desc,
            route,
            priority: slot_wire.priority,
        });
    }
    Ok(ui_slots)
}

/// Validates tool descriptors either from `/manifest` or MCP `tools/list`.
///
/// # Errors
///
/// [`ExternalPluginError::InvalidManifest`] when tools violate naming, scope, schema, or
/// capability rules.
pub(crate) fn validate_tools(
    raw_tools: Vec<ExternalToolWire>,
    has_register_tools: bool,
) -> Result<Vec<ValidatedExternalTool>, ExternalPluginError> {
    if raw_tools.is_empty() {
        return Ok(Vec::new());
    }
    if !has_register_tools {
        return Err(ExternalPluginError::InvalidManifest(
            "declaring tools requires the 'register_tools' capability".to_owned(),
        ));
    }
    let mut validated = Vec::with_capacity(raw_tools.len());
    let mut seen_names = HashSet::new();
    for tool in raw_tools {
        let name = trim_bounded(&tool.name, "tool.name", 1, 64)?;
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(ExternalPluginError::InvalidManifest(format!(
                "invalid tool name '{name}'; expected [A-Za-z0-9_-]+"
            )));
        }
        if !seen_names.insert(name.clone()) {
            return Err(ExternalPluginError::InvalidManifest(format!(
                "duplicate tool name '{name}'"
            )));
        }
        let description = if tool.description.trim().is_empty() {
            format!("External MCP tool {name}")
        } else {
            trim_bounded(&tool.description, "tool.description", 1, 1000)?
        };
        let mut scopes = Vec::new();
        for raw_scope in tool.scopes {
            let trimmed = raw_scope.trim();
            let Some(scope) = ToolScope::from_str_name(trimmed) else {
                return Err(ExternalPluginError::InvalidManifest(format!(
                    "unknown tool scope '{trimmed}' on tool '{name}'"
                )));
            };
            if !scopes.contains(&scope) {
                scopes.push(scope);
            }
        }
        if scopes.is_empty() {
            scopes.push(ToolScope::Room);
        }
        let input_schema = match tool.input_schema {
            Some(Value::Object(obj)) => Value::Object(obj),
            Some(_) => {
                return Err(ExternalPluginError::InvalidManifest(format!(
                    "tool '{name}' inputSchema must be a JSON object"
                )));
            }
            None => json!({ "type": "object", "properties": {} }),
        };
        validated.push(ValidatedExternalTool {
            name,
            description,
            scopes,
            input_schema,
        });
    }
    Ok(validated)
}

/// Parses JSON array of approved capability wire strings stored in SQLite.
#[must_use]
pub(crate) fn parse_string_list(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

/// Validates and sanitizes a declarative [`ExternalSlotPayload`] JSON body returned by an external
/// plugin slot/proxy route. Returns `None` if `value` is not a valid v1 declarative payload.
#[must_use]
pub(crate) fn validate_slot_payload(value: &Value) -> Option<ExternalSlotPayload> {
    let payload: ExternalSlotPayload = serde_json::from_value(value.clone()).ok()?;
    if payload.version != 1 || payload.blocks.len() > MAX_SLOT_BLOCKS {
        return None;
    }
    if payload
        .title
        .as_deref()
        .is_some_and(|s| s.len() > MAX_SLOT_STRING_LEN)
        || payload
            .subtitle
            .as_deref()
            .is_some_and(|s| s.len() > MAX_SLOT_STRING_LEN)
        || payload
            .badge
            .as_ref()
            .is_some_and(|b| b.label.len() > MAX_SLOT_STRING_LEN)
    {
        return None;
    }

    for block in &payload.blocks {
        match block {
            ExternalSlotBlock::Text { text, .. } | ExternalSlotBlock::Notice { text, .. } => {
                if text.len() > MAX_SLOT_STRING_LEN {
                    return None;
                }
            }
            ExternalSlotBlock::Metrics { items } => {
                if items.len() > MAX_SLOT_LIST_ITEMS
                    || items.iter().any(|item| {
                        item.label.len() > MAX_SLOT_STRING_LEN
                            || item.value.len() > MAX_SLOT_STRING_LEN
                    })
                {
                    return None;
                }
            }
            ExternalSlotBlock::List { title, items } => {
                if title
                    .as_deref()
                    .is_some_and(|s| s.len() > MAX_SLOT_STRING_LEN)
                    || items.len() > MAX_SLOT_LIST_ITEMS
                    || items.iter().any(|item| {
                        item.label.len() > MAX_SLOT_STRING_LEN
                            || item
                                .detail
                                .as_deref()
                                .is_some_and(|s| s.len() > MAX_SLOT_STRING_LEN)
                            || item
                                .badge
                                .as_deref()
                                .is_some_and(|s| s.len() > MAX_SLOT_STRING_LEN)
                    })
                {
                    return None;
                }
            }
            ExternalSlotBlock::Badges { items } => {
                if items.len() > MAX_SLOT_LIST_ITEMS
                    || items.iter().any(|b| b.label.len() > MAX_SLOT_STRING_LEN)
                {
                    return None;
                }
            }
            ExternalSlotBlock::Action {
                label,
                path,
                capability,
                ..
            } => {
                if label.trim().is_empty() || label.len() > 120 {
                    return None;
                }
                if validate_relative_path(path).is_err() {
                    return None;
                }
                if let Some(cap) = capability
                    && Capability::from_str_name(cap).is_none()
                {
                    return None;
                }
            }
        }
    }

    Some(payload)
}

fn trim_bounded(
    raw: &str,
    field: &str,
    min_chars: usize,
    max_chars: usize,
) -> Result<String, ExternalPluginError> {
    let trimmed = raw.trim();
    let count = trimmed.chars().count();
    if count < min_chars || count > max_chars {
        return Err(ExternalPluginError::InvalidManifest(format!(
            "manifest field '{field}' must be {min_chars}..={max_chars} characters"
        )));
    }
    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_rejects_hook_without_matching_capability() {
        let base = validate_loopback_base_url("http://127.0.0.1:43120").unwrap();
        let wire = ExternalManifestWire {
            id: "ext-demo".to_owned(),
            name: "Ext Demo".to_owned(),
            version: "0.1.0".to_owned(),
            description: "Demo".to_owned(),
            capabilities: vec!["register_routes".to_owned()],
            hooks: vec!["before_turn_context".to_owned()],
            ui_slots: Vec::new(),
            mcp_endpoint: None,
            tools: Vec::new(),
            settings_schema: None,
        };
        let err = validate_manifest(wire, &base, None, &HashSet::new()).unwrap_err();
        assert!(matches!(err, ExternalPluginError::InvalidManifest(_)));
    }

    #[test]
    fn slot_payload_validator_rejects_unsafe_action_paths_and_unknown_versions() {
        assert!(
            validate_slot_payload(&json!({
                "version": 2,
                "blocks": []
            }))
            .is_none()
        );
        assert!(
            validate_slot_payload(&json!({
                "version": 1,
                "blocks": [
                    { "kind": "action", "label": "Go", "path": "../escape", "method": "POST" }
                ]
            }))
            .is_none()
        );
        assert!(
            validate_slot_payload(&json!({
                "version": 1,
                "title": "Status",
                "blocks": [
                    { "kind": "text", "text": "Ready" },
                    { "kind": "action", "label": "Refresh", "path": "/refresh", "method": "POST", "capability": "register_routes" }
                ]
            }))
            .is_some()
        );
    }
}
