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

const MAX_RESPONSE_BODY_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_MAX_TOKENS: u32 = 256;
const DEFAULT_TOP_LOGPROBS: u32 = 5;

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

/// Local `llama.cpp` (`llama-server`) HTTP adapter sending `LiftRequest` system/user prompts,
/// GBNF grammar, and `logprobs: true` to `/v1/chat/completions`.
#[derive(Clone, Debug)]
pub struct LocalLlamaCppBackend {
    client: reqwest::Client,
    completions_url: Url,
    health_url: Url,
    model_id: String,
    model_version: String,
    quantization: Option<String>,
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
            label,
            timeout_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
        })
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
            let body = json!({
                "model": self.model_id,
                "messages": [
                    { "role": "system", "content": request.system_prompt },
                    { "role": "user", "content": request.user_prompt },
                ],
                "temperature": 0.0,
                "max_tokens": DEFAULT_MAX_TOKENS,
                "cache_prompt": true,
                "grammar": request.gbnf_grammar,
                "logprobs": true,
                "top_logprobs": DEFAULT_TOP_LOGPROBS,
                "stream": false,
            });
            let response = self
                .client
                .post(self.completions_url.clone())
                .json(&body)
                .send()
                .await
                .map_err(|err| map_reqwest_err(err, self.timeout_ms))?;

            let value = read_json_response(response).await?;
            let meta = ModelMeta {
                model_id: self.model_id.clone(),
                model_version: self.model_version.clone(),
                quantization: self.quantization.clone(),
                gbnf_constrained: true,
            };
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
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
    use axum::http::HeaderMap;
    use axum::routing::{get, post};
    use opensecond_perceive::{
        PerceptionEngine, PerceptionEnvelope, ScopeId, SenderIdentity, Timestamp,
        extract_token_margin_signal,
    };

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
        last_grammar: Mutex<Option<String>>,
        last_auth: Mutex<Option<String>>,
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
                    |State(cap): State<Arc<Capture>>, Json(body): Json<Value>| async move {
                        *cap.last_grammar.lock().unwrap() =
                            body.get("grammar").and_then(Value::as_str).map(str::to_owned);
                        let lift_json = r#"{"track_b":{"social_tone":"warm","summary_notes":"Confirmed meeting"},"track_a":{"dialogue_act":"Confirm","modality":"Fact","polarity":"Assert","should_mutate_belief":true,"claims":[]}}"#;
                        Json(json!({
                            "choices": [{
                                "message": { "content": lift_json },
                                "logprobs": {
                                    "content": [
                                        { "token": "{\"track_b\":{\"social_tone\":\"warm\",\"summary_notes\":\"Confirmed meeting\"},\"track_a\":{\"dialogue_act\":\"", "logprob": -0.01, "top_logprobs": [] },
                                        { "token": "Confirm", "logprob": -0.04, "top_logprobs": [
                                            { "token": "Confirm", "logprob": -0.04 },
                                            { "token": "Inform", "logprob": -4.20 }
                                        ]},
                                        { "token": "\",\"modality\":\"", "logprob": -0.01, "top_logprobs": [] },
                                        { "token": "Fact", "logprob": -0.03, "top_logprobs": [
                                            { "token": "Fact", "logprob": -0.03 },
                                            { "token": "Plan", "logprob": -4.50 }
                                        ]},
                                        { "token": "\",\"polarity\":\"", "logprob": -0.01, "top_logprobs": [] },
                                        { "token": "Assert", "logprob": -0.02, "top_logprobs": [
                                            { "token": "Assert", "logprob": -0.02 },
                                            { "token": "Neutral", "logprob": -5.00 }
                                        ]},
                                        { "token": "\",\"should_mutate_belief\":", "logprob": -0.01, "top_logprobs": [] },
                                        { "token": "true", "logprob": -0.02, "top_logprobs": [
                                            { "token": "true", "logprob": -0.02 },
                                            { "token": "false", "logprob": -5.10 }
                                        ]},
                                        { "token": ",\"claims\":[]}}", "logprob": -0.01, "top_logprobs": [] }
                                    ]
                                }
                            }]
                        }))
                    },
                ),
            )
            .route(
                "/v1/perceive/lift",
                post(
                    |State(cap): State<Arc<Capture>>,
                     headers: HeaderMap,
                     Json(_body): Json<Value>| async move {
                        *cap.last_auth.lock().unwrap() = headers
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

    #[tokio::test]
    async fn local_and_hosted_backends_speak_http_and_extract_decision_logprobs() {
        let state = Arc::new(Capture::default());
        let app = build_mock_router(Arc::clone(&state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            drop(axum::serve(listener, app).await);
        });

        let env = PerceptionEnvelope::new(
            "e-local",
            ScopeId::new("room:1"),
            "direct_message",
            SenderIdentity::new("u-1", "Tariq"),
            Timestamp::from_ymd_hms(2026, 12, 6, 18, 0, 0),
            "sounds good",
        );
        let engine = PerceptionEngine::new("room:1");
        let req = engine.prepare(&env, &[]).unwrap();

        let local = LocalLlamaCppBackend::new(
            &format!("http://{addr}"),
            "perceive-1.7b",
            "v2",
            Some("Q4_K_M".to_owned()),
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(local.probe().await.reachable);
        let local_out = local.lift(&req).await.unwrap();
        assert!(state.last_grammar.lock().unwrap().as_ref().is_some());
        let signal = extract_token_margin_signal(&local_out.raw_json, &local_out.tokens);
        assert!(signal.mutation_gate_margin > 4.0);

        let hosted = HostedHttpBackend::new(
            &format!("http://{addr}"),
            None,
            "perceive-1.7b",
            "v2",
            Duration::from_secs(2),
        )
        .unwrap();
        let hosted_out = hosted.lift(&req).await.unwrap();
        assert!(hosted_out.raw_json.contains("sarcastic"));
        assert!(state.last_auth.lock().unwrap().is_none());

        server.abort();
    }
}
