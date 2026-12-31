//! What each driver is, as data: its name, what it says about itself, and the fields its
//! instances are configured with. The apps render the Add provider wizard and an instance's
//! settings from these [`FieldSpec`]s alone, so a driver never needs code of its own in an app.
//!
//! A field's `key` is the key of its value in an instance's config (see
//! [`super::ProviderRecord::config_values`]). A [`Control::Secret`] field is write-only: its
//! value goes to the device's secret store and only whether it is set (and a masked hint) ever
//! comes back.

use super::DriverKind;
use super::modes::RuntimeMode;

/// One choice of a [`Control::Select`] field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// The value written.
    pub value: &'static str,
    /// Its name in words.
    pub label: &'static str,
}

/// How a field is entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// A line of text.
    Text,
    /// A program or folder on the device.
    Path,
    /// A list of literal arguments, one per row.
    Args,
    /// A list of words (model ids, for instance), one per row.
    List,
    /// A value that is written once and never shown again.
    Secret,
    /// One of a few choices.
    Select(&'static [Choice]),
}

impl Control {
    /// Its word on the wire.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Path => "path",
            Self::Args => "args",
            Self::List => "list",
            Self::Secret => "secret",
            Self::Select(_) => "select",
        }
    }

    /// Whether its value is a list of words.
    #[must_use]
    pub const fn is_list(self) -> bool {
        matches!(self, Self::Args | Self::List)
    }
}

/// Where a field's value lives and applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldScope {
    /// On the device that runs the instance (a path, an argument, a secret).
    Device,
    /// Wherever the instance runs (which models it offers).
    Shared,
}

impl FieldScope {
    /// Its word on the wire.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Shared => "shared",
        }
    }
}

/// A field shown only while another field has one of some values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleWhen {
    /// The other field's key.
    pub key: &'static str,
    /// The values that show this one.
    pub any_of: &'static [&'static str],
}

/// One field of a driver's configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldSpec {
    /// Its key in the instance's config.
    pub key: &'static str,
    /// Its name, as a form's label.
    pub title: &'static str,
    /// A sentence on what it does.
    pub help: &'static str,
    /// What an empty field shows.
    pub placeholder: Option<&'static str>,
    /// How it is entered.
    pub control: Control,
    /// Where it lives.
    pub scope: FieldScope,
    /// Whether an instance needs it.
    pub required: bool,
    /// When it is shown (always, when none).
    pub visible_when: Option<VisibleWhen>,
}

impl FieldSpec {
    /// Whether the field shows (and so counts) with `value_of` giving the other fields' values.
    #[must_use]
    pub fn visible(&self, value_of: impl Fn(&str) -> Option<String>) -> bool {
        self.visible_when.is_none_or(|when| {
            value_of(when.key).is_some_and(|v| when.any_of.contains(&v.as_str()))
        })
    }
}

/// What a driver is, for the apps to render and the runner to check instances against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderDescriptor {
    /// The driver.
    pub kind: DriverKind,
    /// Its name in words.
    pub label: &'static str,
    /// A sentence on it, under its name in the wizard.
    pub description: &'static str,
    /// Whether the wizard shows it first (the rest are behind "Show more").
    pub featured: bool,
    /// Whether a device may hold more than one instance of it.
    pub multi_instance: bool,
    /// Model-id prefixes the driver's agent runs without an instance listing them.
    pub model_prefixes: &'static [&'static str],
    /// The fields its instances are configured with, in the order a form lists them.
    pub fields: &'static [FieldSpec],
    /// Whether its instances take environment variables.
    pub env: bool,
    /// The access modes it can honour, least first.
    pub modes: &'static [RuntimeMode],
}

impl ProviderDescriptor {
    /// Its field `key`.
    #[must_use]
    pub fn field(&self, key: &str) -> Option<&'static FieldSpec> {
        self.fields.iter().find(|f| f.key == key)
    }
}

const ALL_MODES: &[RuntimeMode] = &[
    RuntimeMode::Supervised,
    RuntimeMode::AutoEdits,
    RuntimeMode::Auto,
    RuntimeMode::Full,
];

const IDLE_COMPACTION_MODES: &[Choice] = &[
    Choice {
        value: "default",
        label: "Use default",
    },
    Choice {
        value: "on-return",
        label: "When you return",
    },
    Choice {
        value: "before-cache-expires",
        label: "Before the cache expires",
    },
    Choice {
        value: "never",
        label: "Never",
    },
];

const CLAUDE_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        key: "command",
        title: "Binary path",
        help: "The Claude Code program. Empty: claude, found on the device's PATH.",
        placeholder: Some("claude"),
        control: Control::Path,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "configDir",
        title: "CLAUDE_CONFIG_DIR path",
        help: "Keeps this login's .claude.json and .claude apart from the others.",
        placeholder: Some("~/.claude"),
        control: Control::Path,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "email",
        title: "Login email",
        help: "The login this folder must hold; another login there is never picked.",
        placeholder: Some("you@example.com"),
        control: Control::Text,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "idleTimeoutMinutes",
        title: "Idle close timeout (minutes)",
        help: "Minutes idle before closing the process (1–240). Empty: 10 minutes.",
        placeholder: Some("10"),
        control: Control::Text,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "autoCompactWindow",
        title: "Auto-compact after",
        help: "Context tokens before auto-compaction runs (100000–1000000).",
        placeholder: Some("e.g. 300000"),
        control: Control::Text,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "idleCompaction",
        title: "Compact idle threads",
        help: "When an open session compacts context automatically after sitting idle.",
        placeholder: None,
        control: Control::Select(IDLE_COMPACTION_MODES),
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "args",
        title: "Launch arguments",
        help: "Added to every start of the program, one literal argument per row.",
        placeholder: Some("e.g. --chrome"),
        control: Control::Args,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
];

const CODEX_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        key: "command",
        title: "Binary path",
        help: "The Codex CLI program. Empty: codex, found on the device's PATH.",
        placeholder: Some("codex"),
        control: Control::Path,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "codexHome",
        title: "CODEX_HOME path",
        help: "Shared Codex directory holding config, sessions and state.",
        placeholder: Some("~/.codex"),
        control: Control::Path,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "shadowHome",
        title: "Shadow home path",
        help: "Account-specific Codex home. Keeps auth.json separate while sharing CODEX_HOME state.",
        placeholder: Some("~/.codex-opensecond/personal"),
        control: Control::Path,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "args",
        title: "Launch arguments",
        help: "Additional CLI arguments passed to codex app-server on session start.",
        placeholder: Some("e.g. --oss"),
        control: Control::Args,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "models",
        title: "Models",
        help: "Enter model IDs available to your Codex account, with your preferred model first. If you leave this blank, the built-in list may include models your account cannot use.",
        placeholder: Some("Model ID from Codex"),
        control: Control::List,
        scope: FieldScope::Shared,
        required: false,
        visible_when: None,
    },
];

const OPENCODE_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        key: "command",
        title: "Binary path",
        help: "The OpenCode program. Empty: opencode, found on the device's PATH.",
        placeholder: Some("opencode"),
        control: Control::Path,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "serverUrl",
        title: "Server URL",
        help: "Address of an existing OpenCode server. Empty: the runner starts opencode serve.",
        placeholder: Some("http://127.0.0.1:4096"),
        control: Control::Text,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "serverPassword",
        title: "Server password",
        help: "Stored on the device only; sent via OPENCODE_SERVER_PASSWORD or Basic auth.",
        placeholder: Some("Not set"),
        control: Control::Secret,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "args",
        title: "Launch arguments",
        help: "Literal arguments passed when starting opencode serve.",
        placeholder: Some("e.g. --print-logs"),
        control: Control::Args,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "models",
        title: "Models",
        help: "Model ids offered by this OpenCode instance.",
        placeholder: Some("e.g. anthropic/claude-sonnet-4-5"),
        control: Control::List,
        scope: FieldScope::Shared,
        required: false,
        visible_when: None,
    },
];

const ACP_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        key: "command",
        title: "Executable",
        help: "The agent's program, run on the device with the arguments below. It must speak \
            the Agent Client Protocol on stdio.",
        placeholder: Some("e.g. agy"),
        control: Control::Path,
        scope: FieldScope::Device,
        required: true,
        visible_when: None,
    },
    FieldSpec {
        key: "args",
        title: "Arguments",
        help: "One literal argument per row, passed as they are (no shell).",
        placeholder: Some("e.g. acp"),
        control: Control::Args,
        scope: FieldScope::Device,
        required: false,
        visible_when: None,
    },
    FieldSpec {
        key: "models",
        title: "Models",
        help: "Model ids this agent runs, besides the ones it reports itself.",
        placeholder: Some("e.g. qwen-coder"),
        control: Control::List,
        scope: FieldScope::Shared,
        required: false,
        visible_when: None,
    },
];

const HTTP_ENDPOINTS: &[Choice] = &[
    Choice {
        value: "api",
        label: "API key",
    },
    Choice {
        value: "bedrock",
        label: "AWS Bedrock",
    },
];

const HTTP_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        key: "endpoint",
        title: "Endpoint",
        help: "How it reaches the model.",
        placeholder: None,
        control: Control::Select(HTTP_ENDPOINTS),
        scope: FieldScope::Device,
        required: true,
        visible_when: None,
    },
    FieldSpec {
        key: "apiKey",
        title: "API key",
        help: "Stored on the device only, never sent back.",
        placeholder: Some("Not set"),
        control: Control::Secret,
        scope: FieldScope::Device,
        required: true,
        visible_when: None,
    },
    FieldSpec {
        key: "baseUrl",
        title: "Base URL",
        help: "An Anthropic-compatible endpoint. Empty: Anthropic's.",
        placeholder: Some("https://api.anthropic.com"),
        control: Control::Text,
        scope: FieldScope::Device,
        required: false,
        visible_when: Some(VisibleWhen {
            key: "endpoint",
            any_of: &["api"],
        }),
    },
    FieldSpec {
        key: "region",
        title: "AWS region",
        help: "The Bedrock region the models are in.",
        placeholder: Some("us-east-1"),
        control: Control::Text,
        scope: FieldScope::Device,
        required: true,
        visible_when: Some(VisibleWhen {
            key: "endpoint",
            any_of: &["bedrock"],
        }),
    },
];

/// The drivers this version knows, in the order the apps list them.
pub const DRIVERS: [ProviderDescriptor; 5] = [
    ProviderDescriptor {
        kind: DriverKind::Claude,
        label: "Claude Code",
        description: "Claude Code on a subscription login, each in its own folder.",
        featured: true,
        multi_instance: true,
        model_prefixes: &[],
        fields: CLAUDE_FIELDS,
        env: true,
        modes: ALL_MODES,
    },
    ProviderDescriptor {
        kind: DriverKind::Codex,
        label: "Codex",
        description: "OpenAI Codex CLI over app-server JSON-RPC with isolated shadow homes.",
        featured: true,
        multi_instance: true,
        model_prefixes: &["gpt-", "o1", "o3", "o4", "codex-"],
        fields: CODEX_FIELDS,
        env: true,
        modes: ALL_MODES,
    },
    ProviderDescriptor {
        kind: DriverKind::OpenCode,
        label: "OpenCode",
        description: "OpenCode server (`opencode serve`) over HTTP API with local secret auth.",
        featured: false,
        multi_instance: true,
        model_prefixes: &[],
        fields: OPENCODE_FIELDS,
        env: true,
        modes: ALL_MODES,
    },
    ProviderDescriptor {
        kind: DriverKind::Acp,
        label: "ACP agent",
        description: "Any agent that speaks the Agent Client Protocol, run as a local command.",
        featured: true,
        multi_instance: true,
        model_prefixes: &["gemini-"],
        fields: ACP_FIELDS,
        env: true,
        modes: ALL_MODES,
    },
    ProviderDescriptor {
        kind: DriverKind::Http,
        label: "API key",
        description: "Claude Code paid per token, through an API key or AWS Bedrock.",
        featured: true,
        multi_instance: true,
        model_prefixes: &[],
        fields: HTTP_FIELDS,
        env: true,
        modes: ALL_MODES,
    },
];

/// The descriptor of `kind`, when this version knows it.
#[must_use]
pub fn descriptor(kind: &DriverKind) -> Option<&'static ProviderDescriptor> {
    DRIVERS.iter().find(|d| &d.kind == kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_driver_has_unique_field_keys_and_a_known_visible_when() {
        for d in &DRIVERS {
            let mut keys: Vec<&str> = d.fields.iter().map(|f| f.key).collect();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), d.fields.len(), "{}", d.label);
            for f in d.fields {
                if let Some(when) = f.visible_when {
                    assert!(d.field(when.key).is_some(), "{} {}", d.label, f.key);
                }
            }
        }
    }

    #[test]
    fn a_field_shows_only_when_its_condition_holds() {
        let http = descriptor(&DriverKind::Http).unwrap();
        let region = http.field("region").unwrap();
        assert!(region.visible(|_| Some("bedrock".to_owned())));
        assert!(!region.visible(|_| Some("api".to_owned())));
        assert!(!region.visible(|_| None));
        assert!(http.field("apiKey").unwrap().visible(|_| None));
    }

    #[test]
    fn the_local_acp_command_is_required() {
        let acp = descriptor(&DriverKind::Acp).unwrap();
        assert!(acp.multi_instance);
        assert!(acp.field("command").unwrap().required);
        assert_eq!(acp.field("args").unwrap().control, Control::Args);
    }
}
