//! Provider instances: what runs an agent, where, and how healthy it is.
//!
//! A *driver* is a kind of agent runtime (Claude Code, an ACP agent, a pay-per-token HTTP
//! endpoint). An *instance* is one configured copy of a driver on one device: a Claude login in
//! its folder, the ACP agent, an API key. Each instance has a stable [`InstanceId`], which is
//! the routing key: a model id never decides on its own which runtime takes it.
//!
//! Each runner keeps its instances in one file ([`ProviderRecord`] rows); the server gathers
//! them from every runner as [`ProviderInstanceView`]s. The owner changes an instance with a
//! [`ProviderPatch`] (its label, accent and whether it may be picked), which never changes its
//! id, its driver or where its login lives.
//!
//! These are pure types and rules with no I/O. With the `serde` feature they read and write as
//! camelCase JSON, which is the runner's file format.

use std::collections::BTreeMap;
use std::fmt;

use jiff::Timestamp;

pub mod acp_error;
pub mod compaction;
pub mod continuation;
pub mod models;
pub mod modes;
pub mod pools;
pub mod registry;
pub mod schema;
pub mod secrets;
pub mod write;

pub use acp_error::{AcpModelError, is_invalid_argument_error, is_not_found_error};
pub use compaction::{CompactionPolicy, IdleCompactionMode};
pub use continuation::{
    ContinuationOutcome, ContinuationStrategy, STARTED_AFRESH_PREFACE, claude_project_slug,
    claude_transcript_relpath, strategy_for,
};
pub use modes::{ModePolicy, ModeRefusal, ModeScope, RuntimeMode};
pub use pools::{InvalidPoolId, PoolError, PoolId, PoolMember, PoolPolicy};
pub use registry::{
    DEFAULT_REGISTRY_URL, REGISTRY_CDN_HOST, RegistryAgent, RegistryDistributionKind,
    RegistryIntegrity, RegistryManifest, RegistryPin, ResolvedDistribution, SandboxMode,
};
pub use schema::{Control, DRIVERS, FieldScope, FieldSpec, ProviderDescriptor, descriptor};
pub use secrets::{EnvEntry, EnvRefusal, SecretOp, SecretStore, build_minimal_env};
pub use write::{ConfigValue, EnvWrite, ProviderWrite, WriteError};

/// An instance's id: a letter or digit, then up to 63 letters, digits, `-` and `_`. Account ids
/// from before instances existed are ids as they are.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "String", into = "String"))]
pub struct InstanceId(String);

/// Text that isn't an instance id.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("an instance id is a letter or digit, then up to 63 letters, digits, - and _")]
pub struct InvalidInstanceId;

impl InstanceId {
    /// The id, if `id` is one.
    ///
    /// # Errors
    /// It is empty, longer than 64 characters, or holds something besides letters, digits, `-`
    /// and `_`, or starts with `-` or `_`.
    pub fn new(id: impl Into<String>) -> Result<Self, InvalidInstanceId> {
        let id = id.into();
        let ok = (1..=64).contains(&id.len())
            && id.starts_with(|c: char| c.is_ascii_alphanumeric())
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if ok {
            Ok(Self(id))
        } else {
            Err(InvalidInstanceId)
        }
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for InstanceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for InstanceId {
    type Error = InvalidInstanceId;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        Self::new(id)
    }
}

impl From<InstanceId> for String {
    fn from(id: InstanceId) -> Self {
        id.0
    }
}

/// A kind of agent runtime. The set is open: a word this version doesn't know is kept as
/// [`DriverKind::Other`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(from = "String", into = "String"))]
pub enum DriverKind {
    /// Claude Code on a subscription login, in its own folder.
    Claude,
    /// An agent spoken to over the Agent Client Protocol on stdio.
    Acp,
    /// `OpenAI` Codex CLI (`codex app-server`), with optional shadow home isolation.
    Codex,
    /// `OpenCode` HTTP server (`opencode serve` or external URL).
    OpenCode,
    /// Claude Code paid per token: an API key, or AWS Bedrock.
    Http,
    /// A kind this version doesn't know, as written.
    Other(String),
}

impl DriverKind {
    /// Its word.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Claude => "claude",
            Self::Acp => "acp",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Http => "http",
            Self::Other(w) => w,
        }
    }

    /// Whether an instance of it is a Claude Code account the runner's failover picks among.
    #[must_use]
    pub fn is_account(&self) -> bool {
        matches!(self, Self::Claude | Self::Http)
    }
}

impl From<String> for DriverKind {
    fn from(w: String) -> Self {
        match w.as_str() {
            "claude" => Self::Claude,
            "acp" => Self::Acp,
            "codex" => Self::Codex,
            "opencode" => Self::OpenCode,
            "http" => Self::Http,
            _ => Self::Other(w),
        }
    }
}

impl From<&str> for DriverKind {
    fn from(w: &str) -> Self {
        Self::from(w.to_owned())
    }
}

impl From<DriverKind> for String {
    fn from(k: DriverKind) -> Self {
        k.as_str().to_owned()
    }
}

impl fmt::Display for DriverKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The driver that runs `model`: an enabled instance (`acp`, `codex`, `opencode`) that lists
/// the model, else an ACP agent when the model matches its driver's families, else Codex when an
/// enabled Codex instance exists and the model matches Codex families; Claude Code otherwise. A
/// `[1m]`-style ending is not part of the id.
#[must_use]
pub fn driver_for_model<'a>(
    model: &str,
    instances: impl IntoIterator<Item = &'a ProviderRecord>,
) -> DriverKind {
    let id = model.split('[').next().unwrap_or(model);
    let collected: Vec<&ProviderRecord> = instances.into_iter().collect();
    if let Some(found) = collected.iter().copied().find(|i| {
        i.enabled
            && matches!(
                i.driver,
                DriverKind::Acp | DriverKind::Codex | DriverKind::OpenCode
            )
            && i.acp_models.iter().any(|m| m == model || m == id)
    }) {
        return found.driver.clone();
    }
    let acp_family = descriptor(&DriverKind::Acp)
        .is_some_and(|d| d.model_prefixes.iter().any(|p| id.starts_with(p)));
    if acp_family {
        return DriverKind::Acp;
    }
    let has_codex = collected
        .iter()
        .any(|i| i.enabled && i.driver == DriverKind::Codex);
    let codex_family = has_codex
        && descriptor(&DriverKind::Codex)
            .is_some_and(|d| d.model_prefixes.iter().any(|p| id.starts_with(p)));
    if codex_family {
        DriverKind::Codex
    } else {
        DriverKind::Claude
    }
}

/// The enabled non-Claude instance that runs `model`, if any.
#[must_use]
pub fn instance_for_model<'a>(
    model: &str,
    instances: &'a [ProviderRecord],
    default_acp: &str,
) -> Option<&'a ProviderRecord> {
    let id = model.split('[').next().unwrap_or(model);
    if let Some(listed) = instances.iter().find(|i| {
        i.enabled
            && matches!(
                i.driver,
                DriverKind::Acp | DriverKind::Codex | DriverKind::OpenCode
            )
            && i.acp_models.iter().any(|m| m == model || m == id)
    }) {
        return Some(listed);
    }
    if let Some(acp) = acp_instance_for_model(model, instances, default_acp) {
        return Some(acp);
    }
    let codex_family = descriptor(&DriverKind::Codex)
        .is_some_and(|d| d.model_prefixes.iter().any(|p| id.starts_with(p)));
    if codex_family {
        return instances
            .iter()
            .find(|i| i.enabled && i.driver == DriverKind::Codex);
    }
    None
}

/// Strips surrounding whitespace and trailing path separators so equivalent paths match across
/// POSIX and Windows formats.
fn normalize_family_key(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed == "/" || trimmed == "\\" {
        return trimmed;
    }
    let stripped = trimmed.trim_end_matches(['/', '\\']);
    if stripped.is_empty() {
        trimmed
    } else {
        stripped
    }
}

/// Stable continuation family key for transcript/resume compatibility across pool members.
///
/// All `claude` and `http` instances share `"claude"` because runner/server transcript relinking
/// bridges sessions across distinct `CLAUDE_CONFIG_DIR` folders. Codex instances share a family
/// when they point at the same `codex_home` (even with separate `shadow_home` auth folders).
#[must_use]
pub fn continuation_family(record: &ProviderRecord) -> String {
    match &record.driver {
        DriverKind::Claude | DriverKind::Http => "claude".to_owned(),
        DriverKind::Codex => {
            format!(
                "codex:{}",
                normalize_family_key(record.codex_home.as_deref().unwrap_or("~/.codex"))
            )
        }
        DriverKind::OpenCode => format!(
            "opencode:{}",
            normalize_family_key(record.server_url.as_deref().unwrap_or("local"))
        ),
        DriverKind::Acp => format!("acp:{}", record.id),
        DriverKind::Other(w) => format!("{w}:{}", record.id),
    }
}

/// The ACP instance that runs `model`: the first enabled one that lists it, else the enabled
/// instance with the id `default_acp` when the model is in the ACP driver's families. `None`
/// when no ACP instance runs it.
#[must_use]
pub fn acp_instance_for_model<'a>(
    model: &str,
    instances: &'a [ProviderRecord],
    default_acp: &str,
) -> Option<&'a ProviderRecord> {
    let id = model.split('[').next().unwrap_or(model);
    let enabled_acp = || {
        instances
            .iter()
            .filter(|i| i.driver == DriverKind::Acp && i.enabled)
    };
    enabled_acp()
        .find(|i| i.acp_models.iter().any(|m| m == model || m == id))
        .or_else(|| {
            let family = descriptor(&DriverKind::Acp)
                .is_some_and(|d| d.model_prefixes.iter().any(|p| id.starts_with(p)));
            family
                .then(|| enabled_acp().find(|i| i.id.as_str() == default_acp))
                .flatten()
        })
}

/// An instance's colour, `#rrggbb` in lower case.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "String", into = "String"))]
pub struct Accent(String);

/// Text that isn't a `#rrggbb` colour.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("an accent is a colour written #rrggbb")]
pub struct InvalidAccent;

impl Accent {
    /// The colour, if `hex` is `#rrggbb` (either case).
    ///
    /// # Errors
    /// It isn't.
    pub fn new(hex: &str) -> Result<Self, InvalidAccent> {
        let digits = hex.strip_prefix('#').ok_or(InvalidAccent)?;
        if digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()) {
            Ok(Self(format!("#{}", digits.to_ascii_lowercase())))
        } else {
            Err(InvalidAccent)
        }
    }

    /// `#rrggbb`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether black text reads better on it than white (WCAG relative luminance).
    #[must_use]
    pub fn wants_dark_text(&self) -> bool {
        let channel = |at: usize| {
            let v = f64::from(u8::from_str_radix(&self.0[at..at + 2], 16).unwrap_or(0)) / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let l = 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
        // Contrast with black (l + 0.05) / 0.05 beats white 1.05 / (l + 0.05) above ~0.179.
        l > 0.179
    }
}

impl TryFrom<String> for Accent {
    type Error = InvalidAccent;

    fn try_from(hex: String) -> Result<Self, Self::Error> {
        Self::new(&hex)
    }
}

impl From<Accent> for String {
    fn from(a: Accent) -> Self {
        a.0
    }
}

/// The badge letters of a label: the first letters of its first two words, or its first two
/// letters when it is one word ("Personal Claude" → "PC", "Gemini" → "GE").
#[must_use]
pub fn initials(label: &str) -> String {
    let words: Vec<&str> = label
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let letters: String = match words.as_slice() {
        [] => "?".to_owned(),
        [one] => one.chars().take(2).collect(),
        [a, b, ..] => a.chars().take(1).chain(b.chars().take(1)).collect(),
    };
    letters.to_uppercase()
}

/// How a pay-per-token instance reaches the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum HttpEndpoint {
    /// An Anthropic-compatible API key.
    #[default]
    Api,
    /// AWS Bedrock.
    Bedrock,
}

/// One instance as its runner keeps it (a row of its providers file). Fields a driver doesn't
/// use stay empty.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct ProviderRecord {
    /// Its id: how sessions, the server and the apps name it. Never changes.
    pub id: InstanceId,
    /// Its driver.
    pub driver: DriverKind,
    /// Its name in words.
    pub label: String,
    /// Its colour in the apps (none: a neutral badge).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub accent: Option<Accent>,
    /// False: listed, never picked or looked at.
    #[cfg_attr(
        feature = "serde",
        serde(default = "yes", skip_serializing_if = "is_true")
    )]
    pub enabled: bool,
    /// Tried first when lower (none: after every numbered one).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub order: Option<i64>,
    /// A line for the owner.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub note: Option<String>,
    /// The work groups it takes.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub groups: Vec<String>,
    /// It takes only its groups' work.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "is_false"))]
    pub groups_only: bool,
    /// Picked on its own only for work that asks for it, or when every other is out.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "is_false"))]
    pub opt_in: bool,
    /// `claude`: the agent's configuration folder (none: the agent's default folder).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub config_dir: Option<String>,
    /// `claude`: the login it must have; another login in its folder is never picked.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub email: Option<String>,
    /// `http`: how it reaches the model.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub endpoint: Option<HttpEndpoint>,
    /// `http`: the file in the runner's secrets folder holding the key.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub key_file: Option<String>,
    /// `http` (api): an Anthropic-compatible endpoint (none: Anthropic's).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub base_url: Option<String>,
    /// `http` (bedrock): the AWS region.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub region: Option<String>,
    /// `http` (bedrock): a model id to the provider's id or inference profile.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub model_map: BTreeMap<String, String>,
    /// `acp` / `codex` / `opencode`: models its agent runs beyond its driver's families.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub acp_models: Vec<String>,
    /// `codex`: shared `CODEX_HOME` directory (none: `~/.codex`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub codex_home: Option<String>,
    /// `codex`: account-specific shadow home directory keeping auth separate while symlinking shared state.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub shadow_home: Option<String>,
    /// `opencode`: optional running server base URL (none: runner spawns `opencode serve`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub server_url: Option<String>,
    /// `opencode`: key in the device secret store for `OPENCODE_SERVER_PASSWORD`.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub server_password_key: Option<String>,
    /// `claude`: per-instance idle timeout and auto-compaction settings.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub compaction: Option<CompactionPolicy>,
    /// `acp`: ACP Registry provenance, pinned version, checksum, and sandbox policy.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub registry: Option<RegistryPin>,
    /// `claude`, `acp`, `codex`, `opencode`: the program (none: the driver's own, found on the device).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub command: Option<String>,
    /// `claude` and `acp`: literal arguments added to every start of the program.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub args: Vec<String>,
    /// Environment variables set for the program (sensitive ones by their store key).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub env: Vec<EnvEntry>,
    /// The access modes it may run with, narrowing its driver's (empty: all of the driver's).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub modes: Vec<RuntimeMode>,
}

#[cfg(feature = "serde")]
fn yes() -> bool {
    true
}

#[cfg(feature = "serde")]
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if signature"
)]
fn is_true(b: &bool) -> bool {
    *b
}

#[cfg(feature = "serde")]
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if signature"
)]
fn is_false(b: &bool) -> bool {
    !*b
}

impl ProviderRecord {
    /// A record of `driver` with only its id and label set, enabled.
    #[must_use]
    pub fn new(id: InstanceId, driver: DriverKind, label: impl Into<String>) -> Self {
        Self {
            id,
            driver,
            label: label.into(),
            accent: None,
            enabled: true,
            order: None,
            note: None,
            groups: Vec::new(),
            groups_only: false,
            opt_in: false,
            config_dir: None,
            email: None,
            endpoint: None,
            key_file: None,
            base_url: None,
            region: None,
            model_map: BTreeMap::new(),
            acp_models: Vec::new(),
            codex_home: None,
            shadow_home: None,
            server_url: None,
            server_password_key: None,
            compaction: None,
            registry: None,
            command: None,
            args: Vec::new(),
            env: Vec::new(),
            modes: Vec::new(),
        }
    }

    /// Applies an owner's change. The label, accent, enabled switch, and pool policy fields
    /// (`order`, `groups`, `groups_only`, `opt_in`) change when given; an empty label is refused,
    /// and an empty accent clears it.
    ///
    /// # Errors
    /// The label is empty after trimming, or the accent isn't `#rrggbb`.
    pub fn apply(&mut self, patch: &ProviderPatch) -> Result<bool, PatchError> {
        let mut next = self.clone();
        if let Some(label) = &patch.label {
            let label = label.trim();
            if label.is_empty() || label.chars().count() > 60 {
                return Err(PatchError::Label);
            }
            label.clone_into(&mut next.label);
        }
        if let Some(accent) = &patch.accent {
            let hex = accent.trim();
            next.accent = if hex.is_empty() {
                None
            } else {
                Some(Accent::new(hex).map_err(|_| PatchError::Accent)?)
            };
        }
        if let Some(enabled) = patch.enabled {
            next.enabled = enabled;
        }
        if let Some(order) = patch.order {
            next.order = Some(order);
        }
        if let Some(groups) = &patch.groups {
            next.groups = groups
                .iter()
                .map(|g| g.trim().to_owned())
                .filter(|g| !g.is_empty())
                .collect();
        }
        if let Some(groups_only) = patch.groups_only {
            next.groups_only = groups_only;
        }
        if let Some(opt_in) = patch.opt_in {
            next.opt_in = opt_in;
        }
        let changed = next != *self;
        *self = next;
        Ok(changed)
    }
}

/// An owner's change to an instance: each field, when given, replaces the instance's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct ProviderPatch {
    /// May it be picked.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub enabled: Option<bool>,
    /// Its name in words (1 to 60 characters).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub label: Option<String>,
    /// Its colour, `#rrggbb`; an empty string clears it.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub accent: Option<String>,
    /// Failover priority order (lower tried first).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub order: Option<i64>,
    /// Work groups it takes inside a pool.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub groups: Option<Vec<String>>,
    /// Whether it takes only its groups' work.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub groups_only: Option<bool>,
    /// Whether it is opt-in only inside a pool.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub opt_in: Option<bool>,
}

/// A change that can't be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PatchError {
    /// The label is empty or too long.
    #[error("a label is 1 to 60 characters")]
    Label,
    /// The accent isn't a colour.
    #[error("an accent is a colour written #rrggbb")]
    Accent,
}

/// Whether an instance's login works.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AuthState {
    /// Signed in, with a word on how (a plan, an email, "API key").
    Authenticated(Option<String>),
    /// Not signed in, with why.
    Unauthenticated(Option<String>),
    /// Not known (not looked at yet, or the driver can't say).
    #[default]
    Unknown,
}

impl AuthState {
    /// Its word: `authenticated`, `unauthenticated` or `unknown`.
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Self::Authenticated(_) => "authenticated",
            Self::Unauthenticated(_) => "unauthenticated",
            Self::Unknown => "unknown",
        }
    }

    /// Its detail, if any.
    #[must_use]
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Authenticated(d) | Self::Unauthenticated(d) => d.as_deref(),
            Self::Unknown => None,
        }
    }
}

/// What a runner last found out about an instance's runtime.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuntimeHealth {
    /// Whether its program is installed.
    pub installed: bool,
    /// Its program's version, as it says it (`2.1.341`).
    pub version: Option<String>,
    /// Its login.
    pub auth: AuthState,
    /// When it was looked at (none: not yet).
    pub checked_at: Option<Timestamp>,
    /// What went wrong the last time, in words.
    pub error: Option<String>,
}

/// Where an instance's record came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceSource {
    /// The runner's providers file.
    Runner,
    /// The server's own agent accounts.
    Server,
}

impl InstanceSource {
    /// Its word.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Runner => "runner",
            Self::Server => "server",
        }
    }
}

/// An instance as the apps see it: its record's public part, where it is, and its health.
/// Never a key, a folder or an email beyond what the record's owner already sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderInstanceView {
    /// Its id.
    pub id: InstanceId,
    /// Its driver.
    pub driver: DriverKind,
    /// Stable continuation family key for failover pool compatibility.
    pub continuation_family: String,
    /// The device it runs on (a runner's name).
    pub device: String,
    /// Its name in words.
    pub label: String,
    /// Its badge letters.
    pub initials: String,
    /// Its colour.
    pub accent: Option<Accent>,
    /// Whether it may be picked.
    pub enabled: bool,
    /// Its place in the order.
    pub order: Option<i64>,
    /// Its groups, and whether it takes only their work.
    pub groups: Vec<String>,
    /// Whether it takes only its groups' work.
    pub groups_only: bool,
    /// Whether it is opt-in only inside a pool.
    pub opt_in: bool,
    /// Its health.
    pub health: RuntimeHealth,
    /// Where its record came from.
    pub source: InstanceSource,
}

impl ProviderInstanceView {
    /// The view of `record` on `device`, with `health`.
    #[must_use]
    pub fn of(record: &ProviderRecord, device: &str, health: RuntimeHealth) -> Self {
        Self {
            id: record.id.clone(),
            driver: record.driver.clone(),
            continuation_family: continuation_family(record),
            device: device.to_owned(),
            label: record.label.clone(),
            initials: initials(&record.label),
            accent: record.accent.clone(),
            enabled: record.enabled,
            order: record.order,
            groups: record.groups.clone(),
            groups_only: record.groups_only,
            opt_in: record.opt_in,
            health,
            source: InstanceSource::Runner,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> InstanceId {
        InstanceId::new(s).unwrap()
    }

    #[test]
    fn ids_are_checked() {
        for ok in ["personal", "dev1", "client", "acp", "a_b-c", "A"] {
            assert!(InstanceId::new(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-x", "_x", "a b", "a/b", &"x".repeat(65)] {
            assert!(InstanceId::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn models_route_by_instance_then_family() {
        let mut acp = ProviderRecord::new(id("acp"), DriverKind::Acp, "Gemini");
        acp.acp_models = vec!["qwen-coder".to_owned()];
        let claude = ProviderRecord::new(id("personal"), DriverKind::Claude, "Personal");
        let all = [acp.clone(), claude];
        assert_eq!(driver_for_model("gemini-4-neon", &all), DriverKind::Acp);
        assert_eq!(
            driver_for_model("gemini-pro-orchestrator-neon", &all),
            DriverKind::Acp
        );
        assert_eq!(driver_for_model("qwen-coder", &all), DriverKind::Acp);
        assert_eq!(
            driver_for_model("claude-opus-5-5[1m]", &all),
            DriverKind::Claude
        );
        assert_eq!(driver_for_model("qwen-coder", []), DriverKind::Claude);
        acp.enabled = false;
        assert_eq!(driver_for_model("qwen-coder", [&acp]), DriverKind::Claude);
    }

    #[test]
    fn initials_come_from_the_label() {
        assert_eq!(initials("Personal Claude"), "PC");
        assert_eq!(initials("Team Max 4"), "TM");
        assert_eq!(initials("Gemini (agy)"), "GA");
        assert_eq!(initials("gemini"), "GE");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn accents_are_colours_and_pick_their_text() {
        assert_eq!(Accent::new("#FFAA00").unwrap().as_str(), "#ffaa00");
        assert!(Accent::new("ffaa00").is_err() && Accent::new("#ffaa0").is_err());
        assert!(Accent::new("#ffffff").unwrap().wants_dark_text());
        assert!(!Accent::new("#1a1a1a").unwrap().wants_dark_text());
    }

    #[test]
    fn a_patch_changes_only_what_it_names() {
        let mut r = ProviderRecord::new(id("dev4"), DriverKind::Claude, "Team Max 4");
        r.config_dir = Some("~/.claude-dev4".to_owned());
        let before = r.clone();
        assert!(!r.apply(&ProviderPatch::default()).unwrap());
        assert!(
            r.apply(&ProviderPatch {
                enabled: Some(false),
                accent: Some("#C2410C".to_owned()),
                ..ProviderPatch::default()
            })
            .unwrap()
        );
        assert!(!r.enabled && r.accent.as_ref().unwrap().as_str() == "#c2410c");
        assert_eq!(
            (r.id.clone(), r.config_dir.clone()),
            (before.id, before.config_dir)
        );
        assert_eq!(
            r.apply(&ProviderPatch {
                label: Some("  ".to_owned()),
                ..ProviderPatch::default()
            }),
            Err(PatchError::Label)
        );
        r.apply(&ProviderPatch {
            accent: Some(String::new()),
            ..ProviderPatch::default()
        })
        .unwrap();
        assert!(r.accent.is_none());
    }

    #[test]
    fn continuation_family_groups_compatible_instances() {
        let mut claude_a = ProviderRecord::new(id("ca"), DriverKind::Claude, "Claude A");
        claude_a.config_dir = Some("~/.claude-a".to_owned());
        let mut claude_b = ProviderRecord::new(id("cb"), DriverKind::Claude, "Claude B");
        claude_b.config_dir = Some("~/.claude-b".to_owned());
        let http = ProviderRecord::new(id("api"), DriverKind::Http, "API");
        assert_eq!(continuation_family(&claude_a), "claude");
        assert_eq!(continuation_family(&claude_b), "claude");
        assert_eq!(continuation_family(&http), "claude");

        let mut codex_a = ProviderRecord::new(id("xa"), DriverKind::Codex, "Codex A");
        codex_a.shadow_home = Some("~/.codex-a".to_owned());
        let mut codex_b = ProviderRecord::new(id("xb"), DriverKind::Codex, "Codex B");
        codex_b.codex_home = Some("~/.codex/".to_owned());
        codex_b.shadow_home = Some("~/.codex-b".to_owned());
        let mut codex_c = ProviderRecord::new(id("xc"), DriverKind::Codex, "Codex C");
        codex_c.codex_home = Some("/var/tmp/codex-other\\".to_owned());
        assert_eq!(continuation_family(&codex_a), "codex:~/.codex");
        assert_eq!(continuation_family(&codex_b), "codex:~/.codex");
        assert_eq!(continuation_family(&codex_c), "codex:/var/tmp/codex-other");

        let mut oc_a = ProviderRecord::new(id("oca"), DriverKind::OpenCode, "OC A");
        oc_a.server_url = Some("http://127.0.0.1:4096/".to_owned());
        let mut oc_b = ProviderRecord::new(id("ocb"), DriverKind::OpenCode, "OC B");
        oc_b.server_url = Some("http://127.0.0.1:4096".to_owned());
        let oc_local = ProviderRecord::new(id("ocl"), DriverKind::OpenCode, "OC Local");
        assert_eq!(continuation_family(&oc_a), "opencode:http://127.0.0.1:4096");
        assert_eq!(continuation_family(&oc_a), continuation_family(&oc_b));
        assert_eq!(continuation_family(&oc_local), "opencode:local");

        let acp_a = ProviderRecord::new(id("acp_a"), DriverKind::Acp, "ACP A");
        let acp_b = ProviderRecord::new(id("acp_b"), DriverKind::Acp, "ACP B");
        assert_eq!(continuation_family(&acp_a), "acp:acp_a");
        assert_ne!(continuation_family(&acp_a), continuation_family(&acp_b));
    }
}
