//! What a launch of the agent CLI gets for the saved provider: the variables Claude Code reads
//! to reach a model (its key or token, the endpoint, the models), set explicitly in the child's
//! environment and never on its command line.
//!
//! Whatever the server's own environment holds for those is kept from the child (every
//! `ANTHROPIC_*`, the switches to other clouds, an inherited token), so only the saved
//! provider's values reach it. The variables are the ones Claude Code 2.1 reads (its settings
//! reference, and the CLI's own list of them):
//!
//! | provider | `ANTHROPIC_BASE_URL` | credentials |
//! |---|---|---|
//! | `claude` | – | the CLI's own login |
//! | `anthropic` | – | `ANTHROPIC_API_KEY` |
//! | `deepseek` | `<base>/anthropic` | `ANTHROPIC_AUTH_TOKEN` |
//! | `openrouter` | `<base>` (no `/v1`) | `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY` empty |
//! | `ollama` | `<base>` | `ANTHROPIC_AUTH_TOKEN` = [`OLLAMA_TOKEN`] |
//! | `anthropic-compatible` | `<base>` | `ANTHROPIC_AUTH_TOKEN` |
//! | `openai`, `openai-compatible` | the `OpenAI` bridge's, on loopback | `ANTHROPIC_AUTH_TOKEN` = a token of the launch's own, `ANTHROPIC_API_KEY` empty |
//!
//! The bridged providers' keys never reach the CLI: the bridge holds them, and each launch gets a
//! token for the bridge alone ([`BridgeAccess::grant`]), revoked once its CLI has exited.
//!
//! With a model (given, or the provider's default), every model the CLI resolves is mapped to
//! it ([`MODEL_VARS`]): the session's own (`ANTHROPIC_MODEL`), the `opus`, `sonnet` and `fable`
//! aliases a task or a sub-agent may name, and the quick model for side calls (`haiku`, and the
//! older `ANTHROPIC_SMALL_FAST_MODEL`). The launch's own `--model` is dropped then, so the
//! server's configured model (a Claude model's name) never reaches another provider.

use std::fmt;
use std::path::PathBuf;

use opensecond_model_gateway::{
    API_KEY_VAR, AUTH_TOKEN_VAR, ApiKey as GatewayApiKey, BridgeEndpoint, BridgeToken,
    CLAUDE_CONFIG_DIR_VAR, ValidatedProviderConfig, build_provider_env,
};

pub use opensecond_model_gateway::{MODEL_VARS, OLLAMA_TOKEN};

use super::bridge::BridgeAccess;
use super::claude_cli::expand_tilde;
use super::{ApiKey, Current, Provider};
use crate::services::claude::Launch;

/// Placeholder satisfying `ValidatedProviderConfig` when a key is shorter than the gateway's
/// save-time minimum (e.g., a hand-placed file or unit-test stub). Never emitted on the wire.
const KEY_PLACEHOLDER: &str = "placeholder";

/// The environment changes a launch makes for the saved provider. Its `Debug` names the
/// variables, never their values.
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderEnv {
    set: Vec<(String, String)>,
    remove: Vec<String>,
    remove_prefixed: Vec<String>,
    models: bool,
    elsewhere: bool,
    program_override: Option<PathBuf>,
    config_dir: Option<PathBuf>,
    /// The bridge each launch gets a token of, for a bridged provider.
    bridge: Option<BridgeAccess>,
}

impl fmt::Debug for ProviderEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.set.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("ProviderEnv")
            .field("set", &names)
            .field("remove", &self.remove)
            .field("remove_prefixed", &self.remove_prefixed)
            .field("models", &self.models)
            .field("elsewhere", &self.elsewhere)
            .field("program_override", &self.program_override)
            .field("config_dir", &self.config_dir)
            .field("bridge", &self.bridge)
            .finish()
    }
}

impl ProviderEnv {
    /// What `current` gives a launch, through `bridge` for `openai` and `openai-compatible`;
    /// none when a key it needs isn't saved (a file removed by hand), or a bridged provider has
    /// no bridge or no model.
    #[must_use]
    pub fn of(current: &Current, bridge: Option<&BridgeAccess>) -> Option<Self> {
        let provider = current.provider;
        let raw_key = current.key.as_ref().map(ApiKey::as_str);
        // Preserve keys shorter than the gateway's save-time minimum (e.g. hand-placed files or
        // unit-test stubs) by handing a valid placeholder to `build_provider_env` and restoring
        // the exact raw value for direct key-bearing providers afterwards.
        let (api_key, restore_raw_key) = match raw_key {
            Some(raw) => match GatewayApiKey::new(raw) {
                Ok(key) => (Some(key), false),
                Err(_) => (GatewayApiKey::new(KEY_PLACEHOLDER).ok(), true),
            },
            None => (None, false),
        };
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
            .map(PathBuf::from);
        let expand = |raw: &Option<String>| -> Option<PathBuf> {
            (provider == Provider::Claude)
                .then_some(raw.as_deref())
                .flatten()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|raw| expand_tilde(raw, home.as_deref()))
        };
        let program_override = expand(&current.binary_path);
        let config_dir = expand(&current.config_dir);
        let config = ValidatedProviderConfig {
            provider: provider.gateway(),
            api_key,
            base_url: current.base_url.clone(),
            model: current.model.clone(),
            fast_model: current.fast_model.clone(),
            binary_path: program_override
                .as_ref()
                .map(|path| path.display().to_string()),
            config_dir: config_dir.as_ref().map(|path| path.display().to_string()),
        };
        let endpoint = bridge.and_then(|access| {
            BridgeToken::new(KEY_PLACEHOLDER)
                .ok()
                .map(|token| BridgeEndpoint::new(access.url(), token))
        });
        let synthesized = build_provider_env(&config, endpoint.as_ref())?;
        let via = synthesized.bridged().then(|| bridge.cloned()).flatten();
        let set = synthesized
            .set_vars()
            .iter()
            .filter(|(name, _)| {
                // `apply()` mints a fresh per-launch bridge token and sets `CLAUDE_CONFIG_DIR`
                // after removing any inherited override.
                !(synthesized.bridged() && name.as_str() == AUTH_TOKEN_VAR)
                    && name.as_str() != CLAUDE_CONFIG_DIR_VAR
            })
            .map(|(name, value)| {
                let value = if restore_raw_key
                    && !synthesized.bridged()
                    && value == KEY_PLACEHOLDER
                    && matches!(name.as_str(), API_KEY_VAR | AUTH_TOKEN_VAR)
                    && let Some(raw) = raw_key
                {
                    raw.to_owned()
                } else {
                    value.clone()
                };
                (name.clone(), value)
            })
            .collect();
        Some(Self {
            set,
            remove: synthesized.remove_vars().to_vec(),
            remove_prefixed: synthesized.remove_prefixed().to_vec(),
            models: synthesized.models_overridden(),
            elsewhere: synthesized.elsewhere(),
            program_override,
            config_dir,
            bridge: via,
        })
    }

    /// Whether it points the CLI at another endpoint than Anthropic's: its errors are not a
    /// Claude account's, so no usage limit is read into them.
    #[must_use]
    pub fn elsewhere(&self) -> bool {
        self.elsewhere
    }

    /// Whether it runs the CLI through the `OpenAI` bridge.
    #[must_use]
    pub fn bridged(&self) -> bool {
        self.bridge.is_some()
    }

    /// Makes `launch` run on the provider: the server's own variables for it kept out, its own
    /// set, and the launch's `--model` dropped when the provider's models take its place. On
    /// the bridge, the launch gets a token of its own and holds it; without randomness for one
    /// it gets none, and the bridge refuses it.
    pub fn apply(&self, launch: &mut Launch) {
        if let Some(program) = &self.program_override {
            launch.program.clone_from(program);
        }
        if self.models {
            launch.args.retain(|arg| !arg.starts_with("--model="));
        }
        launch.env_remove.extend(self.remove.iter().cloned());
        launch
            .env_remove_prefixed
            .extend(self.remove_prefixed.iter().cloned());
        launch
            .env
            .retain(|(name, _)| !self.set.iter().any(|(set, _)| set == name));
        launch.env.extend(self.set.iter().cloned());
        if let Some(dir) = &self.config_dir {
            launch
                .env_remove
                .retain(|name| name != CLAUDE_CONFIG_DIR_VAR);
            launch.env.retain(|(name, _)| name != CLAUDE_CONFIG_DIR_VAR);
            launch
                .env
                .push((CLAUDE_CONFIG_DIR_VAR.to_owned(), dir.display().to_string()));
        }
        if let Some(bridge) = &self.bridge {
            launch.env.retain(|(name, _)| name != AUTH_TOKEN_VAR);
            match bridge.grant() {
                Ok((token, grant)) => {
                    launch
                        .env
                        .push((AUTH_TOKEN_VAR.to_owned(), token.as_str().to_owned()));
                    launch.bridge = Some(grant);
                }
                Err(error) => {
                    tracing::error!(%error, "no token for the OpenAI bridge: the agent CLI is refused");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn current(provider: Provider, key: Option<&str>, model: Option<&str>) -> Current {
        Current {
            provider,
            key: key.map(ApiKey::new),
            base_url: None,
            model: model.map(str::to_owned),
            fast_model: None,
            binary_path: None,
            config_dir: None,
            checked: None,
        }
    }

    fn launched(env: &ProviderEnv) -> Launch {
        let mut launch = Launch {
            program: PathBuf::from("claude"),
            args: vec!["--model=claude-opus-5-5".to_owned(), "--verbose".to_owned()],
            env: vec![("MCP_TOOL_TIMEOUT".to_owned(), "1".to_owned())],
            env_remove: vec!["CLAUDECODE".to_owned()],
            env_remove_prefixed: Vec::new(),
            cwd: None,
            bridge: None,
        };
        env.apply(&mut launch);
        launch
    }

    #[test]
    fn deepseek_runs_on_its_anthropic_endpoint_with_its_two_models() {
        let env =
            ProviderEnv::of(&current(Provider::DeepSeek, Some("sk-ds-1"), None), None).unwrap();
        let launch = launched(&env);
        assert_eq!(
            launch.var("ANTHROPIC_BASE_URL"),
            Some("https://api.deepseek.com/anthropic")
        );
        assert_eq!(launch.var("ANTHROPIC_AUTH_TOKEN"), Some("sk-ds-1"));
        assert_eq!(launch.var("ANTHROPIC_MODEL"), Some("deepseek-v4-pro"));
        assert_eq!(
            launch.var("ANTHROPIC_DEFAULT_OPUS_MODEL"),
            Some("deepseek-v4-pro")
        );
        assert_eq!(
            launch.var("ANTHROPIC_DEFAULT_HAIKU_MODEL"),
            Some("deepseek-v4-flash")
        );
        assert_eq!(
            launch.var("ANTHROPIC_SMALL_FAST_MODEL"),
            Some("deepseek-v4-flash")
        );
        assert_eq!(launch.flag("--model"), None, "the provider's models decide");
        assert!(launch.args.contains(&"--verbose".to_owned()));
        assert!(launch.strips("ANTHROPIC_CUSTOM_HEADERS"));
        assert!(launch.strips("CLAUDE_CODE_USE_BEDROCK"));
        assert!(launch.strips("CLAUDE_CODE_OAUTH_TOKEN"));
        assert!(
            launch.strips("CLAUDECODE"),
            "the launch's own removals stay"
        );
        assert!(env.elsewhere());
        assert!(!format!("{env:?}").contains("sk-ds-1"));
    }

    #[test]
    fn anthropic_and_claude_keep_the_configured_model_unless_one_is_saved() {
        let env =
            ProviderEnv::of(&current(Provider::Anthropic, Some("sk-ant-1"), None), None).unwrap();
        let launch = launched(&env);
        assert_eq!(launch.var("ANTHROPIC_API_KEY"), Some("sk-ant-1"));
        assert_eq!(launch.var("ANTHROPIC_BASE_URL"), None);
        assert_eq!(launch.flag("--model"), Some("claude-opus-5-5"));
        assert!(!env.elsewhere());

        let own = ProviderEnv::of(
            &current(Provider::Claude, None, Some("claude-sonnet-5-5")),
            None,
        )
        .unwrap();
        let launch = launched(&own);
        assert_eq!(launch.var("ANTHROPIC_MODEL"), Some("claude-sonnet-5-5"));
        assert_eq!(launch.flag("--model"), None);
        assert!(
            launch.strips("ANTHROPIC_API_KEY"),
            "an inherited key would win over the login"
        );
        assert!(
            !launch.strips("CLAUDE_CODE_OAUTH_TOKEN"),
            "the owner's own login"
        );
    }

    #[test]
    fn openrouter_ollama_and_any_endpoint_get_their_base_and_token() {
        let mut router = current(Provider::OpenRouter, Some("sk-or-1"), Some("z-ai/glm-5"));
        router.fast_model = Some("z-ai/glm-5-air".to_owned());
        let launch = launched(&ProviderEnv::of(&router, None).unwrap());
        assert_eq!(
            launch.var("ANTHROPIC_BASE_URL"),
            Some("https://openrouter.ai/api")
        );
        assert_eq!(launch.var("ANTHROPIC_AUTH_TOKEN"), Some("sk-or-1"));
        assert_eq!(
            launch.var("ANTHROPIC_API_KEY"),
            Some(""),
            "explicitly empty"
        );
        assert_eq!(
            launch.var("ANTHROPIC_DEFAULT_SONNET_MODEL"),
            Some("z-ai/glm-5")
        );
        assert_eq!(
            launch.var("ANTHROPIC_DEFAULT_HAIKU_MODEL"),
            Some("z-ai/glm-5-air")
        );

        let mut ollama = current(Provider::Ollama, None, Some("qwen3-coder"));
        ollama.base_url = Some("http://10.0.0.5:11434".to_owned());
        let launch = launched(&ProviderEnv::of(&ollama, None).unwrap());
        assert_eq!(
            launch.var("ANTHROPIC_BASE_URL"),
            Some("http://10.0.0.5:11434")
        );
        assert_eq!(launch.var("ANTHROPIC_AUTH_TOKEN"), Some(OLLAMA_TOKEN));
        assert_eq!(
            launch.var("ANTHROPIC_SMALL_FAST_MODEL"),
            Some("qwen3-coder")
        );

        let mut any = current(Provider::AnthropicCompatible, Some("tok-1"), Some("m-1"));
        any.base_url = Some("https://gateway.example".to_owned());
        let launch = launched(&ProviderEnv::of(&any, None).unwrap());
        assert_eq!(
            launch.var("ANTHROPIC_BASE_URL"),
            Some("https://gateway.example")
        );
        assert_eq!(launch.var("ANTHROPIC_AUTH_TOKEN"), Some("tok-1"));
    }

    #[test]
    fn openai_runs_through_the_bridge_on_a_token_of_each_launch_s_own() {
        let bridge = BridgeAccess::unserved("http://127.0.0.1:47000");
        let mut saved = current(Provider::OpenAi, Some("sk-proj-saved-key"), Some("gpt-big"));
        saved.fast_model = Some("gpt-small".to_owned());
        let env = ProviderEnv::of(&saved, Some(&bridge)).unwrap();
        assert!(env.bridged() && env.elsewhere());
        let one = launched(&env);
        let two = launched(&env);
        assert_eq!(
            one.var("ANTHROPIC_BASE_URL"),
            Some("http://127.0.0.1:47000")
        );
        assert_eq!(one.var("ANTHROPIC_API_KEY"), Some(""));
        assert_eq!(one.var("ANTHROPIC_MODEL"), Some("gpt-big"));
        assert_eq!(one.var("ANTHROPIC_SMALL_FAST_MODEL"), Some("gpt-small"));
        assert_eq!(one.flag("--model"), None);
        let token = one.var("ANTHROPIC_AUTH_TOKEN").unwrap();
        assert_ne!(
            Some(token),
            two.var("ANTHROPIC_AUTH_TOKEN"),
            "one per launch"
        );
        assert!(bridge.admits(token));
        for (_, value) in &one.env {
            assert!(
                !value.contains("sk-proj-saved-key"),
                "the key stays with the bridge"
            );
        }
        assert!(!format!("{env:?}").contains("sk-proj"));
        assert_eq!(
            ProviderEnv::of(&saved, Some(&bridge)),
            Some(env.clone()),
            "the same provider: the same environment, so a session goes on"
        );
        let token = token.to_owned();
        drop(one);
        assert!(!bridge.admits(&token), "revoked with its launch");

        let local = current(Provider::OpenAiCompatible, None, Some("qwen"));
        let launch = launched(&ProviderEnv::of(&local, Some(&bridge)).unwrap());
        assert!(
            launch.var("ANTHROPIC_AUTH_TOKEN").is_some(),
            "keyless, but a token"
        );
    }

    #[test]
    fn a_provider_that_cannot_run_the_agent_or_lost_its_key_changes_nothing() {
        let bridge = BridgeAccess::unserved("http://127.0.0.1:47000");
        assert_eq!(
            ProviderEnv::of(&current(Provider::OpenAi, Some("sk-1"), Some("m")), None),
            None,
            "no bridge"
        );
        assert_eq!(
            ProviderEnv::of(&current(Provider::OpenAi, None, Some("m")), Some(&bridge)),
            None,
            "no key"
        );
        assert_eq!(
            ProviderEnv::of(
                &current(Provider::OpenAiCompatible, None, None),
                Some(&bridge)
            ),
            None,
            "no model"
        );
        assert_eq!(
            ProviderEnv::of(&current(Provider::Anthropic, None, None), None),
            None
        );
        assert_eq!(
            ProviderEnv::of(&current(Provider::DeepSeek, None, None), None),
            None
        );
    }

    #[test]
    fn claude_provider_applies_custom_binary_path_and_config_dir() {
        let mut custom = current(Provider::Claude, None, None);
        custom.binary_path = Some("/opt/claude/bin/claude".to_owned());
        custom.config_dir = Some("/home/example/.claude-work".to_owned());
        let env = ProviderEnv::of(&custom, None).unwrap();
        let launch = launched(&env);
        assert_eq!(launch.program, PathBuf::from("/opt/claude/bin/claude"));
        assert_eq!(
            launch.var("CLAUDE_CONFIG_DIR"),
            Some("/home/example/.claude-work")
        );
        assert!(launch.strips("ANTHROPIC_API_KEY"));
        assert!(!launch.strips("CLAUDE_CODE_OAUTH_TOKEN"));
    }
}
