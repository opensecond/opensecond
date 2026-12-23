//! Inference backend seam (`PerceiveBackend`) supporting disabled-by-default fail-open
//! operation, local `llama.cpp` (`llama-server`) GBNF endpoints, and `Hosted Perceive`
//! HTTPS endpoints (`ADR 0042` Phase 2d).

use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use opensecond_perceive::{
    DeterministicStubModel, GeneratedToken, LiftRequest, ModelMeta, PerceptionModel as _,
    RawModelOutput, TopTokenLogprob,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use url::{Host, Url};
use utoipa::ToSchema;

use crate::protocol::{
    DEFAULT_MAX_TOKENS, DEFAULT_TOP_LOGPROBS, PerceiveWireProtocol,
    build_local_chat_completion_json_with_prompt,
};

const MAX_RESPONSE_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Active perception inference backend kind.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    /// Disabled by default: zero network calls, zero weights loaded, safe fail-open hooks.
    #[default]
    Disabled,
    /// Local `llama.cpp` (`llama-server`) HTTP/JSON chat-completions endpoint with GBNF + logprobs.
    LocalLlamaCpp,
    /// Remote `Hosted Perceive` HTTPS endpoint (or loopback mock for tests).
    HostedHttp,
}

impl BackendKind {
    /// Canonical lowercase `snake_case` wire label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::LocalLlamaCpp => "local_llama_cpp",
            Self::HostedHttp => "hosted_http",
        }
    }

    /// Parses a backend mode string (`disabled`, `local_llama_cpp`/`local`, or
    /// `hosted_http`/`hosted`), returning `None` for unrecognized values.
    #[must_use]
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "disabled" | "off" | "none" => Some(Self::Disabled),
            "local_llama_cpp" | "local" => Some(Self::LocalLlamaCpp),
            "hosted_http" | "hosted" => Some(Self::HostedHttp),
            _ => None,
        }
    }
}

/// Optional CLI / environment bootstrap defaults applied when persisted Perceive settings are
/// not yet present in `plugin:perceive:*`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PerceiveBootstrapConfig {
    /// Optional backend override (`disabled`, `local_llama_cpp`, `hosted_http`).
    pub backend: Option<BackendKind>,
    /// Optional local `llama-server` endpoint URL (`OPENSECOND_PERCEIVE_LOCAL_URL`).
    pub local_endpoint_url: Option<String>,
    /// Optional hosted Perceive endpoint URL (`OPENSECOND_PERCEIVE_HOSTED_URL`).
    pub hosted_endpoint_url: Option<String>,
    /// Optional bearer token env var name (`OPENSECOND_PERCEIVE_API_KEY_ENV`).
    pub api_key_env: Option<String>,
    /// Optional model identifier (`OPENSECOND_PERCEIVE_MODEL_ID`).
    pub model_id: Option<String>,
    /// Optional model version tag (`OPENSECOND_PERCEIVE_MODEL_VERSION`).
    pub model_version: Option<String>,
    /// Optional quantization tag (`OPENSECOND_PERCEIVE_QUANTIZATION`).
    pub quantization: Option<String>,
    /// Optional external `GGUF` artifact path (`OPENSECOND_PERCEIVE_MODEL_PATH`).
    pub model_path: Option<String>,
    /// Optional expected `SHA-256` digest (`OPENSECOND_PERCEIVE_EXPECTED_SHA256`).
    pub expected_sha256: Option<String>,
    /// Optional `manifest.json` path (`OPENSECOND_PERCEIVE_MANIFEST_PATH`).
    pub manifest_path: Option<String>,
    /// Optional `calibration.json` path (`OPENSECOND_PERCEIVE_CALIBRATION_PATH`).
    pub calibration_path: Option<String>,
    /// Optional inference timeout in milliseconds (`OPENSECOND_PERCEIVE_TIMEOUT_MS`).
    pub inference_timeout_ms: Option<u64>,
    /// Optional context token budget (`OPENSECOND_PERCEIVE_MAX_CONTEXT_TOKENS`).
    pub max_context_tokens: Option<usize>,
}

impl PerceiveBootstrapConfig {
    /// Reads bootstrap defaults from standard `OPENSECOND_PERCEIVE_*` environment variables.
    #[must_use]
    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Reads bootstrap defaults from an arbitrary key-lookup function (useful in tests).
    #[must_use]
    pub fn from_lookup<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let non_empty = |key: &str| {
            lookup(key)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        Self {
            backend: non_empty("OPENSECOND_PERCEIVE_BACKEND")
                .and_then(|v| BackendKind::parse_str(&v)),
            local_endpoint_url: non_empty("OPENSECOND_PERCEIVE_LOCAL_URL"),
            hosted_endpoint_url: non_empty("OPENSECOND_PERCEIVE_HOSTED_URL"),
            api_key_env: non_empty("OPENSECOND_PERCEIVE_API_KEY_ENV"),
            model_id: non_empty("OPENSECOND_PERCEIVE_MODEL_ID"),
            model_version: non_empty("OPENSECOND_PERCEIVE_MODEL_VERSION"),
            quantization: non_empty("OPENSECOND_PERCEIVE_QUANTIZATION"),
            model_path: non_empty("OPENSECOND_PERCEIVE_MODEL_PATH"),
            expected_sha256: non_empty("OPENSECOND_PERCEIVE_EXPECTED_SHA256"),
            manifest_path: non_empty("OPENSECOND_PERCEIVE_MANIFEST_PATH"),
            calibration_path: non_empty("OPENSECOND_PERCEIVE_CALIBRATION_PATH"),
            inference_timeout_ms: non_empty("OPENSECOND_PERCEIVE_TIMEOUT_MS")
                .and_then(|v| v.parse::<u64>().ok()),
            max_context_tokens: non_empty("OPENSECOND_PERCEIVE_MAX_CONTEXT_TOKENS")
                .and_then(|v| v.parse::<usize>().ok()),
        }
    }

    /// Returns `true` when no bootstrap override field is set.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.backend.is_none()
            && self.local_endpoint_url.is_none()
            && self.hosted_endpoint_url.is_none()
            && self.api_key_env.is_none()
            && self.model_id.is_none()
            && self.model_version.is_none()
            && self.quantization.is_none()
            && self.model_path.is_none()
            && self.expected_sha256.is_none()
            && self.manifest_path.is_none()
            && self.calibration_path.is_none()
            && self.inference_timeout_ms.is_none()
            && self.max_context_tokens.is_none()
    }
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Connectivity / readiness status returned by [`PerceiveBackend::probe`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendProbe {
    /// `true` when the target backend responded cleanly to a readiness probe.
    pub reachable: bool,
    /// Measured probe round-trip latency in milliseconds, if attempted.
    #[serde(default)]
    pub latency_ms: Option<f64>,
    /// Concise human-readable status detail.
    pub detail: String,
}

/// Errors produced while configuring or calling a [`PerceiveBackend`].
#[derive(Debug, Error)]
pub enum BackendError {
    /// No local or hosted backend is configured; callers should fail open.
    #[error("perception backend is disabled")]
    Disabled,
    /// Endpoint URL, environment variable name, or backend option is invalid.
    #[error("invalid perception backend configuration: {0}")]
    InvalidConfig(String),
    /// Request exceeded the configured inference deadline.
    #[error("perception backend timed out after {0} ms")]
    Timeout(u64),
    /// Underlying HTTP transport error.
    #[error("perception HTTP request failed: {0}")]
    Http(#[source] reqwest::Error),
    /// Target server returned a non-2xx HTTP status.
    #[error("perception backend returned HTTP {status}: {body}")]
    BadStatus {
        /// HTTP status code.
        status: u16,
        /// Truncated error body.
        body: String,
    },
    /// Target server returned a malformed or oversized response payload.
    #[error("invalid perception backend response: {0}")]
    InvalidResponse(String),
}

/// Async inference seam connecting zero-I/O `opensecond-perceive` to local `llama.cpp` or
/// Hosted Perceive endpoints.
pub trait PerceiveBackend: Send + Sync + fmt::Debug + 'static {
    /// Backend category implemented by this instance.
    fn kind(&self) -> BackendKind;

    /// Non-sensitive human-readable backend label (host/model tag; never secrets).
    fn label(&self) -> &str;

    /// Executes constrained perception decoding for `request`.
    fn lift<'a>(
        &'a self,
        request: &'a LiftRequest,
    ) -> BoxFuture<'a, Result<RawModelOutput, BackendError>>;

    /// Probes backend reachability without running an inference lift.
    fn probe(&self) -> BoxFuture<'_, BackendProbe>;
}

/// Default fail-open backend when no local `llama-server` or Hosted endpoint is configured.
#[derive(Clone, Copy, Debug, Default)]
pub struct DisabledBackend;

impl PerceiveBackend for DisabledBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Disabled
    }

    fn label(&self) -> &'static str {
        "disabled"
    }

    fn lift<'a>(
        &'a self,
        _request: &'a LiftRequest,
    ) -> BoxFuture<'a, Result<RawModelOutput, BackendError>> {
        Box::pin(async { Err(BackendError::Disabled) })
    }

    fn probe(&self) -> BoxFuture<'_, BackendProbe> {
        Box::pin(async {
            BackendProbe {
                reachable: false,
                latency_ms: None,
                detail: "disabled (no local GGUF server or hosted endpoint configured)".to_owned(),
            }
        })
    }
}

/// In-memory deterministic backend wrapping [`opensecond_perceive::DeterministicStubModel`] for
/// integration tests and deterministic replays.
#[derive(Clone, Copy, Debug, Default)]
pub struct StubPerceiveBackend;

impl PerceiveBackend for StubPerceiveBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::LocalLlamaCpp
    }

    fn label(&self) -> &'static str {
        "deterministic-stub"
    }

    fn lift<'a>(
        &'a self,
        request: &'a LiftRequest,
    ) -> BoxFuture<'a, Result<RawModelOutput, BackendError>> {
        Box::pin(async move {
            DeterministicStubModel::new()
                .lift(request)
                .map_err(|err| BackendError::InvalidResponse(err.to_string()))
        })
    }

    fn probe(&self) -> BoxFuture<'_, BackendProbe> {
        Box::pin(async {
            BackendProbe {
                reachable: true,
                latency_ms: Some(0.1),
                detail: "deterministic in-memory perceive stub ready".to_owned(),
            }
        })
    }
}

/// Local `llama.cpp` (`llama-server`) HTTP adapter sending either native `v2` prompts with strict
/// JSON Schema or legacy `v1` prompts with GBNF grammar, plus `logprobs: true`, to
/// `/v1/chat/completions`.
#[derive(Clone, Debug)]
pub struct LocalLlamaCppBackend {
    client: reqwest::Client,
    completions_url: Url,
    health_url: Url,
    model_id: String,
    model_version: String,
    quantization: Option<String>,
    protocol: PerceiveWireProtocol,
    max_tokens: u32,
    system_prompt_override: Option<String>,
    label: String,
    timeout_ms: u64,
}

impl LocalLlamaCppBackend {
    /// Builds a [`LocalLlamaCppBackend`] targeting `endpoint_url` (must use `https://` or
    /// loopback `http://127.0.0.1` / `localhost` / `[::1]`).
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::InvalidConfig`] if `endpoint_url` is malformed or points plain
    /// `http://` at a non-loopback host, or if TLS setup fails.
    pub fn new(
        endpoint_url: &str,
        model_id: impl Into<String>,
        model_version: impl Into<String>,
        quantization: Option<String>,
        timeout: Duration,
    ) -> Result<Self, BackendError> {
        let base = validate_local_endpoint_url(endpoint_url)?;
        let completions_url =
            resolve_endpoint(&base, &["/chat/completions"], "v1/chat/completions");
        let health_url = resolve_health_url(&base);
        let client = build_http_client(timeout)?;
        let model_id = model_id.into();
        let model_version = model_version.into();
        let protocol = PerceiveWireProtocol::for_model_version(&model_version);
        let label = format!(
            "local llama-server ({})",
            base.host_str().unwrap_or("localhost")
        );
        Ok(Self {
            client,
            completions_url,
            health_url,
            model_id,
            model_version,
            quantization,
            protocol,
            max_tokens: DEFAULT_MAX_TOKENS,
            system_prompt_override: None,
            label,
            timeout_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
        })
    }

    /// Returns the active wire request protocol (`v2` JSON Schema or legacy `v1` GBNF).
    #[must_use]
    pub const fn protocol(&self) -> PerceiveWireProtocol {
        self.protocol
    }

    /// Overrides the wire request protocol selected from `model_version`.
    #[must_use]
    pub const fn with_protocol(mut self, protocol: PerceiveWireProtocol) -> Self {
        self.protocol = protocol;
        self
    }

    /// Overrides the `max_tokens` cap sent in local chat-completion requests.
    #[must_use]
    pub const fn with_max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = max_tokens;
        self
    }

    /// Overrides the `v2` system prompt sent in local chat-completion requests.
    #[must_use]
    pub fn with_system_prompt_override(mut self, prompt: impl Into<String>) -> Self {
        self.system_prompt_override = Some(prompt.into());
        self
    }
}

impl PerceiveBackend for LocalLlamaCppBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::LocalLlamaCpp
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn lift<'a>(
        &'a self,
        request: &'a LiftRequest,
    ) -> BoxFuture<'a, Result<RawModelOutput, BackendError>> {
        Box::pin(async move {
            let started = Instant::now();
            let body_json = build_local_chat_completion_json_with_prompt(
                self.protocol,
                &self.model_id,
                request,
                self.max_tokens,
                DEFAULT_TOP_LOGPROBS,
                self.system_prompt_override.as_deref(),
            )
            .map_err(|err| BackendError::InvalidConfig(err.to_string()))?;
            let response = self
                .client
                .post(self.completions_url.clone())
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body_json)
                .send()
                .await
                .map_err(|err| map_reqwest_err(err, self.timeout_ms))?;

            let value = read_json_response(response).await?;
            let meta = ModelMeta {
                model_id: self.model_id.clone(),
                model_version: self.model_version.clone(),
                quantization: self.quantization.clone(),
                // llama-server compiles strict json_schema into server-side GBNF constraints.
                gbnf_constrained: true,
            };
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            // Never rewrite raw_json enum strings here: token logprob byte offsets align directly
            // with raw_json, and opensecond_perceive::parse_candidate_lift deserializes v2 aliases
            // (Ask->Question, Asserted->Fact, Proposed->Plan, Affirmative->Assert, Negative->Retract).
            parse_openai_chat_completion(&value, meta, elapsed_ms)
        })
    }

    fn probe(&self) -> BoxFuture<'_, BackendProbe> {
        Box::pin(async move { probe_health_endpoint(&self.client, &self.health_url).await })
    }
}

/// Hosted HTTP adapter targeting `Hosted Perceive` over TLS (`https://`, or loopback
/// `http://` in local tests) with optional bearer token read from an environment variable.
#[derive(Clone, Debug)]
pub struct HostedHttpBackend {
    client: reqwest::Client,
    lift_url: Url,
    health_url: Url,
    api_key_env: Option<String>,
    model_id: String,
    model_version: String,
    label: String,
    timeout_ms: u64,
}

impl HostedHttpBackend {
    /// Builds a [`HostedHttpBackend`] targeting `endpoint_url` (`https://` required for remote
    /// hosts; loopback `http://` allowed for tests) and reading bearer auth from `api_key_env`
    /// at request time.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::InvalidConfig`] if `endpoint_url` is not valid `https://` (or
    /// loopback `http://`) or if `api_key_env` is not a valid environment variable name.
    pub fn new(
        endpoint_url: &str,
        api_key_env: Option<String>,
        model_id: impl Into<String>,
        model_version: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, BackendError> {
        let base = validate_hosted_endpoint_url(endpoint_url)?;
        let api_key_env = match api_key_env {
            Some(name) if !name.trim().is_empty() => {
                let trimmed = name.trim().to_owned();
                if !is_valid_env_var_name(&trimmed) {
                    return Err(BackendError::InvalidConfig(format!(
                        "api_key_env must be an environment variable identifier ([A-Z0-9_]+), got '{trimmed}'"
                    )));
                }
                Some(trimmed)
            }
            _ => None,
        };
        let lift_url = resolve_endpoint(&base, &["/lift", "/chat/completions"], "v1/perceive/lift");
        let health_url = resolve_health_url(&base);
        let client = build_http_client(timeout)?;
        let model_id = model_id.into();
        let model_version = model_version.into();
        let label = format!("hosted ({})", base.host_str().unwrap_or("remote"));
        Ok(Self {
            client,
            lift_url,
            health_url,
            api_key_env,
            model_id,
            model_version,
            label,
            timeout_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
        })
    }
}

impl PerceiveBackend for HostedHttpBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::HostedHttp
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn lift<'a>(
        &'a self,
        request: &'a LiftRequest,
    ) -> BoxFuture<'a, Result<RawModelOutput, BackendError>> {
        Box::pin(async move {
            let started = Instant::now();
            let body = json!({
                "schema_version": request.schema_version,
                "envelope_id": request.envelope_id,
                "scope": request.scope,
                "model": self.model_id,
                "system_prompt": request.system_prompt,
                "user_prompt": request.user_prompt,
                "json_schema": request.json_schema,
                "gbnf_grammar": request.gbnf_grammar,
                "messages": [
                    { "role": "system", "content": request.system_prompt },
                    { "role": "user", "content": request.user_prompt },
                ],
                "temperature": 0.0,
                "max_tokens": DEFAULT_MAX_TOKENS,
                "logprobs": true,
                "top_logprobs": DEFAULT_TOP_LOGPROBS,
            });
            let mut req = self.client.post(self.lift_url.clone()).json(&body);
            if let Some(env_var) = &self.api_key_env
                && let Ok(token) = std::env::var(env_var)
            {
                let trimmed = token.trim();
                if !trimmed.is_empty() {
                    req = req.bearer_auth(trimmed);
                }
            }

            let response = req
                .send()
                .await
                .map_err(|err| map_reqwest_err(err, self.timeout_ms))?;

            let value = read_json_response(response).await?;
            let meta = ModelMeta {
                model_id: self.model_id.clone(),
                model_version: self.model_version.clone(),
                quantization: None,
                gbnf_constrained: true,
            };
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            parse_hosted_response(&value, meta, elapsed_ms)
        })
    }

    fn probe(&self) -> BoxFuture<'_, BackendProbe> {
        Box::pin(async move { probe_health_endpoint(&self.client, &self.health_url).await })
    }
}

/// Validates a local `llama-server` endpoint URL (`https://` or loopback `http://`).
///
/// # Errors
///
/// Returns [`BackendError::InvalidConfig`] on syntax errors or non-loopback plain `http://`.
pub fn validate_local_endpoint_url(raw: &str) -> Result<Url, BackendError> {
    let url = parse_http_url(raw)?;
    if url.scheme() == "https" || is_loopback_host(url.host().as_ref()) {
        Ok(url)
    } else {
        Err(BackendError::InvalidConfig(
            "localEndpointUrl must use https:// or loopback http:// (localhost / 127.0.0.1 / [::1])"
                .to_owned(),
        ))
    }
}

/// Validates a `Hosted Perceive` endpoint URL (`https://` required for remote hosts;
/// loopback `http://` permitted for local tests and reverse proxies).
///
/// # Errors
///
/// Returns [`BackendError::InvalidConfig`] on syntax errors or non-loopback `http://`.
pub fn validate_hosted_endpoint_url(raw: &str) -> Result<Url, BackendError> {
    let url = parse_http_url(raw)?;
    if url.scheme() == "https" || is_loopback_host(url.host().as_ref()) {
        Ok(url)
    } else {
        Err(BackendError::InvalidConfig(
            "hostedEndpointUrl must use https:// for non-loopback hosts".to_owned(),
        ))
    }
}

/// Validates that `name` is an environment variable identifier rather than an embedded secret.
#[must_use]
pub fn is_valid_env_var_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    let first_ok = bytes[0].is_ascii_alphabetic() || bytes[0] == b'_';
    first_ok
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn parse_http_url(raw: &str) -> Result<Url, BackendError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(BackendError::InvalidConfig(
            "endpoint URL must not be empty".to_owned(),
        ));
    }
    let url = Url::parse(trimmed)
        .map_err(|err| BackendError::InvalidConfig(format!("invalid endpoint URL: {err}")))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(BackendError::InvalidConfig(
            "endpoint URL must have an http(s) scheme and host".to_owned(),
        ));
    }
    Ok(url)
}

fn is_loopback_host(host: Option<&Host<&str>>) -> bool {
    match host {
        Some(Host::Domain(domain)) => {
            domain.eq_ignore_ascii_case("localhost")
                || domain.to_ascii_lowercase().ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => IpAddr::V4(*ip).is_loopback(),
        Some(Host::Ipv6(ip)) => IpAddr::V6(*ip).is_loopback(),
        None => false,
    }
}

fn resolve_endpoint(base: &Url, exact_suffixes: &[&str], default_rel: &str) -> Url {
    let path = base.path().trim_end_matches('/');
    if exact_suffixes.iter().any(|suffix| path.ends_with(suffix)) {
        return base.clone();
    }
    let mut url = base.clone();
    let next_path = if path.is_empty() {
        format!("/{default_rel}")
    } else {
        format!("{path}/{default_rel}")
    };
    url.set_path(&next_path);
    url
}

fn resolve_health_url(base: &Url) -> Url {
    let mut url = base.clone();
    url.set_path("/health");
    url.set_query(None);
    url
}

fn build_http_client(timeout: Duration) -> Result<reqwest::Client, BackendError> {
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| BackendError::InvalidConfig(format!("TLS setup failed: {err}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(timeout)
        .build()
        .map_err(|err| BackendError::InvalidConfig(format!("HTTP client build failed: {err}")))
}

fn map_reqwest_err(err: reqwest::Error, timeout_ms: u64) -> BackendError {
    if err.is_timeout() {
        BackendError::Timeout(timeout_ms)
    } else {
        BackendError::Http(err)
    }
}

async fn read_json_response(mut response: reqwest::Response) -> Result<Value, BackendError> {
    let status = response.status();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(BackendError::Http)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BODY_BYTES {
            return Err(BackendError::InvalidResponse(format!(
                "response exceeded {MAX_RESPONSE_BODY_BYTES} byte limit"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }

    if !status.is_success() {
        let preview = String::from_utf8_lossy(&bytes);
        let truncated: String = preview.chars().take(240).collect();
        return Err(BackendError::BadStatus {
            status: status.as_u16(),
            body: truncated,
        });
    }

    serde_json::from_slice(&bytes)
        .map_err(|err| BackendError::InvalidResponse(format!("invalid JSON body: {err}")))
}

async fn probe_health_endpoint(client: &reqwest::Client, url: &Url) -> BackendProbe {
    let started = Instant::now();
    match client.get(url.clone()).send().await {
        Ok(resp) => {
            let latency_ms = started.elapsed().as_secs_f64() * 1000.0;
            if resp.status().is_success() {
                BackendProbe {
                    reachable: true,
                    latency_ms: Some(latency_ms),
                    detail: format!(
                        "HTTP {} from {}",
                        resp.status().as_u16(),
                        url.host_str().unwrap_or("endpoint")
                    ),
                }
            } else {
                BackendProbe {
                    reachable: false,
                    latency_ms: Some(latency_ms),
                    detail: format!("HTTP {} from health check", resp.status().as_u16()),
                }
            }
        }
        Err(err) => BackendProbe {
            reachable: false,
            latency_ms: None,
            detail: format!("health check unreachable: {err}"),
        },
    }
}

fn parse_hosted_response(
    value: &Value,
    default_meta: ModelMeta,
    elapsed_ms: f64,
) -> Result<RawModelOutput, BackendError> {
    if value.get("raw_json").is_some() {
        let mut out: RawModelOutput = serde_json::from_value(value.clone()).map_err(|err| {
            BackendError::InvalidResponse(format!("invalid RawModelOutput payload: {err}"))
        })?;
        if out.latency_ms.is_none() {
            out.latency_ms = Some(elapsed_ms);
        }
        return Ok(out);
    }
    if value.get("choices").is_some() {
        return parse_openai_chat_completion(value, default_meta, elapsed_ms);
    }
    if value.get("track_b").is_some() && value.get("track_a").is_some() {
        let raw_json = serde_json::to_string(value).map_err(|err| {
            BackendError::InvalidResponse(format!(
                "failed serializing CandidateLift payload: {err}"
            ))
        })?;
        return Ok(RawModelOutput {
            raw_json,
            tokens: Vec::new(),
            precomputed_signal: None,
            model_meta: default_meta,
            latency_ms: Some(elapsed_ms),
        });
    }
    Err(BackendError::InvalidResponse(
        "hosted response did not contain raw_json, choices, or track_b/track_a".to_owned(),
    ))
}

fn parse_openai_chat_completion(
    value: &Value,
    default_meta: ModelMeta,
    elapsed_ms: f64,
) -> Result<RawModelOutput, BackendError> {
    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| {
            BackendError::InvalidResponse("completion response missing choices[0]".to_owned())
        })?;

    let raw_json = choice
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .or_else(|| choice.get("text").and_then(Value::as_str))
        .map(str::to_owned)
        .ok_or_else(|| {
            BackendError::InvalidResponse(
                "completion choices[0] missing message.content string".to_owned(),
            )
        })?;

    let tokens = parse_openai_logprobs(choice.get("logprobs"));

    Ok(RawModelOutput {
        raw_json,
        tokens,
        precomputed_signal: None,
        model_meta: default_meta,
        latency_ms: Some(elapsed_ms),
    })
}

fn parse_openai_logprobs(logprobs: Option<&Value>) -> Vec<GeneratedToken> {
    let Some(content) = logprobs
        .and_then(|lp| lp.get("content"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    content
        .iter()
        .filter_map(|item| {
            let token = item.get("token").and_then(Value::as_str)?.to_owned();
            let logprob = item.get("logprob").and_then(Value::as_f64)?;
            let top_logprobs = item
                .get("top_logprobs")
                .and_then(Value::as_array)
                .map_or_default(|arr| {
                    arr.iter()
                        .filter_map(|alt| {
                            Some(TopTokenLogprob {
                                token: alt.get("token").and_then(Value::as_str)?.to_owned(),
                                logprob: alt.get("logprob").and_then(Value::as_f64)?,
                            })
                        })
                        .collect()
                });
            Some(GeneratedToken {
                token,
                logprob,
                top_logprobs,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::Json;
    use axum::Router;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use opensecond_perceive::{
        CascadeAction, ClaimPolarity, DialogueAct, EpistemicModality, OpenProposal,
        PerceptionEngine, PerceptionEnvelope, RecentTurn, ReplyContext, ScopeId, SenderIdentity,
        SocialTone, Timestamp, extract_token_margin_signal,
    };

    use crate::protocol::{V2_SCHEMA_NAME, V2_SYSTEM_PROMPT, V2_USER_PROMPT_PREFIX};

    use super::*;

    #[test]
    fn url_and_env_validators_reject_remote_plaintext_http_and_raw_secrets() {
        assert!(validate_hosted_endpoint_url("https://perceive.example.com").is_ok());
        assert!(validate_hosted_endpoint_url("http://127.0.0.1:8080").is_ok());
        assert!(validate_hosted_endpoint_url("http://perceive.example.com").is_err());
        assert!(validate_local_endpoint_url("http://192.0.2.10:8080").is_err());
        assert!(validate_local_endpoint_url("http://localhost:8081").is_ok());

        assert!(is_valid_env_var_name("PERCEIVE_API_KEY"));
        assert!(!is_valid_env_var_name("sk-live-secret"));
        assert!(!is_valid_env_var_name(""));
    }

    #[derive(Default)]
    struct Capture {
        body: Mutex<Option<Value>>,
        raw_body: Mutex<Option<String>>,
        auth: Mutex<Option<String>>,
    }

    #[derive(Clone, Copy)]
    struct LogprobSpec<'a> {
        prefix: &'a str,
        dialogue_act: &'a str,
        alt_act: &'a str,
        modality: &'a str,
        alt_mod: &'a str,
        polarity: &'a str,
        alt_pol: &'a str,
        mutate: bool,
        tail: &'a str,
    }

    fn build_logprobs(spec: LogprobSpec<'_>) -> (String, Value) {
        let mutate_str = if spec.mutate { "true" } else { "false" };
        let alt_mutate = if spec.mutate { "false" } else { "true" };
        let full = format!(
            "{}{}\",\"modality\":\"{}\",\"polarity\":\"{}\",\"should_mutate_belief\":{}{}",
            spec.prefix, spec.dialogue_act, spec.modality, spec.polarity, mutate_str, spec.tail
        );
        let logprobs = json!({
            "content": [
                { "token": spec.prefix, "logprob": -0.01, "top_logprobs": [] },
                { "token": spec.dialogue_act, "logprob": -0.04, "top_logprobs": [
                    { "token": spec.dialogue_act, "logprob": -0.04 },
                    { "token": spec.alt_act, "logprob": -4.60 }
                ]},
                { "token": "\",\"modality\":\"", "logprob": -0.01, "top_logprobs": [] },
                { "token": spec.modality, "logprob": -0.03, "top_logprobs": [
                    { "token": spec.modality, "logprob": -0.03 },
                    { "token": spec.alt_mod, "logprob": -4.80 }
                ]},
                { "token": "\",\"polarity\":\"", "logprob": -0.01, "top_logprobs": [] },
                { "token": spec.polarity, "logprob": -0.02, "top_logprobs": [
                    { "token": spec.polarity, "logprob": -0.02 },
                    { "token": spec.alt_pol, "logprob": -5.10 }
                ]},
                { "token": "\",\"should_mutate_belief\":", "logprob": -0.01, "top_logprobs": [] },
                { "token": mutate_str, "logprob": -0.02, "top_logprobs": [
                    { "token": mutate_str, "logprob": -0.02 },
                    { "token": alt_mutate, "logprob": -5.30 }
                ]},
                { "token": spec.tail, "logprob": -0.01, "top_logprobs": [] }
            ]
        });
        (full, logprobs)
    }

    fn mock_completion_response(is_v2: bool, user_prompt: &str) -> (String, Value) {
        let mod_fact = if is_v2 { "Asserted" } else { "Fact" };
        let pol_assert = if is_v2 { "Affirmative" } else { "Assert" };
        let mod_plan = if is_v2 { "Proposed" } else { "Plan" };
        if user_prompt.contains("private jet") {
            return build_logprobs(LogprobSpec {
                prefix: r#"{"track_b":{"social_tone":"sarcastic","summary_notes":"Hyperbolic joke"},"track_a":{"dialogue_act":""#,
                dialogue_act: "Joke",
                alt_act: "Inform",
                modality: "NonLiteral",
                alt_mod: mod_fact,
                polarity: "Neutral",
                alt_pol: pol_assert,
                mutate: false,
                tail: r#","claims":[{"entity":"freight","attribute":"mode","value":"private jet","polarity":"Affirmative","evidence_quote":"private jet"}]}}"#,
            });
        }
        if user_prompt.contains("Cancel the shipment") {
            return build_logprobs(LogprobSpec {
                prefix: r#"{"track_b":{"social_tone":"urgent","summary_notes":"Shipment cancelled"},"track_a":{"dialogue_act":""#,
                dialogue_act: "Cancel",
                alt_act: "Inform",
                modality: mod_fact,
                alt_mod: "NonLiteral",
                polarity: if is_v2 { "Negative" } else { "Retract" },
                alt_pol: pol_assert,
                mutate: true,
                tail: r#","claims":[{"entity":"shipment","attribute":"status","value":"cancelled","polarity":"Negative","evidence_quote":"Cancel the shipment"}]}}"#,
            });
        }
        if user_prompt.contains("Did Maya review") {
            return build_logprobs(LogprobSpec {
                prefix: r#"{"track_b":{"social_tone":"neutral","summary_notes":"Open question"},"track_a":{"dialogue_act":""#,
                dialogue_act: if is_v2 { "Ask" } else { "Question" },
                alt_act: "Inform",
                modality: if is_v2 { "Uncertain" } else { "Question" },
                alt_mod: mod_fact,
                polarity: "Neutral",
                alt_pol: pol_assert,
                mutate: false,
                tail: r#","claims":[]}}"#,
            });
        }
        if user_prompt.contains("tamam, yalla") {
            return build_logprobs(LogprobSpec {
                prefix: r#"{"track_b":{"social_tone":"warm","summary_notes":"Code-switched multi-turn confirmation"},"track_a":{"dialogue_act":""#,
                dialogue_act: "Confirm",
                alt_act: "Backchannel",
                modality: mod_fact,
                alt_mod: mod_plan,
                polarity: pol_assert,
                alt_pol: "Neutral",
                mutate: true,
                tail: r#","claims":[{"entity":"Maya","attribute":"deploy_time","value":"18:00","polarity":"Affirmative","evidence_quote":"Deploy at 6?"}]}}"#,
            });
        }
        if user_prompt.contains("Meet at 6?") {
            let tail = format!(
                r#","claims":[{{"entity":"Maya","attribute":"meeting_time","value":"18:00","polarity":"{pol_assert}","evidence_quote":"Meet at 6?"}}]}}}}"#
            );
            return build_logprobs(LogprobSpec {
                prefix: r#"{"track_b":{"social_tone":"warm","summary_notes":"Confirmed meeting"},"track_a":{"dialogue_act":""#,
                dialogue_act: "Confirm",
                alt_act: "Inform",
                modality: mod_fact,
                alt_mod: mod_plan,
                polarity: pol_assert,
                alt_pol: "Neutral",
                mutate: true,
                tail: &tail,
            });
        }
        if user_prompt.contains("sounds good") {
            return build_logprobs(LogprobSpec {
                prefix: r#"{"track_b":{"social_tone":"warm","summary_notes":"Ambient ack"},"track_a":{"dialogue_act":""#,
                dialogue_act: "Backchannel",
                alt_act: "Confirm",
                modality: mod_fact,
                alt_mod: "NonLiteral",
                polarity: "Neutral",
                alt_pol: pol_assert,
                mutate: false,
                tail: r#","claims":[]}}"#,
            });
        }
        build_logprobs(LogprobSpec {
            prefix: r#"{"track_b":{"social_tone":"professional","summary_notes":"Legacy v1 ack"},"track_a":{"dialogue_act":""#,
            dialogue_act: "Confirm",
            alt_act: "Inform",
            modality: "Fact",
            alt_mod: "Plan",
            polarity: "Assert",
            alt_pol: "Neutral",
            mutate: true,
            tail: r#","claims":[]}}"#,
        })
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "in-process mock HTTP test server outside OpenAPI"
    )]
    fn build_mock_router(state: Arc<Capture>) -> Router {
        Router::new()
            .route("/health", get(|| async { Json(json!({ "status": "ok" })) }))
            .route(
                "/v1/chat/completions",
                post(
                    |State(cap): State<Arc<Capture>>, raw_body: String| async move {
                        let body: Value = serde_json::from_str(&raw_body).unwrap();
                        *cap.raw_body.lock().unwrap() = Some(raw_body);
                        *cap.body.lock().unwrap() = Some(body.clone());
                        let user_prompt =
                            body["messages"][1]["content"].as_str().unwrap_or_default();

                        if user_prompt.contains("trigger-http-500") {
                            return (
                                StatusCode::INTERNAL_SERVER_ERROR,
                                Json(json!({ "error": "boom" })),
                            );
                        }
                        if user_prompt.contains("trigger-missing-choices") {
                            return (StatusCode::OK, Json(json!({ "unexpected": true })));
                        }
                        if user_prompt.contains("trigger-malformed") {
                            return (
                                StatusCode::OK,
                                Json(json!({
                                    "choices": [{
                                        "message": { "content": "```json\n{bad}\n```" }
                                    }]
                                })),
                            );
                        }

                        let (lift_json, logprobs) =
                            mock_completion_response(body.get("response_format").is_some(), user_prompt);
                        (
                            StatusCode::OK,
                            Json(json!({
                                "choices": [{
                                    "message": { "content": lift_json },
                                    "logprobs": logprobs
                                }]
                            })),
                        )
                    },
                ),
            )
            .route(
                "/v1/perceive/lift",
                post(
                    |State(cap): State<Arc<Capture>>,
                     headers: HeaderMap,
                     Json(_body): Json<Value>| async move {
                        *cap.auth.lock().unwrap() = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        Json(json!({
                            "raw_json": r#"{"track_b":{"social_tone":"sarcastic","summary_notes":"Joke"},"track_a":{"dialogue_act":"Joke","modality":"NonLiteral","polarity":"Neutral","should_mutate_belief":false,"claims":[]}}"#,
                            "precomputed_signal": {
                                "key_field_min_prob": 0.92,
                                "key_field_min_margin": 4.0,
                                "key_field_mean_margin": 4.5,
                                "gate_geom_prob": 0.95,
                                "gate_joint_prob": 0.81,
                                "mutation_gate_prob": 0.97,
                                "mutation_gate_margin": 5.2,
                                "seq_mean_logprob": -0.02,
                                "seq_conf": 0.98,
                                "forced_syntax_token_fraction": 0.72
                            },
                            "model_meta": {
                                "model_id": "perceive-1.7b",
                                "model_version": "v2",
                                "gbnf_constrained": true
                            }
                        }))
                    },
                ),
            )
            .with_state(state)
    }

    async fn spawn_mock_server() -> (Arc<Capture>, String, tokio::task::JoinHandle<()>) {
        let state = Arc::new(Capture::default());
        let app = build_mock_router(Arc::clone(&state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            drop(axum::serve(listener, app).await);
        });
        (state, format!("http://{addr}"), server)
    }

    fn base_env(id: &str, text: &str) -> PerceptionEnvelope {
        PerceptionEnvelope::new(
            id,
            ScopeId::new("room:1"),
            "direct_message",
            SenderIdentity::new("u-1", "Tariq"),
            Timestamp::from_ymd_hms(2026, 12, 6, 18, 0, 0),
            text,
        )
    }

    fn assert_v2_wire_request(captured: &Value, raw_body: &str) {
        assert!(captured.get("grammar").is_none());
        assert_eq!(captured["repeat_penalty"], 1.0);
        assert_eq!(captured["cache_prompt"], true);
        assert_eq!(captured["max_tokens"], 256);
        assert_eq!(captured["messages"][0]["content"], V2_SYSTEM_PROMPT);
        assert_eq!(captured["response_format"]["type"], "json_schema");
        assert_eq!(
            captured["response_format"]["json_schema"]["name"],
            V2_SCHEMA_NAME
        );
        assert_eq!(captured["response_format"]["json_schema"]["strict"], true);
        let user_msg = captured["messages"][1]["content"].as_str().unwrap();
        let user_json: Value =
            serde_json::from_str(user_msg.strip_prefix(V2_USER_PROMPT_PREFIX).unwrap()).unwrap();
        assert_eq!(user_json.as_object().unwrap().len(), 6);

        let rf_slice = &raw_body[raw_body.find("\"response_format\"").unwrap()..];
        let root_props = &rf_slice[rf_slice.find("\"properties\":{").unwrap()..];
        let first_track = root_props.find("\"track_b\":{").unwrap();
        let second_track = root_props.find("\"track_a\":{").unwrap();
        assert!(first_track < second_track);
        let gate_slice = &root_props[second_track..];
        let gate_props = &gate_slice[gate_slice.find("\"properties\":{").unwrap()..];
        assert!(
            gate_props.find("\"dialogue_act\":{").unwrap()
                < gate_props.find("\"claims\":{").unwrap()
        );
    }

    #[tokio::test]
    async fn local_v2_backend_handles_confirm_backchannel_sarcasm_and_cancel() {
        let (state, base_url, server) = spawn_mock_server().await;
        let local = LocalLlamaCppBackend::new(
            &base_url,
            "perceive-1.7b",
            "v2",
            Some("Q4_K_M".to_owned()),
            Duration::from_secs(2),
        )
        .unwrap()
        .with_max_tokens(768);
        assert!(local.protocol().is_v2());
        assert!(local.probe().await.reachable);

        let mut engine = PerceptionEngine::new("room:1");

        // Proposal confirmation with v2 aliases (Asserted -> Fact, Affirmative -> Assert).
        let confirm_env = base_env("e-confirm", "sounds good")
            .with_open_proposal(OpenProposal::new("p-meet", "Maya", "Meet at 6?"));
        let req = engine.prepare(&confirm_env, &[]).unwrap();
        let out = local.lift(&req).await.unwrap();
        let captured = state.body.lock().unwrap().clone().unwrap();
        let raw_body = state.raw_body.lock().unwrap().clone().unwrap();
        assert_v2_wire_request(&captured, &raw_body);

        let signal = extract_token_margin_signal(&out.raw_json, &out.tokens);
        assert!(signal.mutation_gate_margin > 4.0);
        let dec = engine
            .verify_and_finalize_with_output(&confirm_env, &out, None)
            .unwrap();
        assert!(dec.schema_valid);
        assert_eq!(dec.cascade_action, CascadeAction::AcceptLocal);
        assert_eq!(dec.mutated_belief_count(), 1);
        let lift = dec.candidate_lift.unwrap();
        assert_eq!(lift.track_a.dialogue_act, DialogueAct::Confirm);
        assert_eq!(lift.track_a.modality, EpistemicModality::Fact);
        assert_eq!(lift.track_a.claims[0].polarity, ClaimPolarity::Assert);

        // Ambient backchannel with no open proposals -> 0 mutated claims.
        let backchannel_env = base_env("e-ack", "sounds good");
        let backchannel_out = local
            .lift(&engine.prepare(&backchannel_env, &[]).unwrap())
            .await
            .unwrap();
        let backchannel_dec = engine
            .verify_and_finalize_with_output(&backchannel_env, &backchannel_out, None)
            .unwrap();
        assert_eq!(
            backchannel_dec
                .candidate_lift
                .as_ref()
                .unwrap()
                .track_a
                .dialogue_act,
            DialogueAct::Backchannel
        );
        assert_eq!(backchannel_dec.mutated_belief_count(), 0);

        // Sarcasm with leaked claim -> 0 mutated claims, Track B preserved.
        let joke_env = base_env("e-joke", "Ship it by private jet tomorrow");
        let joke_out = local
            .lift(&engine.prepare(&joke_env, &[]).unwrap())
            .await
            .unwrap();
        let joke_dec = engine
            .verify_and_finalize_with_output(&joke_env, &joke_out, None)
            .unwrap();
        assert_eq!(joke_dec.social_signal.social_tone, SocialTone::Sarcastic);
        assert_eq!(joke_dec.mutated_belief_count(), 0);

        // Explicit cancellation -> ClaimPolarity::Retract.
        let cancel_env = base_env("e-cancel", "Cancel the shipment now");
        let cancel_out = local
            .lift(&engine.prepare(&cancel_env, &[]).unwrap())
            .await
            .unwrap();
        let cancel_dec = engine
            .verify_and_finalize_with_output(&cancel_env, &cancel_out, None)
            .unwrap();
        assert_eq!(cancel_dec.mutated_belief_count(), 1);
        assert_eq!(cancel_dec.fan_out.ground.raw_claims[0].polarity, "retract");

        server.abort();
    }

    #[tokio::test]
    async fn local_v2_backend_handles_ask_multiturn_errors_and_hosted() {
        let (state, base_url, server) = spawn_mock_server().await;
        let local = LocalLlamaCppBackend::new(
            &base_url,
            "perceive-1.7b",
            "v2",
            Some("Q4_K_M".to_owned()),
            Duration::from_secs(2),
        )
        .unwrap();
        let mut engine = PerceptionEngine::new("room:1");

        // Open question -> v2 "Ask" deserializes to DialogueAct::Question, 0 mutations.
        let question_env = base_env("e-ask", "Did Maya review the change?");
        let question_out = local
            .lift(&engine.prepare(&question_env, &[]).unwrap())
            .await
            .unwrap();
        let question_dec = engine
            .verify_and_finalize_with_output(&question_env, &question_out, None)
            .unwrap();
        assert_eq!(
            question_dec
                .candidate_lift
                .as_ref()
                .unwrap()
                .track_a
                .dialogue_act,
            DialogueAct::Question
        );
        assert_eq!(question_dec.mutated_belief_count(), 0);

        // Multiturn code-switched (Latin-transliterated) message with reply_to & recent_turns.
        let multi_env = base_env("e-multi", "tamam, yalla confirmed")
            .with_reply_to(ReplyContext::new("t-0", "Maya", "Deploy at 6?"))
            .with_open_proposal(OpenProposal::new("p-dep", "Maya", "Deploy at 6?"))
            .with_recent_turn(RecentTurn::new(
                "t-0",
                SenderIdentity::new("u-2", "Maya"),
                Timestamp::from_ymd_hms(2026, 12, 6, 17, 55, 0),
                "Deploy at 6?",
            ));
        let multi_out = local
            .lift(&engine.prepare(&multi_env, &[]).unwrap())
            .await
            .unwrap();
        let multi_dec = engine
            .verify_and_finalize_with_output(&multi_env, &multi_out, None)
            .unwrap();
        assert_eq!(multi_dec.mutated_belief_count(), 1);
        assert_eq!(
            multi_dec.fan_out.ground.raw_claims[0].evidence_quote,
            "Deploy at 6?"
        );

        // Malformed fenced JSON -> schema_valid == false, Escalate, raw text preserved.
        let bad_env = base_env("e-bad", "trigger-malformed");
        let bad_out = local
            .lift(&engine.prepare(&bad_env, &[]).unwrap())
            .await
            .unwrap();
        let bad_dec = engine
            .verify_and_finalize_with_output(&bad_env, &bad_out, None)
            .unwrap();
        assert!(!bad_dec.schema_valid);
        assert!(matches!(
            bad_dec.cascade_action,
            CascadeAction::Escalate { .. }
        ));
        assert_eq!(bad_dec.mutated_belief_count(), 0);
        assert!(bad_dec.social_signal.raw_text_preserved);

        // HTTP 500 -> BadStatus; missing choices -> InvalidResponse.
        let err_500 = local
            .lift(
                &engine
                    .prepare(&base_env("e-500", "trigger-http-500"), &[])
                    .unwrap(),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err_500,
            BackendError::BadStatus { status: 500, .. }
        ));

        let err_missing = local
            .lift(
                &engine
                    .prepare(&base_env("e-miss", "trigger-missing-choices"), &[])
                    .unwrap(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err_missing, BackendError::InvalidResponse(_)));

        // Hosted backend smoke check preserved.
        let req = engine.prepare(&question_env, &[]).unwrap();
        let hosted = HostedHttpBackend::new(
            &base_url,
            None,
            "perceive-1.7b",
            "v2",
            Duration::from_secs(2),
        )
        .unwrap();
        let hosted_out = hosted.lift(&req).await.unwrap();
        assert!(hosted_out.raw_json.contains("sarcastic"));
        assert!(state.auth.lock().unwrap().is_none());

        server.abort();
    }

    #[tokio::test]
    async fn local_v1_backend_preserves_legacy_gbnf_grammar_compatibility() {
        let (state, base_url, server) = spawn_mock_server().await;
        let local = LocalLlamaCppBackend::new(
            &base_url,
            "perceive-1.7b",
            "v1",
            Some("Q4_K_M".to_owned()),
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(!local.protocol().is_v2());

        let env = base_env("e-v1", "status check");
        let mut engine = PerceptionEngine::new("room:1");
        let req = engine.prepare(&env, &[]).unwrap();
        let out = local.lift(&req).await.unwrap();

        let captured = state.body.lock().unwrap().clone().unwrap();
        assert_eq!(captured["grammar"], req.gbnf_grammar);
        assert!(captured.get("response_format").is_none());
        assert!(captured.get("repeat_penalty").is_none());
        let signal = extract_token_margin_signal(&out.raw_json, &out.tokens);
        assert!(signal.mutation_gate_margin > 4.0);
        let dec = engine
            .verify_and_finalize_with_output(&env, &out, None)
            .unwrap();
        assert!(dec.schema_valid);
        assert_eq!(
            dec.candidate_lift.unwrap().track_a.modality,
            EpistemicModality::Fact
        );

        server.abort();
    }

    #[tokio::test]
    #[ignore = "requires live local llama-server on 127.0.0.1:18995"]
    async fn live_local_llama_server_v2_parity_smoke() {
        let endpoint = std::env::var("OPENSECOND_PERCEIVE_LIVE_TEST_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:18995".to_owned());
        let local = LocalLlamaCppBackend::new(
            &endpoint,
            "perceive-1.7b",
            "v2",
            Some("Q4_K_M".to_owned()),
            Duration::from_secs(15),
        )
        .unwrap();
        let probe = local.probe().await;
        assert!(probe.reachable, "live server unreachable: {probe:?}");

        let mut engine = PerceptionEngine::new("room:1");
        let cases = [
            (
                base_env("live-confirm", "sounds good").with_open_proposal(OpenProposal::new(
                    "p-1",
                    "Maya",
                    "Move sync to 3pm?",
                )),
                DialogueAct::Confirm,
                true,
            ),
            (
                base_env("live-ack", "sounds good"),
                DialogueAct::Backchannel,
                false,
            ),
            (
                base_env(
                    "live-joke",
                    "Sure, let's ship it by private jet to Antarctica tomorrow",
                ),
                DialogueAct::Joke,
                false,
            ),
            (
                base_env(
                    "live-cancel",
                    "We cancelled the shipment today due to customs",
                ),
                DialogueAct::Cancel,
                true,
            ),
        ];

        for (env, expected_act, expect_mutation) in cases {
            let req = engine.prepare(&env, &[]).unwrap();
            let out = local.lift(&req).await.unwrap();
            let b_pos = out.raw_json.find("\"track_b\"").unwrap();
            let a_pos = out.raw_json.find("\"track_a\"").unwrap();
            assert!(
                b_pos < a_pos,
                "expected track_b before track_a for {}: {}",
                env.id,
                out.raw_json
            );
            let act_pos = out.raw_json.find("\"dialogue_act\"").unwrap();
            let claims_pos = out.raw_json.find("\"claims\"").unwrap();
            assert!(
                act_pos < claims_pos,
                "expected dialogue_act before claims for {}: {}",
                env.id,
                out.raw_json
            );
            let dec = engine
                .verify_and_finalize_with_output(&env, &out, None)
                .unwrap();
            assert!(dec.schema_valid, "invalid schema for {}", env.id);
            let lift = dec.candidate_lift.as_ref().unwrap();
            assert_eq!(lift.track_a.dialogue_act, expected_act, "case {}", env.id);
            assert_eq!(
                lift.track_a.should_mutate_belief, expect_mutation,
                "case {}",
                env.id
            );
        }
    }
}
