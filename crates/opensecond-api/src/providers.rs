//! `/api/providers`: every provider instance on every device, with its health.
//!
//! A provider instance is one configured agent runtime on one device: a Claude login in its
//! folder, the ACP agent, an API key. Its `id` is stable and is how sessions and the apps name
//! it; `driver` says what kind of runtime it is. Each runner keeps its instances in its own
//! providers file and reports them with their health (the program's version and whether its
//! login works); the server gathers them across devices.
//!
//! `GET /api/providers` lists the drivers this server knows and every instance.
//! `PATCH /api/providers/{device}/{id}` changes an instance's label, accent or whether it may be
//! picked; the runner that holds it writes the change. Both need a signed-in device.
//!
//! `POST /api/providers` adds an instance on a device ([`ProviderCreate`]);
//! `PUT /api/providers/{device}/{id}` changes its whole configuration ([`ProviderWrite`]) and
//! `DELETE` removes it. Secrets (an API key, a sensitive variable) are write-only: they go to the
//! device's secret store and come back only as [`SecretState`] (set, and a masked hint).
//! [`picker`] is the composer's model picker (`GET /api/rooms/{id}/picker`).
//!
//! A runner serves its own part as `GET /providers` and `PUT /providers/{id}` (the same
//! [`ProviderInstance`] rows and [`ProviderPatch`] body), and says which engines it has as
//! [`EngineInfo`] rows in its info and on `GET /api/runners`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::open_enum::open_enum;
use crate::time::Timestamp;

pub mod picker;
pub mod registry;

open_enum! {
    /// A kind of agent runtime.
    pub enum ProviderDriver {
        /// Claude Code on a subscription login.
        Claude = "claude",
        /// An agent spoken to over the Agent Client Protocol.
        Acp = "acp",
        /// `OpenAI` Codex CLI (`codex app-server`).
        Codex = "codex",
        /// `OpenCode` server (`opencode serve`).
        OpenCode = "opencode",
        /// Claude Code paid per token (an API key, AWS Bedrock).
        Http = "http",
    }
}

open_enum! {
    /// Whether an instance's login works.
    pub enum ProviderAuth {
        /// It is signed in.
        Authenticated = "authenticated",
        /// It is not signed in.
        Unauthenticated = "unauthenticated",
        /// Not known yet, or the driver can't say.
        Unknown = "unknown",
    }
}

open_enum! {
    /// How much an agent may do without asking, least first. The server clamps every mode it
    /// is sent to the driver's, the instance's and the owner's ceiling.
    pub enum AccessMode {
        /// Asks before every edit and command.
        Supervised = "supervised",
        /// Edits files on its own; asks before commands.
        AutoEdits = "auto-edits",
        /// Edits and runs commands on its own; asks for what its policy marks risky.
        Auto = "auto",
        /// Never asks.
        Full = "full",
    }
}

open_enum! {
    /// How a config field is entered.
    pub enum FieldControl {
        /// A line of text.
        Text = "text",
        /// A program or folder on the device.
        Path = "path",
        /// Literal arguments, one per row.
        Args = "args",
        /// Words (model ids), one per row.
        List = "list",
        /// A write-only value: sent once, never shown again.
        Secret = "secret",
        /// One of `options`.
        Select = "select",
    }
}

open_enum! {
    /// Where a config field lives.
    pub enum FieldScope {
        /// On the device that runs the instance.
        Device = "device",
        /// Wherever the instance runs.
        Shared = "shared",
    }
}

/// One choice of a select field or option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Choice {
    /// The value written.
    pub value: String,
    /// Its name in words.
    pub label: String,
}

/// A field shown only while another field has one of some values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct VisibleWhen {
    /// The other field's key.
    pub key: String,
    /// The values that show this one.
    pub any_of: Vec<String>,
}

/// One field of a driver's configuration: the apps render forms from these alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProviderField {
    /// Its key in an instance's `config` (or `secrets`, for a secret).
    pub key: String,
    /// Its label.
    pub title: String,
    /// A sentence on what it does.
    pub help: String,
    /// What an empty field shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// How it is entered.
    pub control: FieldControl,
    /// A select's choices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Choice>,
    /// Where it lives.
    pub scope: FieldScope,
    /// Whether an instance needs it.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub required: bool,
    /// When it is shown; always, when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_when: Option<VisibleWhen>,
}

/// A config field's value: a line of text, or a list of words (`args`, `models`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ConfigValue {
    /// Text; an empty one clears an optional field, or a secret.
    Text(String),
    /// A list of words.
    List(Vec<String>),
}

/// What the apps see of a secret: never its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SecretState {
    /// Whether one is set.
    pub set: bool,
    /// A masked hint (`sk-a••••`, or `••••` for a short one); left out when not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// One of an instance's environment variables, as the apps see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct EnvView {
    /// Its name.
    pub name: String,
    /// Whether its value is in the device's secret store (and so never shown).
    pub sensitive: bool,
    /// Its value, when it isn't sensitive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// A sensitive one's state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<SecretState>,
}

/// One environment variable in a write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct EnvWrite {
    /// Its name: letters, digits and `_`. Names that change how programs load or where they
    /// look (`LD_*`, `DYLD_*`, `PATH`, `NODE_OPTIONS`…) are refused.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 128)))]
    pub name: String,
    /// Its value. Left out for a sensitive one already set: it keeps its value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 32768))))]
    pub value: Option<String>,
    /// Whether it goes to the device's secret store.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub sensitive: bool,
}

open_enum! {
    /// Where an instance's record is kept.
    pub enum ProviderSource {
        /// A runner's providers file.
        Runner = "runner",
        /// The server's own agent accounts.
        Server = "server",
    }
}

/// What a device last found out about an instance's runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProviderHealth {
    /// Whether its program is installed.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub installed: bool,
    /// Its program's version, as the program says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Its login.
    pub auth: ProviderAuth,
    /// A word on the login: its plan, or why it isn't signed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_detail: Option<String>,
    /// When it was looked at; left out when not yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<Timestamp>,
    /// What went wrong the last time, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Default for ProviderHealth {
    fn default() -> Self {
        Self {
            installed: false,
            version: None,
            auth: ProviderAuth::Unknown,
            auth_detail: None,
            checked_at: None,
            error: None,
        }
    }
}

/// One provider instance on one device. Never a key, a folder or a token.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProviderInstance {
    /// Its id, stable: how sessions and the apps name it.
    pub id: String,
    /// Its driver.
    pub driver: ProviderDriver,
    /// Continuation family key for failover pool compatibility.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub continuation_family: String,
    /// The device it runs on: a runner's name, or `server`.
    pub device: String,
    /// Its name in words.
    pub label: String,
    /// Its badge letters, from its label.
    pub initials: String,
    /// Its colour, `#rrggbb`; left out for a neutral badge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Whether it may be picked.
    pub enabled: bool,
    /// Its place in the failover order (lower first; left out: after every numbered one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i64>,
    /// The work groups it takes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    /// Whether it takes only its groups' work.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub groups_only: bool,
    /// Whether it is opt-in only inside a pool.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opt_in: bool,
    /// 5-hour usage percentage (`0..100`), when known.
    #[serde(default, rename = "used5h", skip_serializing_if = "Option::is_none")]
    pub used_5h: Option<f64>,
    /// 7-day usage percentage (`0..100`), when known.
    #[serde(default, rename = "used7d", skip_serializing_if = "Option::is_none")]
    pub used_7d: Option<f64>,
    /// Cooldown expiry timestamp when currently limited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limited_until: Option<Timestamp>,
    /// Short reason for current cooldown, if limited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limited_why: Option<String>,
    /// Its health.
    pub health: ProviderHealth,
    /// Where its record is kept.
    pub source: ProviderSource,
    /// Its config fields that are set, by key; never a secret.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub config: BTreeMap<String, ConfigValue>,
    /// Its secret fields, by key: whether each is set, never its value.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub secrets: BTreeMap<String, SecretState>,
    /// Its environment variables.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<EnvView>,
    /// The access modes it may run with; left out: all of its driver's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modes: Vec<AccessMode>,
    /// ACP Registry provenance, pinned version, and update status, when installed from the
    /// registry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<registry::ProviderRegistryInfo>,
    /// Models this instance offers, with display names and options (Effort, Thinking level).
    /// Populated by the server on `GET /api/providers`; omitted by runners.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<picker::PickerModel>,
    /// Whether a room can run on this instance right now (`GET /api/providers`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<bool>,
    /// Why this instance cannot run right now when `available == Some(false)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Access modes this driver/instance offers, marked allowed/refused under the owner's ceiling.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mode_choices: Vec<picker::ModeChoice>,
}

/// What a driver is, for the apps to render.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProviderDescriptor {
    /// The driver.
    pub driver: ProviderDriver,
    /// Its name in words.
    pub label: String,
    /// Whether a device may hold more than one instance of it.
    pub multi_instance: bool,
    /// Model-id prefixes its agent runs without an instance listing them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_prefixes: Vec<String>,
    /// A sentence on it, under its name in the Add provider wizard.
    pub description: String,
    /// Whether the wizard shows it first.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub featured: bool,
    /// Its instances' config fields, in the order a form lists them.
    pub fields: Vec<ProviderField>,
    /// Whether its instances take environment variables.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub env: bool,
    /// The access modes it can honour, least first.
    pub modes: Vec<AccessMode>,
}

/// `GET /api/providers`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProvidersPage {
    /// The drivers this server knows, in the order the apps list them.
    pub descriptors: Vec<ProviderDescriptor>,
    /// Every instance: the server's own first, then each runner's by its name, each in its
    /// failover order.
    pub instances: Vec<ProviderInstance>,
    /// Devices that didn't answer, by name; their instances are missing from the list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreachable: Vec<String>,
    /// Runners a provider can be added on: every runner the server knows, by name, never the
    /// server itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<String>,
    /// The owner's access-mode ceiling for rooms (`GET /api/providers`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ceiling: Option<AccessMode>,
}

/// `PATCH /api/providers/{device}/{id}` (and a runner's `PUT /providers/{id}`): each field
/// given replaces the instance's. Its id, driver and login never change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ProviderPatch {
    /// Whether it may be picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enabled: Option<bool>,
    /// Its name in words, 1 to 60 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(chars, min = 1, max = 60))))]
    pub label: Option<String>,
    /// Its colour, `#rrggbb`; an empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 7))))]
    pub accent: Option<String>,
    /// Failover priority order (lower tried first).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub order: Option<i64>,
    /// Work groups it takes inside a pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 32))))]
    pub groups: Option<Vec<String>>,
    /// Whether it takes only its groups' work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub groups_only: Option<bool>,
    /// Whether it is opt-in only inside a pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub opt_in: Option<bool>,
}

/// `PUT /api/providers/{device}/{id}` (and a runner's `PUT /providers/{id}`): each part given
/// replaces the instance's. A [`ProviderPatch`] is one too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ProviderWrite {
    /// Whether it may be picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enabled: Option<bool>,
    /// Its name in words, 1 to 60 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(chars, min = 1, max = 60))))]
    pub label: Option<String>,
    /// Its colour, `#rrggbb`; an empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 7))))]
    pub accent: Option<String>,
    /// Config fields by key (its driver's `fields`); one left out keeps its value, an empty
    /// text clears it. A secret field's text goes to the device's secret store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub config: Option<BTreeMap<String, ConfigValue>>,
    /// Its whole environment, replacing the one it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub env: Option<Vec<EnvWrite>>,
    /// The access modes it may run with; all of its driver's when every one is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub modes: Option<Vec<AccessMode>>,
    /// Failover priority order (lower tried first).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub order: Option<i64>,
    /// Work groups it takes inside a pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 32))))]
    pub groups: Option<Vec<String>>,
    /// Whether it takes only its groups' work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub groups_only: Option<bool>,
    /// Whether it is opt-in only inside a pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub opt_in: Option<bool>,
}

/// `POST /api/providers`: a new instance on a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ProviderCreate {
    /// The runner to add it on.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 128)))]
    pub device: String,
    /// Its id: a letter or digit, then up to 63 letters, digits, `-` and `_`. Left out: one is
    /// made from its label (`_2` and on when taken).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 64))))]
    pub id: Option<String>,
    /// Its driver.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub driver: ProviderDriver,
    /// Its label, accent, config, environment and modes; the label is required.
    #[serde(flatten)]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub write: ProviderWrite,
}

/// A runner's `POST /providers`: the instance to add, its id already chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NewProvider {
    /// Its id.
    pub id: String,
    /// Its driver.
    pub driver: ProviderDriver,
    /// Its label, accent, config, environment and modes.
    #[serde(flatten)]
    pub write: ProviderWrite,
}

/// A runner's `GET /providers`: its own instances, in failover order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RunnerProviders {
    /// Its instances.
    pub instances: Vec<ProviderInstance>,
}

/// One engine a runner has, as its info and `GET /api/runners` say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct EngineInfo {
    /// Its driver.
    pub kind: ProviderDriver,
    /// Whether sessions can run on it now.
    pub available: bool,
    /// Whether its program is installed; left out when the runner can't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<bool>,
    /// Its program's version; left out when not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Its command, as configured (ACP).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The models it said it has, or is configured to run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_instance_reads_and_writes_camel_case() {
        let wire = json!({
            "id": "dev4", "driver": "claude", "device": "pc", "label": "Team Max 4",
            "initials": "TM", "accent": "#c2410c", "enabled": false, "order": 1,
            "groups": ["client"], "groupsOnly": true,
            "health": { "installed": true, "version": "2.1.341", "auth": "authenticated",
                        "authDetail": "max", "checkedAt": "2026-12-10T10:00:00Z" },
            "source": "runner"
        });
        let i: ProviderInstance = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(i.driver, ProviderDriver::Claude);
        assert!(i.groups_only && !i.enabled);
        assert_eq!(serde_json::to_value(&i).unwrap(), wire);
    }

    #[test]
    fn config_secrets_and_env_never_carry_a_secret_value() {
        let wire = json!({
            "id": "dsh", "driver": "acp", "device": "pc", "label": "Dev shell",
            "initials": "DS", "enabled": true,
            "health": { "installed": true, "auth": "unknown" }, "source": "runner",
            "config": { "command": "dsh", "args": ["acp", "--fast"] },
            "env": [
                { "name": "OPENAI_API_KEY", "sensitive": true,
                  "secret": { "set": true, "hint": "sk-a••••" } },
                { "name": "LOG", "sensitive": false, "value": "info" }
            ],
            "modes": ["supervised", "auto-edits"]
        });
        let i: ProviderInstance = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(
            i.config["args"],
            ConfigValue::List(vec!["acp".to_owned(), "--fast".to_owned()])
        );
        assert_eq!(i.modes, [AccessMode::Supervised, AccessMode::AutoEdits]);
        assert_eq!(serde_json::to_value(&i).unwrap(), wire);
    }

    #[test]
    fn a_create_flattens_its_write() {
        let c: ProviderCreate = serde_json::from_value(json!({
            "device": "pc", "driver": "acp", "label": "Dev shell",
            "config": { "command": "dsh" },
            "env": [{ "name": "KEY", "value": "v", "sensitive": true }]
        }))
        .unwrap();
        assert_eq!(c.id, None);
        assert_eq!(c.write.label.as_deref(), Some("Dev shell"));
        assert!(c.write.env.as_ref().unwrap()[0].sensitive);
        // A P1 patch body is a write.
        let w: ProviderWrite = serde_json::from_value(json!({ "enabled": false })).unwrap();
        assert_eq!(w.enabled, Some(false));
    }

    #[test]
    fn an_unknown_driver_is_kept() {
        let e: EngineInfo =
            serde_json::from_value(json!({ "kind": "muse", "available": false })).unwrap();
        assert_eq!(e.kind.as_str(), "muse");
        assert!(!e.kind.is_known());
    }

    #[test]
    fn a_patch_leaves_out_what_it_does_not_change() {
        let p = ProviderPatch {
            enabled: Some(true),
            ..ProviderPatch::default()
        };
        assert_eq!(
            serde_json::to_value(&p).unwrap(),
            json!({ "enabled": true })
        );
    }
}
