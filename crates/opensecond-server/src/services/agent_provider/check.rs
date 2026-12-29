//! Checking a provider: one request that costs nothing and needs the key, which lists the
//! models where the provider can.
//!
//! | provider | asked |
//! |---|---|
//! | `anthropic` | `GET <OPENSECOND_ANTHROPIC_URL>/v1/models` with `x-api-key` |
//! | `anthropic-compatible` | `GET <base>/v1/models` with the key as bearer (a 404: no list) |
//! | `deepseek` | `GET <base>/models` with the key as bearer |
//! | `openrouter` | `GET <base>/v1/key` with the key as bearer (its model list is open to anyone), then `GET <base>/v1/models` |
//! | `ollama` | `GET <base>/api/version` (0.14 or later speaks Anthropic's API), then `GET <base>/api/tags` |
//! | `openai`, `openai-compatible` | `GET <base>/models` with the key as bearer |
//! | `claude` | nothing: only the CLI can check its own login |
//!
//! Redirects are never followed, so a key is sent only where it was meant to go.

use std::fmt;
use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_api::agent_provider::ProviderModel;
use opensecond_model_gateway::{
    ApiKey as GatewayApiKey, HttpRequest, HttpResponse, PROBE_BODY_LIMIT, PROBE_TIMEOUT_SECS,
    ProbeError, ProbeTarget, build_ollama_tags_request, build_openrouter_models_request,
    build_probe_request, parse_ollama_version, parse_probe_response,
};

pub use opensecond_model_gateway::{ANTHROPIC_VERSION, OLLAMA_SINCE};

use super::{ApiKey, Provider};
use crate::error::chain;
use crate::services::messaging::web::{WebAnswer, WebClient, WebRequest};

/// How long a check may take.
const CHECK_WAIT: Duration = Duration::from_secs(PROBE_TIMEOUT_SECS);

/// The longest answer a check reads (`OpenRouter`'s list of every model is the largest).
const CHECK_LIMIT: usize = PROBE_BODY_LIMIT;

/// A provider to check: which, where, and with what key.
#[derive(Clone, Debug)]
pub struct Target {
    /// The provider.
    pub provider: Provider,
    /// Its address, when not its usual one.
    pub base_url: Option<String>,
    /// Its key, when it takes one.
    pub key: Option<ApiKey>,
}

/// What a provider said of a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderCheck {
    /// It let the server in, and lists these models.
    Accepted(Vec<ProviderModel>),
    /// It refused the key (unknown, revoked, or not allowed), or needs one.
    Refused,
    /// It is a version too old to run the agent: this one.
    TooOld(String),
    /// No answer that says either: why, for the log.
    Unreachable(String),
}

/// The model providers' APIs, as far as checking one goes.
pub trait ProviderApi: fmt::Debug + Send + Sync {
    /// Asks `target`'s provider whether it lets the server in, and which models it lists.
    fn check<'a>(&'a self, target: &'a Target) -> BoxFuture<'a, ProviderCheck>;
}

/// No provider reachable: every check is unanswered.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoProviderApi;

impl ProviderApi for NoProviderApi {
    fn check<'a>(&'a self, _: &'a Target) -> BoxFuture<'a, ProviderCheck> {
        Box::pin(async {
            ProviderCheck::Unreachable("no provider can be reached from this server".to_owned())
        })
    }
}

/// The providers over HTTPS (or plain HTTP, for one on the owner's network), Anthropic's at
/// `OPENSECOND_ANTHROPIC_URL`.
#[derive(Clone, Debug)]
pub struct HttpProviderApi {
    web: WebClient,
    anthropic: String,
}

impl HttpProviderApi {
    /// The providers' APIs through `web`, Anthropic's at `anthropic` (without `/v1`).
    #[must_use]
    pub fn new(web: WebClient, anthropic: &str) -> Self {
        Self {
            web,
            anthropic: anthropic.trim_end_matches('/').to_owned(),
        }
    }

    /// Sends a gateway-built probe [`HttpRequest`] through `self.web`, injecting `key` if it
    /// could not be pre-validated into the [`ProbeTarget`].
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        let mut web_request = WebRequest::get(request.url, CHECK_WAIT).limit(CHECK_LIMIT);
        for (name, value) in request.headers {
            web_request = web_request.header(&name, &value);
        }
        self.web
            .send(web_request)
            .await
            .map(|answer| answer_to_response(&answer))
            .map_err(|error| chain(&error))
    }

    /// Builds a [`ProbeTarget`] for `target`, routing Anthropic probes to `self.anthropic`.
    fn probe_target(&self, target: &Target) -> (ProbeTarget, Option<ApiKey>) {
        let base_url = match target.provider {
            Provider::Anthropic => Some(self.anthropic.clone()),
            _ => target.base_url.clone(),
        };
        let (api_key, fallback_key) = match target.key.as_ref() {
            Some(key) => match GatewayApiKey::new(key.as_str()) {
                Ok(validated) => (Some(validated), None),
                Err(_) => (None, Some(key.clone())),
            },
            None => (None, None),
        };
        (
            ProbeTarget::new(target.provider.gateway(), base_url, api_key),
            fallback_key,
        )
    }

    /// Attaches auth headers when the key was shorter than the gateway's save-time minimum.
    fn attach_fallback_key(
        mut request: HttpRequest,
        provider: Provider,
        key: Option<&ApiKey>,
    ) -> HttpRequest {
        if let Some(key) = key {
            request = match provider {
                Provider::Anthropic => request.with_header("x-api-key", key.as_str()),
                Provider::Claude | Provider::Ollama => request,
                Provider::AnthropicCompatible
                | Provider::OpenRouter
                | Provider::DeepSeek
                | Provider::OpenAi
                | Provider::OpenAiCompatible => request.with_bearer(key.as_str()),
            };
        }
        request
    }

    /// Builds a request via the gateway, falling back only for non-loopback plain `http://` URLs
    /// (which OpenSecond allows for local-network endpoints).
    fn build_request(
        provider: Provider,
        key: Option<&ApiKey>,
        base: &str,
        fallback_path: &str,
        built: Result<HttpRequest, opensecond_model_gateway::ValidationError>,
    ) -> HttpRequest {
        let request = built.unwrap_or_else(|_| {
            let mut req = HttpRequest::get(format!("{base}{fallback_path}"));
            if matches!(
                provider,
                Provider::Anthropic | Provider::AnthropicCompatible
            ) {
                req = req.with_header("anthropic-version", ANTHROPIC_VERSION);
            }
            req
        });
        Self::attach_fallback_key(request, provider, key)
    }

    fn initial_request(
        target: &ProbeTarget,
        provider: Provider,
        key: Option<&ApiKey>,
        base: &str,
        fallback_path: &str,
    ) -> HttpRequest {
        let built = build_probe_request(target).and_then(|opt| {
            opt.ok_or(opensecond_model_gateway::ValidationError::MissingBaseUrl {
                provider: provider.name(),
            })
        });
        Self::build_request(provider, key, base, fallback_path, built)
    }

    /// Ollama at `base`: its version first, then its models.
    async fn ollama(&self, probe_target: &ProbeTarget, base: &str) -> ProviderCheck {
        let version_req =
            Self::initial_request(probe_target, Provider::Ollama, None, base, "/api/version");
        let version_resp = match self.send(version_req).await {
            Ok(resp) => resp,
            Err(why) => return ProviderCheck::Unreachable(why),
        };
        if let Err(err) = parse_ollama_version(&version_resp) {
            return check_from_probe_error(Provider::Ollama, err);
        }
        let tags_req = Self::build_request(
            Provider::Ollama,
            None,
            base,
            "/api/tags",
            build_ollama_tags_request(probe_target),
        );
        listed(Provider::Ollama, self.send(tags_req).await)
    }
}

impl ProviderApi for HttpProviderApi {
    fn check<'a>(&'a self, target: &'a Target) -> BoxFuture<'a, ProviderCheck> {
        Box::pin(async move {
            let provider = target.provider;
            if provider == Provider::Claude {
                // Only the CLI can check its own login: nothing to ask.
                return ProviderCheck::Accepted(Vec::new());
            }
            let (probe_target, fallback_key) = self.probe_target(target);
            let fallback_key = fallback_key.as_ref();
            let base = probe_target
                .base_url
                .as_deref()
                .or_else(|| provider.default_url())
                .unwrap_or_default();
            match provider {
                Provider::Claude => ProviderCheck::Accepted(Vec::new()),
                Provider::Ollama => self.ollama(&probe_target, base).await,
                Provider::OpenRouter => {
                    let key_req = Self::initial_request(
                        &probe_target,
                        provider,
                        fallback_key,
                        base,
                        "/v1/key",
                    );
                    match self.send(key_req).await {
                        Ok(resp) if matches!(resp.status, 401 | 403) => ProviderCheck::Refused,
                        Ok(resp) if !resp.is_success() => ProviderCheck::Unreachable(format!(
                            "{} answered {}",
                            provider.name(),
                            http_status(resp.status)
                        )),
                        Ok(_) => {
                            let models_req = Self::build_request(
                                provider,
                                fallback_key,
                                base,
                                "/v1/models",
                                build_openrouter_models_request(&probe_target),
                            );
                            listed(provider, self.send(models_req).await)
                        }
                        Err(why) => ProviderCheck::Unreachable(why),
                    }
                }
                Provider::Anthropic | Provider::AnthropicCompatible => {
                    let req = Self::initial_request(
                        &probe_target,
                        provider,
                        fallback_key,
                        base,
                        "/v1/models?limit=1000",
                    );
                    listed(provider, self.send(req).await)
                }
                Provider::DeepSeek | Provider::OpenAi | Provider::OpenAiCompatible => {
                    let req = Self::initial_request(
                        &probe_target,
                        provider,
                        fallback_key,
                        base,
                        "/models",
                    );
                    listed(provider, self.send(req).await)
                }
            }
        })
    }
}

fn answer_to_response(answer: &WebAnswer) -> HttpResponse {
    HttpResponse {
        status: answer.status.as_u16(),
        headers: Vec::new(),
        body: answer.body.to_vec(),
    }
}

fn http_status(code: u16) -> reqwest::StatusCode {
    reqwest::StatusCode::from_u16(code).unwrap_or(reqwest::StatusCode::INTERNAL_SERVER_ERROR)
}

fn check_from_probe_error(provider: Provider, error: ProbeError) -> ProviderCheck {
    match error {
        ProbeError::Refused { .. } => ProviderCheck::Refused,
        ProbeError::TooOld { version, .. } => ProviderCheck::TooOld(version),
        ProbeError::UnexpectedStatus { status, .. } => ProviderCheck::Unreachable(format!(
            "{} answered {}",
            provider.name(),
            http_status(status)
        )),
        ProbeError::InvalidResponse { .. } => ProviderCheck::Unreachable(format!(
            "{} answered, but not with a list of models",
            provider.name()
        )),
        other => ProviderCheck::Unreachable(other.to_string()),
    }
}

/// The models `answer` lists, as `provider` lists them.
fn listed(provider: Provider, answer: Result<HttpResponse, String>) -> ProviderCheck {
    match answer {
        Ok(response) => match parse_probe_response(provider.gateway(), &response) {
            Ok(models) => ProviderCheck::Accepted(
                models
                    .into_iter()
                    .map(|model| ProviderModel {
                        id: model.id,
                        name: model.display_name,
                    })
                    .collect(),
            ),
            Err(error) => check_from_probe_error(provider, error),
        },
        Err(why) => ProviderCheck::Unreachable(why),
    }
}

#[cfg(test)]
mod tests {
    use opensecond_model_gateway::version_at_least;
    use serde_json::json;

    use super::*;

    fn models(provider: Provider, body: &serde_json::Value) -> Option<Vec<ProviderModel>> {
        let response = HttpResponse::new(200, body.to_string());
        parse_probe_response(provider.gateway(), &response)
            .ok()
            .map(|items| {
                items
                    .into_iter()
                    .map(|item| ProviderModel {
                        id: item.id,
                        name: item.display_name,
                    })
                    .collect()
            })
    }

    #[test]
    fn models_are_read_as_each_provider_lists_them() {
        let anthropic =
            json!({ "data": [{ "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5" }] });
        assert_eq!(
            models(Provider::Anthropic, &anthropic).unwrap(),
            [ProviderModel {
                id: "claude-opus-5-5".to_owned(),
                name: Some("Claude Opus 5.5".to_owned())
            }]
        );
        let ollama =
            json!({ "models": [{ "name": "qwen3-coder:latest", "size": 1 }, { "size": 2 }] });
        assert_eq!(
            models(Provider::Ollama, &ollama).unwrap(),
            [ProviderModel {
                id: "qwen3-coder:latest".to_owned(),
                name: None
            }]
        );
        assert_eq!(
            models(Provider::DeepSeek, &json!({ "data": [] })).unwrap(),
            []
        );
        assert_eq!(models(Provider::OpenAi, &json!("<html>")), None);
    }

    #[test]
    fn ollama_speaks_anthropic_s_api_from_0_14() {
        for (version, ok) in [
            ("0.14.0", true),
            ("0.14", true),
            ("0.15.1-rc2", true),
            ("1.0.0", true),
            ("0.13.9", false),
            ("0.9", false),
            ("", false),
            ("dev", false),
        ] {
            assert_eq!(version_at_least(version, OLLAMA_SINCE), ok, "{version}");
        }
    }
}
