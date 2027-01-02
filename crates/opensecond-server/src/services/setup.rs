//! The setup checklist (`GET /api/setup`): what the server has set up of what the assistant
//! works with, item by item, for the apps' onboarding.
//!
//! Each item is read from the service that owns it, as it is now: nothing is started, no CLI
//! is run, and nothing is written. The Mac helper is asked for its health (within its own 5 s);
//! everything else is the server's configuration, its secrets folder and its tables. What the
//! server can't know isn't an item: whether the machine is linked to an account is the
//! account directory's to say (`GET /v1/machines`), and whether the agent CLI's own accounts
//! are logged in only the CLI can tell, so only the runners' reports of theirs are read. The
//! saved model provider is read as saved: it was checked when it was saved, and is not checked
//! again here. The agent CLI's own login is read from what its turns showed
//! ([`crate::services::agent_provider::ThinksWith`]): one that answered is ready, one that said
//! it isn't logged in is missing.

use opensecond_api::agent_provider::{ClaudeCliState, ClaudeCliStatus};
use opensecond_api::setup::{SetupItem, SetupItemId as Id, SetupPage, SetupState as State};
use opensecond_core::messaging::mail::{CLIENT_ID_SECRET, CLIENT_SECRET_SECRET};
use opensecond_db::DbError;

use crate::plugins::PluginRegistry;
use crate::services::accounts::AccountService;
use crate::services::agent_provider::{AgentProviderService, Provider, ThinksWith};
use crate::services::auth::{AuthError, AuthService};
use crate::services::push::PushService;
use crate::services::runners::RunnerService;
use opensecond_plugin_hands::HANDS_PLUGIN_ID;
use opensecond_plugin_hands::chrome::ChromeService;
use opensecond_plugin_hands::mac::{MacError, MacService};
use opensecond_plugin_messaging::Messaging;

/// Why the checklist couldn't be made.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SetupError {
    /// The signed-in devices couldn't be read.
    #[error(transparent)]
    Auth(#[from] AuthError),
    /// A table couldn't be read.
    #[error(transparent)]
    Database(#[from] DbError),
    /// A storage backend couldn't be read.
    #[error("{0}")]
    Storage(String),
}

/// What the checklist is read from.
#[derive(Clone, Debug)]
pub struct SetupParts {
    /// An agent CLI is configured (`OPENSECOND_AGENT_COMMAND`).
    pub agent: bool,
    /// What the agent thinks with.
    pub provider: AgentProviderService,
    /// The public address the server's links point at, when one is configured.
    pub public_url: Option<String>,
    /// The sessions: the devices signed in.
    pub auth: AuthService,
    /// The runners' accounts.
    pub accounts: AccountService,
    /// The runners configured.
    pub runners: RunnerService,
    /// The push services.
    pub push: PushService,
    /// The Mac helper.
    pub mac: MacService,
    /// The paired Chrome profiles.
    pub chrome: ChromeService,
    /// Plugin registry used to check whether optional storage-backed plugins are active.
    pub plugins: PluginRegistry,
    /// Gmail, Slack and the assistant's WhatsApp number.
    pub messaging: Messaging,
}

/// The checklist.
#[derive(Clone, Debug)]
pub struct SetupService {
    parts: SetupParts,
}

impl SetupService {
    /// The checklist over `parts`.
    #[must_use]
    pub const fn new(parts: SetupParts) -> Self {
        Self { parts }
    }

    /// Every item, in the order the apps show it: the assistant first, then the devices and
    /// how they are reached, then what the assistant reads and sends through.
    ///
    /// # Errors
    ///
    /// [`SetupError`] when the sessions or a table can't be read.
    pub async fn page(&self) -> Result<SetupPage, SetupError> {
        // The Mac helper, runner accounts, and optional live Claude CLI probe run concurrently.
        let (mac, accounts, claude) =
            tokio::join!(self.mac(), self.accounts(), self.claude_probe());
        let claude = claude?;
        let items = vec![
            self.agent(claude.as_ref()),
            self.provider(claude.as_ref()).await?,
            accounts?,
            self.devices().await?,
            self.push().await,
            self.public_url(),
            mac,
            self.chrome().await?,
            self.gmail().await,
            self.slack().await,
            self.whatsapp().await,
        ];
        Ok(SetupPage { items })
    }

    async fn claude_probe(&self) -> Result<Option<ClaudeCliStatus>, SetupError> {
        if !self.parts.agent {
            return Ok(None);
        }
        Ok(self.parts.provider.live_claude_status().await?)
    }

    fn agent(&self, claude: Option<&ClaudeCliStatus>) -> SetupItem {
        if !self.parts.agent {
            return SetupItem::new(
                Id::Agent,
                State::Off,
                "OPENSECOND_AGENT_COMMAND isn't set: the assistant answers nothing.",
            );
        }
        let Some(status) = claude else {
            return SetupItem::new(
                Id::Agent,
                State::Ready,
                "The assistant and its workers run on the agent CLI.",
            );
        };
        match &status.state {
            state
                if *state == ClaudeCliState::Ready
                    || *state == ClaudeCliState::InstalledNotLoggedIn =>
            {
                let ver = status
                    .version
                    .as_deref()
                    .map_or_else(String::new, |v| format!(" {v}"));
                let path = status
                    .binary_path
                    .as_deref()
                    .map_or_else(String::new, |p| format!(" at {p}"));
                SetupItem::new(
                    Id::Agent,
                    State::Ready,
                    format!("Claude Code{ver} is installed{path}."),
                )
            }
            state if *state == ClaudeCliState::NotInstalled => SetupItem::new(
                Id::Agent,
                State::Missing,
                status.detail.clone().unwrap_or_else(|| {
                    "Claude Code CLI isn't installed yet: install Claude Code or configure its path in Setup."
                        .to_owned()
                }),
            ),
            _ => SetupItem::new(
                Id::Agent,
                State::Error,
                status
                    .detail
                    .clone()
                    .unwrap_or_else(|| "Claude Code CLI could not be checked.".to_owned()),
            ),
        }
    }

    async fn provider(&self, claude: Option<&ClaudeCliStatus>) -> Result<SetupItem, SetupError> {
        // No part of a key is shown here: the checklist is read in report mode too.
        let item = |state, detail: String| SetupItem::new(Id::Provider, state, detail);
        let thinks_with = self.parts.provider.thinks_with().await?;
        if let Some(status) = claude
            && matches!(
                thinks_with,
                ThinksWith::SignedOut | ThinksWith::Unsaved { .. } | ThinksWith::Claude { .. }
            )
        {
            return Ok(Self::claude_provider_item(status));
        }
        Ok(match thinks_with {
            ThinksWith::NoAgent => item(
                State::Off,
                "OPENSECOND_AGENT_COMMAND isn't set: there is no agent to connect to a model."
                    .to_owned(),
            ),
            ThinksWith::SignedOut => item(
                State::Missing,
                "The agent CLI answered that it isn't logged in: choose a model provider, or \
                 sign the CLI in on the server."
                    .to_owned(),
            ),
            ThinksWith::Accounts {
                count: accounts,
                saved,
            } => {
                let mut detail = format!(
                    "The agent runs on {} (OPENSECOND_AGENT_ACCOUNTS).",
                    count(accounts, "configured account", "configured accounts")
                );
                if let Some(provider) = saved {
                    detail.push_str(" The provider saved from the apps (");
                    detail.push_str(provider.kind().as_str());
                    detail.push_str(") isn't used while they are.");
                }
                item(State::Ready, detail)
            }
            ThinksWith::Unsaved { answered: false } => item(
                State::Missing,
                "No model provider is saved: choose one, or sign the agent CLI in to Claude on \
                 the server."
                    .to_owned(),
            ),
            ThinksWith::Unsaved { answered: true } => item(
                State::Ready,
                "The agent runs on the agent CLI's own login on the server.".to_owned(),
            ),
            ThinksWith::BridgeOff(provider) => item(
                State::Off,
                format!(
                    "{} is saved, but the OpenAI bridge it runs through isn't running on this \
                     server.",
                    provider.name()
                ),
            ),
            ThinksWith::ModelMissing(provider) => item(
                State::Missing,
                format!(
                    "{} needs a model: choose one of its models.",
                    provider.name()
                ),
            ),
            ThinksWith::Claude { answered: false } => item(
                State::Missing,
                "The agent runs on the agent CLI's own Claude login, which the server can't \
                 check: sign it in on the server, or choose another provider."
                    .to_owned(),
            ),
            ThinksWith::Claude { answered: true } => item(
                State::Ready,
                format!("The agent runs on {}.", saved_as(Provider::Claude)),
            ),
            ThinksWith::Saved { provider, model } => {
                let model = model.map_or_else(String::new, |model| format!(", on {model}"));
                let through = if provider.bridged() {
                    ", through the server's OpenAI bridge"
                } else {
                    ""
                };
                item(
                    State::Ready,
                    format!("The agent runs on {}{model}{through}.", saved_as(provider)),
                )
            }
            ThinksWith::KeyMissing(provider) => item(
                State::Missing,
                format!("{}'s key isn't saved: save it again.", provider.name()),
            ),
        })
    }

    fn claude_provider_item(status: &ClaudeCliStatus) -> SetupItem {
        let item = |state, detail: String| SetupItem::new(Id::Provider, state, detail);
        match &status.state {
            state if *state == ClaudeCliState::Ready => {
                let plan = status
                    .subscription
                    .as_deref()
                    .unwrap_or("Claude subscription");
                let who = status
                    .email
                    .as_deref()
                    .map_or_else(String::new, |email| format!(" ({email})"));
                item(
                    State::Ready,
                    format!("The agent runs on {plan}{who} via the Claude Code CLI."),
                )
            }
            state if *state == ClaudeCliState::InstalledNotLoggedIn => item(
                State::Missing,
                "Claude Code CLI is installed, but not signed in yet: sign in with Claude (`claude auth login`) or choose an API provider."
                    .to_owned(),
            ),
            state if *state == ClaudeCliState::NotInstalled => item(
                State::Missing,
                "Claude Code CLI isn't installed yet: install Claude Code to use your Claude subscription, or choose an API provider."
                    .to_owned(),
            ),
            _ => item(
                State::Error,
                status
                    .detail
                    .clone()
                    .unwrap_or_else(|| "Claude Code CLI sign-in check failed.".to_owned()),
            ),
        }
    }

    async fn accounts(&self) -> Result<SetupItem, SetupError> {
        if self.parts.runners.machines().is_empty() {
            return Ok(SetupItem::new(
                Id::Accounts,
                State::Off,
                "No runner is configured (OPENSECOND_RUNNER).",
            ));
        }
        let accounts = self.parts.accounts.all().await?;
        let logged_in = accounts
            .iter()
            .filter(|account| account.logged_in == Some(true) && account.enabled != Some(false))
            .count();
        Ok(match (accounts.len(), logged_in) {
            (0, _) => SetupItem::new(
                Id::Accounts,
                State::Missing,
                "No runner has reported an account yet.",
            ),
            (1, 0) => SetupItem::new(
                Id::Accounts,
                State::Missing,
                "The account isn't logged in: log it in on its runner's machine.",
            ),
            (all, 0) => SetupItem::new(
                Id::Accounts,
                State::Missing,
                format!(
                    "None of the {all} accounts is logged in: log one in on its runner's machine."
                ),
            ),
            (all, logged_in) => SetupItem::new(
                Id::Accounts,
                State::Ready,
                format!(
                    "{logged_in} of {} logged in.",
                    count(all, "account", "accounts")
                ),
            ),
        })
    }

    async fn devices(&self) -> Result<SetupItem, SetupError> {
        let devices = self.parts.auth.devices().await?.len();
        Ok(if devices == 0 {
            SetupItem::new(
                Id::Devices,
                State::Missing,
                "No device is signed in: pair one.",
            )
        } else {
            SetupItem::new(
                Id::Devices,
                State::Ready,
                format!("{} signed in.", count(devices, "device", "devices")),
            )
        })
    }

    async fn push(&self) -> SetupItem {
        if self.parts.push.ready().await {
            SetupItem::new(Id::Push, State::Ready, "Phones get the assistant's alerts.")
        } else {
            SetupItem::new(
                Id::Push,
                State::Off,
                "No push service is set up (APNs or FCM): phones see replies only in the app.",
            )
        }
    }

    fn public_url(&self) -> SetupItem {
        match &self.parts.public_url {
            Some(url) => SetupItem::new(Id::PublicUrl, State::Ready, url.clone()),
            None => SetupItem::new(
                Id::PublicUrl,
                State::Off,
                "OPENSECOND_PUBLIC_URL isn't set: links point at the listen address.",
            ),
        }
    }

    async fn mac(&self) -> SetupItem {
        match self.parts.mac.helper().health().await {
            Ok(health) => SetupItem::new(
                Id::Mac,
                State::Ready,
                if health.locked {
                    "Online; the screen is locked."
                } else {
                    "Online."
                },
            ),
            Err(MacError::NotSetUp) => SetupItem::new(
                Id::Mac,
                State::Off,
                "No Mac helper is set up (OPENSECOND_MAC_HELPER_URL).",
            ),
            Err(error) => SetupItem::new(Id::Mac, State::Error, error.to_string()),
        }
    }

    async fn chrome(&self) -> Result<SetupItem, SetupError> {
        let profiles = if self.parts.plugins.is_plugin_enabled(HANDS_PLUGIN_ID) {
            self.parts
                .chrome
                .summary()
                .await
                .map_err(|err| SetupError::Storage(err.to_string()))?
        } else {
            Vec::new()
        };
        let online = profiles.iter().filter(|profile| profile.connected).count();
        Ok(if profiles.is_empty() {
            SetupItem::new(Id::Chrome, State::Missing, "No Chrome profile is paired.")
        } else {
            SetupItem::new(
                Id::Chrome,
                State::Ready,
                format!(
                    "{} paired, {online} online.",
                    count(profiles.len(), "profile", "profiles")
                ),
            )
        })
    }

    async fn gmail(&self) -> SetupItem {
        let gmail = self.parts.messaging.gmail();
        if !gmail.client_saved().await {
            return SetupItem::new(
                Id::Gmail,
                State::Missing,
                format!(
                    "The server's Google OAuth client isn't saved (secrets {CLIENT_ID_SECRET} \
                     and {CLIENT_SECRET_SECRET})."
                ),
            );
        }
        let accounts = gmail.accounts().await;
        if accounts.is_empty() {
            return SetupItem::new(Id::Gmail, State::Missing, "No account is signed in.");
        }
        for account in &accounts {
            if let Some(error) = gmail.state(account).await.error {
                return SetupItem::new(Id::Gmail, State::Error, format!("{account}: {error}"));
            }
        }
        SetupItem::new(
            Id::Gmail,
            State::Ready,
            format!(
                "{} signed in: {}.",
                count(accounts.len(), "account", "accounts"),
                accounts.join(", ")
            ),
        )
    }

    async fn slack(&self) -> SetupItem {
        let workspaces = self.parts.messaging.slack().saved_workspaces().await;
        if workspaces.is_empty() {
            SetupItem::new(Id::Slack, State::Missing, "No Slack token is saved.")
        } else {
            SetupItem::new(
                Id::Slack,
                State::Ready,
                format!(
                    "A token for {}: {}.",
                    count(workspaces.len(), "workspace", "workspaces"),
                    workspaces.join(", ")
                ),
            )
        }
    }

    async fn whatsapp(&self) -> SetupItem {
        let connection = self.parts.messaging.whatsapp().connection().await;
        if !connection.set_up {
            return SetupItem::new(
                Id::WhatsApp,
                State::Off,
                "No WhatsApp daemon is set up (OPENSECOND_WHATSAPP_URL).",
            );
        }
        if connection.state == "open" {
            let detail = connection.number.map_or_else(
                || "Linked.".to_owned(),
                |number| format!("Linked as {number}."),
            );
            return SetupItem::new(Id::WhatsApp, State::Ready, detail);
        }
        // What went wrong last counts only while the number isn't connected.
        if let Some(error) = connection.error.filter(|error| !error.is_empty()) {
            return SetupItem::new(Id::WhatsApp, State::Error, error);
        }
        SetupItem::new(
            Id::WhatsApp,
            State::Missing,
            format!(
                "The assistant's number isn't linked ({}).",
                connection.state
            ),
        )
    }
}

/// How the checklist names a saved provider: `the saved Anthropic API key`, `DeepSeek`.
fn saved_as(provider: Provider) -> String {
    match provider {
        Provider::Anthropic => "the saved Anthropic API key".to_owned(),
        Provider::Claude => "the agent CLI's own Claude login".to_owned(),
        Provider::AnthropicCompatible => "the Anthropic-compatible endpoint".to_owned(),
        Provider::OpenAiCompatible => "the OpenAI-compatible endpoint".to_owned(),
        other => other.name().to_owned(),
    }
}

/// `n` and the word for it: `1 device`, `2 devices`.
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}
