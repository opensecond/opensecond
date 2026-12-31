//! Fast, non-blocking auto-discovery for a local Ollama server (`GET <base>/api/tags`).
//!
//! Probes `OPENSECOND_OLLAMA_URL` (or [`DEFAULT_OLLAMA_URL`]) with a short timeout and caches the
//! result per base URL for [`CACHE_TTL`] so repeated `GET /providers` requests stay fast when
//! Ollama is absent. Setting `OPENSECOND_OLLAMA_URL` to `off`, `disabled`, or `none` disables
//! probing immediately.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use opensecond_api::providers::picker::PickerModel;
use opensecond_api::providers::{
    ConfigValue, ProviderAuth, ProviderDriver, ProviderHealth, ProviderInstance, ProviderSource,
};
use opensecond_api::time::Timestamp as WireTime;
use serde::Deserialize;

/// Default local Ollama endpoint when `OPENSECOND_OLLAMA_URL` is unset.
pub const DEFAULT_OLLAMA_URL: &str = "http://127.0.0.1:11434";
/// Environment variable overriding the Ollama URL (`off`/`disabled`/`none` skips discovery).
pub const ENV_OLLAMA_URL: &str = "OPENSECOND_OLLAMA_URL";
/// Per-probe HTTP timeout so discovery never blocks `GET /providers`.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(400);
/// TTL for cached probe outcomes (both hits and misses), keyed by normalized base URL.
pub const CACHE_TTL: Duration = Duration::from_secs(30);

const OLLAMA_ID: &str = "ollama";
const MAX_MODELS: usize = 64;
const MAX_TAGS_BYTES: usize = 4 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 64;

#[derive(Debug, Clone)]
struct CacheEntry {
    cached_at: Instant,
    checked_at: WireTime,
    models: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct TagsResponse {
    #[serde(default)]
    models: Vec<TagModel>,
}

#[derive(Debug, Deserialize)]
struct TagModel {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default, rename = "size")]
    _size: Option<u64>,
}

static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn normalize_base_url(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_owned()
}

fn configured_base_url(override_env: Option<&str>) -> Option<String> {
    let Some(raw) = override_env else {
        return Some(DEFAULT_OLLAMA_URL.to_owned());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some(DEFAULT_OLLAMA_URL.to_owned());
    }
    if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "off" | "disabled" | "none"
    ) {
        return None;
    }
    let normalized = normalize_base_url(trimmed);
    (!normalized.is_empty()).then_some(normalized)
}

fn cache_get(base_url: &str, now: Instant) -> Option<(WireTime, Option<Vec<String>>)> {
    let guard = cache().lock().unwrap_or_else(PoisonError::into_inner);
    let entry = guard.get(base_url)?;
    (now.saturating_duration_since(entry.cached_at) < CACHE_TTL)
        .then(|| (entry.checked_at.clone(), entry.models.clone()))
}

fn cache_put(base_url: &str, entry: CacheEntry) {
    let mut guard = cache().lock().unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= MAX_CACHE_ENTRIES && !guard.contains_key(base_url) {
        guard.clear();
    }
    guard.insert(base_url.to_owned(), entry);
}

fn now_wire_time() -> WireTime {
    let ts = jiff::Timestamp::now();
    WireTime::new(ts.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

fn build_client() -> Option<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy();
    if let Ok(tls) = crate::client::tls() {
        builder = builder.tls_backend_preconfigured(tls);
    }
    match builder.build() {
        Ok(client) => Some(client),
        Err(err) => {
            tracing::debug!(error = %err, "ollama discovery: failed to build HTTP client");
            None
        }
    }
}

fn extract_models(tags: TagsResponse) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for entry in tags.models {
        let candidate = entry
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                entry
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            });
        let Some(id) = candidate else {
            continue;
        };
        if seen.insert(id.to_owned()) {
            out.push(id.to_owned());
            if out.len() >= MAX_MODELS {
                break;
            }
        }
    }
    out
}

async fn probe_models(base_url: &str) -> Option<Vec<String>> {
    let client = build_client()?;
    let url = format!("{base_url}/api/tags");
    let response = match client.get(&url).send().await {
        Ok(res) => res,
        Err(err) => {
            tracing::debug!(url = %url, error = %err, "ollama discovery: probe failed");
            return None;
        }
    };
    if !response.status().is_success() {
        tracing::debug!(
            url = %url,
            status = response.status().as_u16(),
            "ollama discovery: non-success status"
        );
        return None;
    }
    if response
        .content_length()
        .is_some_and(|len| usize::try_from(len).is_ok_and(|n| n > MAX_TAGS_BYTES))
    {
        tracing::debug!(url = %url, "ollama discovery: response exceeded size limit");
        return None;
    }
    let bytes = match response.bytes().await {
        Ok(b) if b.len() <= MAX_TAGS_BYTES => b,
        Ok(_) => {
            tracing::debug!(url = %url, "ollama discovery: response body exceeded size limit");
            return None;
        }
        Err(err) => {
            tracing::debug!(url = %url, error = %err, "ollama discovery: failed to read body");
            return None;
        }
    };
    let tags: TagsResponse = match serde_json::from_slice(&bytes) {
        Ok(parsed) => parsed,
        Err(err) => {
            tracing::debug!(url = %url, error = %err, "ollama discovery: invalid JSON");
            return None;
        }
    };
    let models = extract_models(tags);
    (!models.is_empty()).then_some(models)
}

fn build_instance(
    base_url: &str,
    device: &str,
    models: Vec<String>,
    checked_at: WireTime,
) -> ProviderInstance {
    let mut config = BTreeMap::new();
    config.insert(
        "endpoint".to_owned(),
        ConfigValue::Text(OLLAMA_ID.to_owned()),
    );
    config.insert(
        "base_url".to_owned(),
        ConfigValue::Text(base_url.to_owned()),
    );
    let picker_models = models
        .into_iter()
        .enumerate()
        .map(|(index, id)| PickerModel {
            name: id.clone(),
            short_name: id.clone(),
            id,
            is_default: index == 0,
            options: Vec::new(),
        })
        .collect();
    ProviderInstance {
        id: OLLAMA_ID.to_owned(),
        driver: ProviderDriver::from("http"),
        continuation_family: String::new(),
        device: device.to_owned(),
        label: "Ollama".to_owned(),
        initials: "OL".to_owned(),
        accent: None,
        enabled: true,
        order: None,
        groups: Vec::new(),
        groups_only: false,
        opt_in: false,
        used_5h: None,
        used_7d: None,
        limited_until: None,
        limited_why: None,
        health: ProviderHealth {
            installed: true,
            version: None,
            auth: ProviderAuth::from("ok"),
            auth_detail: Some("Local Ollama".to_owned()),
            checked_at: Some(checked_at),
            error: None,
        },
        source: ProviderSource::from("runner"),
        config,
        secrets: BTreeMap::new(),
        env: Vec::new(),
        modes: Vec::new(),
        registry: None,
        models: picker_models,
        available: Some(true),
        why: None,
        mode_choices: Vec::new(),
    }
}

async fn discover_at(raw_base_url: &str, device: &str) -> Option<ProviderInstance> {
    let base_url = normalize_base_url(raw_base_url);
    if base_url.is_empty() {
        return None;
    }
    let now = Instant::now();
    if let Some((checked_at, cached_models)) = cache_get(&base_url, now) {
        return cached_models.map(|models| build_instance(&base_url, device, models, checked_at));
    }
    let models = probe_models(&base_url).await;
    let checked_at = now_wire_time();
    cache_put(
        &base_url,
        CacheEntry {
            cached_at: Instant::now(),
            checked_at: checked_at.clone(),
            models: models.clone(),
        },
    );
    models.map(|found| build_instance(&base_url, device, found, checked_at))
}

/// Discovers a local Ollama server for `device`, returning `None` when disabled, unreachable,
/// or offering no models.
pub async fn discover_local(device: &str) -> Option<ProviderInstance> {
    let raw = std::env::var(ENV_OLLAMA_URL).ok();
    let base_url = configured_base_url(raw.as_deref())?;
    discover_at(&base_url, device).await
}

/// Appends a discovered local Ollama instance unless `instances` already contains an instance
/// with id `"ollama"` or a matching normalized `base_url`.
pub fn merge_discovered_ollama(
    instances: &mut Vec<ProviderInstance>,
    discovered: Option<ProviderInstance>,
) {
    let Some(candidate) = discovered else {
        return;
    };
    let candidate_base = candidate
        .config
        .get("base_url")
        .and_then(|value| match value {
            ConfigValue::Text(url) => Some(normalize_base_url(url)),
            ConfigValue::List(_) => None,
        });
    let duplicate = instances.iter().any(|existing| {
        if existing.id == OLLAMA_ID {
            return true;
        }
        let Some(ref target) = candidate_base else {
            return false;
        };
        matches!(
            existing.config.get("base_url"),
            Some(ConfigValue::Text(url)) if normalize_base_url(url) == *target
        )
    });
    if !duplicate {
        instances.push(candidate);
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    use super::*;

    async fn spawn_mock_tags(status: &str, body: &str) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let handle = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0_u8; 1024];
                drop(stream.read(&mut buf).await);
                drop(stream.write_all(response.as_bytes()).await);
                drop(stream.shutdown().await);
            }
        });
        (format!("http://{addr}/"), handle)
    }

    #[tokio::test]
    async fn discovers_valid_ollama_tags_and_deduplicates_models() {
        let body = r#"{
            "models": [
                { "name": "qwen2.5-coder:32b", "model": "qwen2.5-coder:32b", "size": 19851349651 },
                { "name": "qwen2.5-coder:32b", "model": "duplicate" },
                { "name": " ", "model": "llama3.2:3b", "size": 2019393189 },
                { "name": "", "model": "   " }
            ]
        }"#;
        let (url, handle) = spawn_mock_tags("200 OK", body).await;
        let expected_base = url.trim_end_matches('/').to_owned();

        let inst = discover_at(&url, "workstation").await.unwrap();
        handle.await.unwrap();

        assert_eq!(inst.id, "ollama");
        assert_eq!(inst.driver, ProviderDriver::from("http"));
        assert_eq!(inst.device, "workstation");
        assert_eq!(inst.label, "Ollama");
        assert_eq!(inst.initials, "OL");
        assert!(inst.enabled);
        assert_eq!(inst.source, ProviderSource::from("runner"));
        assert_eq!(
            inst.config.get("endpoint"),
            Some(&ConfigValue::Text("ollama".to_owned()))
        );
        assert_eq!(
            inst.config.get("base_url"),
            Some(&ConfigValue::Text(expected_base.clone()))
        );
        assert!(inst.health.installed);
        assert_eq!(inst.health.auth, ProviderAuth::from("ok"));
        assert_eq!(inst.health.auth_detail.as_deref(), Some("Local Ollama"));
        assert!(inst.health.checked_at.is_some());
        assert_eq!(inst.health.error, None);
        assert_eq!(inst.available, Some(true));
        assert_eq!(inst.why, None);
        assert_eq!(inst.models.len(), 2);
        assert_eq!(inst.models[0].id, "qwen2.5-coder:32b");
        assert!(inst.models[0].is_default);
        assert_eq!(inst.models[1].id, "llama3.2:3b");
        assert!(!inst.models[1].is_default);

        // Second call serves from cache without hitting the closed mock listener.
        let cached = discover_at(&url, "other-device").await.unwrap();
        assert_eq!(cached.device, "other-device");
        assert_eq!(
            cached.config.get("base_url"),
            Some(&ConfigValue::Text(expected_base))
        );
        assert_eq!(cached.models.len(), 2);
    }

    #[tokio::test]
    async fn returns_none_for_empty_models_list() {
        let (url, handle) = spawn_mock_tags("200 OK", r#"{ "models": [] }"#).await;
        let inst = discover_at(&url, "pc").await;
        handle.await.unwrap();
        assert!(inst.is_none());
    }

    #[tokio::test]
    async fn returns_none_for_non_success_or_invalid_json() {
        let (url_err, h_err) = spawn_mock_tags("503 Service Unavailable", "{}").await;
        assert!(discover_at(&url_err, "pc").await.is_none());
        h_err.await.unwrap();

        let (url_bad, h_bad) = spawn_mock_tags("200 OK", "not-json").await;
        assert!(discover_at(&url_bad, "pc").await.is_none());
        h_bad.await.unwrap();
    }

    #[tokio::test]
    async fn returns_none_quickly_when_unreachable() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let url = format!("http://{addr}");

        let start = Instant::now();
        let inst = discover_at(&url, "pc").await;
        assert!(inst.is_none());
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "unreachable probe took {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn configured_base_url_respects_disable_words_and_normalization() {
        assert_eq!(
            configured_base_url(None).as_deref(),
            Some(DEFAULT_OLLAMA_URL)
        );
        assert_eq!(
            configured_base_url(Some("   ")).as_deref(),
            Some(DEFAULT_OLLAMA_URL)
        );
        for off in ["off", "OFF", "disabled", "None"] {
            assert_eq!(configured_base_url(Some(off)), None);
        }
        assert_eq!(
            configured_base_url(Some("  http://127.0.0.1:22434///  ")).as_deref(),
            Some("http://127.0.0.1:22434")
        );
    }

    #[test]
    fn merge_discovered_ollama_skips_explicit_id_or_matching_base_url() {
        let sample = |id: &str, base: &str| {
            let mut inst =
                build_instance(base, "pc", vec!["llama3.2:3b".to_owned()], now_wire_time());
            inst.id = id.to_owned();
            inst
        };

        let mut list = vec![sample("local-claude", "https://api.example.com")];
        merge_discovered_ollama(&mut list, Some(sample("ollama", "http://127.0.0.1:11434")));
        assert_eq!(list.len(), 2);

        // Duplicate id "ollama" is skipped even with a different base URL.
        merge_discovered_ollama(&mut list, Some(sample("ollama", "http://127.0.0.1:22434")));
        assert_eq!(list.len(), 2);

        // Duplicate normalized base_url is skipped even with a different instance id.
        let mut by_url = vec![sample("custom-local", "http://127.0.0.1:11434/")];
        merge_discovered_ollama(
            &mut by_url,
            Some(sample("ollama", "http://127.0.0.1:11434")),
        );
        assert_eq!(by_url.len(), 1);
    }
}
