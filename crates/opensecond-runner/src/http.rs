//! The runner's HTTP API, which its server calls with the runner's token: open a session, send
//! it a turn, stop or interrupt it, change its settings, read its transcript or watch it live,
//! the folders and branches for a new session, the accounts and their use, the provider instances
//! and their health, the background jobs, files in and out, the switched-off MCP servers and
//! skills, and guided engine setup. `/health` answers without the token. A refusal is a status
//! and `{ "error": "<words for a person>" }`.
//!
//! The routes are the runner protocol's (ADR 0017), not the server's documented API, so they
//! are matched here by method and path in one handler rather than listed in the API document.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt as _;
use opensecond_api::providers::registry::{RunnerRegistryInstall, RunnerRegistryUpdate};
use opensecond_api::providers::{NewProvider, ProviderWrite, RunnerProviders};
use opensecond_core::providers::{DriverKind, InstanceId};
use serde_json::{Map, Value, json};
use subtle::ConstantTimeEq as _;

use crate::accounts::Accounts;
use crate::batch::{BatchError, BatchManager, BatchStartRequest};
use crate::caps::CapabilitiesStore;
use crate::config::Config;
use crate::files::Files;
use crate::providers::{AcpRegistrySource, RegistryError, UpdateError};
use crate::sessions::engine::Sessions;
use crate::sessions::folders;
use crate::store::Store;
use crate::wire::{Refused, live};

/// The largest JSON body taken (a prompt with a long brief fits many times over).
const MAX_BODY: usize = 4 * 1024 * 1024;
/// How often an open live stream gets a comment, so nothing between closes it as idle.
const PING: Duration = Duration::from_secs(15);

/// What the API needs.
#[derive(Debug)]
pub struct Api {
    /// The settings.
    pub config: Arc<Config>,
    /// The store.
    pub store: Store,
    /// The sessions.
    pub sessions: Arc<Sessions>,
    /// The accounts.
    pub accounts: Arc<Accounts>,
    /// The file rules.
    pub files: Arc<Files>,
    /// The machine's latest sample.
    pub machine: Arc<Mutex<Option<Value>>>,
    /// Auto-probed host capabilities cache.
    pub capabilities: CapabilitiesStore,
    /// Detached batch command executor.
    pub batch: Arc<BatchManager>,
    /// When the runner started.
    pub started: String,
    /// Guided engine setup's jobs.
    pub setup: Arc<crate::setup::EngineSetup>,
    /// ACP Registry source, cache, and installer.
    pub registry: Arc<AcpRegistrySource>,
}

/// The API as a router: everything goes to one handler.
pub fn router(api: Arc<Api>) -> Router {
    Router::new().fallback(handle).with_state(api)
}

fn reply(status: StatusCode, body: &Value) -> Response {
    (
        status,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        )],
        body.to_string(),
    )
        .into_response()
}

fn ok(body: &Value) -> Response {
    reply(StatusCode::OK, body)
}

fn refusal(r: &Refused) -> Response {
    reply(
        StatusCode::from_u16(r.status).unwrap_or(StatusCode::BAD_REQUEST),
        &json!({ "error": r.message }),
    )
}

/// A JSON object from a request body: `{}` when empty.
fn object(bytes: &[u8]) -> Result<Map<String, Value>, Refused> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(Refused::bad("not a JSON object")),
        Err(_) => Err(Refused::bad("not JSON")),
    }
}

async fn json_body(body: Body) -> Result<Map<String, Value>, Refused> {
    let bytes = axum::body::to_bytes(body, MAX_BODY)
        .await
        .map_err(|_| Refused::new(413, "the request is too big"))?;
    object(&bytes)
}

/// A positive integer from a query value, or the default (empty, missing or not a number).
fn int(q: &HashMap<String, String>, k: &str, fallback: u64) -> u64 {
    q.get(k)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|n| n.is_finite() && *n >= 1.0)
        .map_or(fallback, |n| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a positive whole number from a query, truncated as the protocol says"
            )]
            let whole = n.trunc() as u64;
            whole
        })
}

/// Why a request without this runner's token is turned away, or `None` when it has it.
fn unauthorized(api: &Api, headers: &HeaderMap) -> Option<&'static str> {
    let Some(token) = api.config.token() else {
        return Some("this runner isn't paired yet");
    };
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let given = given
        .get(..7)
        .filter(|p| p.eq_ignore_ascii_case("bearer "))
        .map_or("", |_| given[7..].trim());
    (!bool::from(given.as_bytes().ct_eq(token.as_bytes()))).then_some("not this runner's token")
}

/// Answers one request.
async fn handle(
    State(api): State<Arc<Api>>,
    method: Method,
    uri: Uri,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let path = uri.path().to_owned();
    if path == "/health" {
        return ok(
            &json!({ "ok": true, "machine": api.config.name, "version": crate::version(), "running": api.sessions.running_count() }),
        );
    }
    if let Some(why) = unauthorized(&api, &headers) {
        return reply(StatusCode::UNAUTHORIZED, &json!({ "error": why }));
    }
    match route(&api, &method, &path, &q, &headers, body).await {
        Ok(r) => r,
        Err(r) => refusal(&r),
    }
}

async fn route(
    api: &Api,
    method: &Method,
    path: &str,
    q: &HashMap<String, String>,
    headers: &HeaderMap,
    body: Body,
) -> Result<Response, Refused> {
    let name = api.config.name.as_str();
    match (method.as_str(), path) {
        ("GET", "/info") => Ok(ok(&json!({
            "machine": name, "version": crate::version(), "started": api.started,
            "platform": std::env::consts::OS, "arch": std::env::consts::ARCH, "running": api.sessions.running_count(),
            "engines": api.sessions.engines().summary(),
        }))),
        ("POST", "/sessions") => Ok(ok(&api.sessions.open(&json_body(body).await?).await?)),
        ("GET", "/sessions") => {
            let limit = int(q, "limit", 100).min(500);
            let mut list = Vec::new();
            for s in api.store.sessions(limit).await.unwrap_or_default() {
                if Sessions::is_room(&s) {
                    continue;
                }
                if let Some(h) = api.sessions.head_of(&s.id).await {
                    list.push(h);
                }
            }
            Ok(ok(&json!({ "sessions": list })))
        }
        ("GET", "/machine") => Ok(ok(&api
            .machine
            .lock()
            .ok()
            .and_then(|m| m.clone())
            .unwrap_or_else(|| json!({})))),
        ("GET", "/capabilities") => Ok(ok(&json!({
            "machine": name,
            "capabilities": api.capabilities.snapshot(),
        }))),
        (_, p) if p == "/batch/runs" || p.starts_with("/batch/runs/") => {
            batch_routes(api, method, p, q, body).await
        }
        ("POST", "/off") => {
            let off = api.sessions.set_off(&Value::Object(json_body(body).await?));
            Ok(ok(
                &json!({ "ok": true, "mcp": off.mcp, "skills": off.skills }),
            ))
        }
        ("GET", "/accounts") => Ok(ok(
            &json!({ "machine": name, "accounts": api.accounts.summary(), "engines": api.sessions.engines().summary() }),
        )),
        ("POST", "/accounts/check") => {
            api.accounts.probe_all().await;
            Ok(ok(&json!({ "accounts": api.accounts.summary() })))
        }
        ("GET", "/acp-registry") => acp_registry(api, q).await,
        (_, p) if p == "/providers" || p.starts_with("/providers/") => {
            providers(api, method, p, body).await
        }
        (_, p) if p.starts_with("/engines/") => engines(api, method, p, body).await,
        ("GET", "/jobs") => Ok(ok(&crate::jobs::scan(api.config.job_labels.as_ref()).await)),
        ("POST", "/jobs/stop") => stop_job(&json_body(body).await?).await,
        ("GET", "/files") => send_file(api, q).await,
        ("GET", "/folders") => {
            let home = api.config.user.clone();
            match q.get("path").filter(|p| !p.is_empty()) {
                Some(p) => Ok(ok(&folders::folders_in(p, name, &home).await?)),
                None => Ok(ok(&folders::start_folders(&api.store, name, &home).await)),
            }
        }
        ("GET", "/branches") => Ok(ok(&folders::branches(
            q.get("cwd").map_or("", String::as_str),
        )
        .await?)),
        ("GET", "/chrome/profiles") => {
            let home = api.config.user.clone();
            let profiles =
                tokio::task::spawn_blocking(move || crate::chrome_profiles::discover(&home))
                    .await
                    .unwrap_or_default();
            Ok(ok(&json!({ "machine": name, "profiles": profiles })))
        }
        _ => {
            let Some(rest) = path.strip_prefix("/sessions/") else {
                return Err(Refused::missing("not found"));
            };
            let (id, action) = rest
                .split_once('/')
                .map_or((rest, None), |(i, a)| (i, Some(a)));
            if !id.starts_with("r-")
                || id.len() < 3
                || !id[2..]
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(Refused::missing("not found"));
            }
            session(api, id, action, method, q, headers, body).await
        }
    }
}

fn batch_refusal(e: BatchError) -> Refused {
    match e {
        BatchError::Invalid(msg) => Refused::bad(msg),
        BatchError::NotFound(msg) => Refused::missing(msg),
        BatchError::Io(msg) => Refused::new(500, msg),
    }
}

async fn batch_routes(
    api: &Api,
    method: &Method,
    path: &str,
    q: &HashMap<String, String>,
    body: Body,
) -> Result<Response, Refused> {
    match (method.as_str(), path.strip_prefix("/batch/runs")) {
        ("POST", Some("")) => {
            let req: BatchStartRequest =
                serde_json::from_value(Value::Object(json_body(body).await?))
                    .map_err(|e| Refused::bad(format!("invalid batch run request: {e}")))?;
            let status = api.batch.start_run(req).await.map_err(batch_refusal)?;
            Ok(reply(StatusCode::CREATED, &json!(status)))
        }
        ("GET", Some("")) => Ok(ok(&json!({
            "machine": api.config.name,
            "runs": api.batch.list_runs(),
        }))),
        (m, Some(rest)) => {
            let rest = rest.trim_start_matches('/');
            if rest.is_empty() {
                return Err(Refused::missing("not found"));
            }
            let (id, action) = rest
                .split_once('/')
                .map_or((rest, None), |(i, a)| (i, Some(a)));
            match (m, action) {
                ("GET", None) => {
                    let status = api
                        .batch
                        .get_run(id)
                        .ok_or_else(|| Refused::missing(format!("unknown batch run: {id}")))?;
                    Ok(ok(&json!(status)))
                }
                ("GET", Some("log")) => {
                    let offset = q
                        .get("offset")
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                    let limit = usize::try_from(int(q, "limit", 262_144)).unwrap_or(262_144);
                    let chunk = api
                        .batch
                        .read_log(id, offset, limit)
                        .map_err(batch_refusal)?;
                    Ok(ok(&json!(chunk)))
                }
                ("POST", Some("cancel")) => {
                    let status = api.batch.cancel_run(id).map_err(batch_refusal)?;
                    Ok(ok(&json!(status)))
                }
                ("GET", Some("artifacts")) => {
                    let bytes = api
                        .batch
                        .read_artifacts(id)
                        .map_err(batch_refusal)?
                        .ok_or_else(|| Refused::missing("no artifacts for this run"))?;
                    Ok((
                        StatusCode::OK,
                        [(
                            header::CONTENT_TYPE,
                            HeaderValue::from_static("application/gzip"),
                        )],
                        bytes,
                    )
                        .into_response())
                }
                ("DELETE", None) => {
                    api.batch.ack_delete(id).map_err(batch_refusal)?;
                    Ok(ok(&json!({ "ok": true })))
                }
                _ => Err(Refused::missing("not found")),
            }
        }
        _ => Err(Refused::missing("not found")),
    }
}

async fn acp_registry(api: &Api, q: &HashMap<String, String>) -> Result<Response, Refused> {
    let query = q.get("q").map_or("", String::as_str);
    let limit = q
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(20)
        .clamp(1, 512);
    let refresh = q
        .get("refresh")
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let page = api
        .registry
        .search(query, limit, refresh)
        .await
        .map_err(registry_refusal)?;
    Ok(ok(&json!(page)))
}

/// The provider instances: the list (`GET /providers`), a new one (`POST`), a change to one
/// (`PUT /providers/{id}`) and its removal (`DELETE`).
async fn providers(
    api: &Api,
    method: &Method,
    path: &str,
    body: Body,
) -> Result<Response, Refused> {
    match (method.as_str(), path.strip_prefix("/providers/")) {
        ("GET", None) => {
            let engines = api.sessions.engines();
            engines.refresh_versions();
            let mut instances = crate::providers::instances_with_registry(
                &api.accounts,
                engines,
                &api.config.name,
                Some(&api.registry),
            )
            .map_err(|e| Refused::new(500, e.0))?;
            let discovered = crate::providers::ollama::discover_local(&api.config.name).await;
            crate::providers::ollama::merge_discovered_ollama(&mut instances, discovered);
            Ok(ok(&json!(RunnerProviders { instances })))
        }
        ("POST", None) => create_provider(api, body).await,
        ("POST", Some("registry/install")) => install_registry_provider(api, body).await,
        ("POST", Some(rest)) if rest.ends_with("/update") => {
            let id = rest.trim_end_matches("/update");
            if id.is_empty() || id.contains('/') {
                return Err(Refused::missing("not found"));
            }
            update_registry_provider(api, id, body).await
        }
        ("PUT", Some(id)) => update_provider(api, id, body).await,
        ("DELETE", Some(id)) => delete_provider(api, id).await,
        _ => Err(Refused::missing("not found")),
    }
}

fn registry_refusal(e: RegistryError) -> Refused {
    match e {
        RegistryError::InvalidInput(msg) => Refused::bad(msg),
        RegistryError::Conflict(msg) => Refused::conflict(msg),
        RegistryError::NotFound(msg) => Refused::missing(msg),
        RegistryError::Upstream(msg) => Refused::new(502, msg),
        RegistryError::Store(msg) => Refused::new(500, msg),
    }
}

async fn install_registry_provider(api: &Api, body: Body) -> Result<Response, Refused> {
    let req: RunnerRegistryInstall = serde_json::from_value(Value::Object(json_body(body).await?))
        .map_err(|e| Refused::bad(format!("not a registry install request: {e}")))?;
    let record = api
        .registry
        .install(api.accounts.providers(), &req)
        .await
        .map_err(registry_refusal)?;
    Ok(reply(StatusCode::CREATED, &provider_answer(api, &record)))
}

async fn update_registry_provider(api: &Api, id: &str, body: Body) -> Result<Response, Refused> {
    let req: RunnerRegistryUpdate =
        serde_json::from_value(Value::Object(json_body(body).await?))
            .map_err(|e| Refused::bad(format!("not a registry update request: {e}")))?;
    let record = api
        .registry
        .update(api.accounts.providers(), id, &req)
        .await
        .map_err(registry_refusal)?;
    Ok(ok(&provider_answer(api, &record)))
}

/// A provider store's refusal as the runner says it: no such instance (404), a write that
/// breaks a rule (400), or a file or secret that can't be written (500).
fn store_refusal(e: UpdateError) -> Refused {
    match e {
        UpdateError::Missing(_) => Refused::missing(e.to_string()),
        UpdateError::Patch(_) | UpdateError::Write(_) => Refused::bad(e.to_string()),
        UpdateError::File(f) => Refused::new(500, f.0),
        UpdateError::Secret(_) => Refused::new(500, e.to_string()),
    }
}

/// The instance `record` as the wire carries it, with its health.
fn provider_answer(api: &Api, record: &opensecond_core::providers::ProviderRecord) -> Value {
    json!(crate::providers::instance_with_registry(
        record,
        &api.accounts,
        api.sessions.engines(),
        &api.config.name,
        Some(&api.registry),
    ))
}

/// A new provider instance (`POST /providers`): its id, driver, label and configuration; its
/// secrets go to the runner's secret store. Answers the instance, 201.
async fn create_provider(api: &Api, body: Body) -> Result<Response, Refused> {
    let new: NewProvider = serde_json::from_value(Value::Object(json_body(body).await?))
        .map_err(|e| Refused::bad(format!("not a new provider: {e}")))?;
    let id = InstanceId::new(new.id).map_err(|e| Refused::bad(e.to_string()))?;
    let write = crate::providers::write_of(&new.write).map_err(Refused::bad)?;
    let record = api
        .accounts
        .providers()
        .create(id, DriverKind::from(new.driver.as_str()), &write)
        .map_err(store_refusal)?;
    Ok(reply(StatusCode::CREATED, &provider_answer(api, &record)))
}

/// An owner's change to one provider instance (`PUT /providers/{id}`): its whole configuration,
/// or only its label, accent or whether it may be picked. Answers the instance as it is now.
async fn update_provider(api: &Api, id: &str, body: Body) -> Result<Response, Refused> {
    let write: ProviderWrite = serde_json::from_value(Value::Object(json_body(body).await?))
        .map_err(|e| Refused::bad(format!("not a provider change: {e}")))?;
    let write = crate::providers::write_of(&write).map_err(Refused::bad)?;
    let record = api
        .accounts
        .providers()
        .configure(id, &write)
        .map_err(store_refusal)?;
    Ok(ok(&provider_answer(api, &record)))
}

/// Takes a provider instance off (`DELETE /providers/{id}`) with its secrets; any cached
/// usage or cooldown telemetry is forgotten too. Its agent folder (and any login in it) stays on
/// disk.
async fn delete_provider(api: &Api, id: &str) -> Result<Response, Refused> {
    let gone = api.accounts.providers().delete(id).map_err(store_refusal)?;
    api.accounts.forget(id).await;
    Ok(ok(&json!({ "ok": true, "removed": gone.id.as_str() })))
}

/// Guided engine setup: the machine's report, starting a setup, and following one.
async fn engines(api: &Api, method: &Method, path: &str, body: Body) -> Result<Response, Refused> {
    match (method.as_str(), path) {
        ("GET", "/engines/doctor") => Ok(ok(&crate::setup::doctor(
            &api.config,
            api.sessions.engines(),
        )
        .await)),
        ("POST", "/engines/setup") => {
            let parts = crate::setup::SetupParts {
                config: Arc::clone(&api.config),
                engines: api.sessions.engines().clone(),
                accounts: Arc::clone(&api.accounts),
            };
            Ok(ok(&api.setup.start(parts, &json_body(body).await?)?))
        }
        ("GET", p) if p.starts_with("/engines/setup/") => api
            .setup
            .job(&p["/engines/setup/".len()..])
            .map(|job| ok(&job))
            .ok_or_else(|| Refused::missing("no such setup")),
        _ => Err(Refused::missing("not found")),
    }
}

async fn session(
    api: &Api,
    id: &str,
    action: Option<&str>,
    method: &Method,
    q: &HashMap<String, String>,
    headers: &HeaderMap,
    body: Body,
) -> Result<Response, Refused> {
    let name = api.config.name.as_str();
    let s = api
        .store
        .session(id)
        .await
        .ok()
        .flatten()
        .ok_or_else(|| Refused::missing(format!("no session {id} on {name}")))?;
    match (method.as_str(), action) {
        ("GET", None) => {
            let mut head = api.sessions.head_of(id).await.unwrap_or(Value::Null);
            let turns: Vec<Value> = api
                .store
                .turns(id, 50)
                .await
                .unwrap_or_default()
                .iter()
                .map(|t| Sessions::turn_shape(Some(t)))
                .collect();
            if let Value::Object(h) = &mut head {
                h.insert("turns".to_owned(), Value::Array(turns));
            }
            Ok(ok(&head))
        }
        ("GET", Some("transcript")) => {
            // after 0 (or empty): the newest `limit` steps and whether older ones exist; else the
            // steps after it.
            let after = int(q, "after", 0);
            let limit = int(q, "limit", 400).min(1000);
            let after_seq = i64::try_from(after).unwrap_or(i64::MAX);
            // The session before its steps: a turn's steps are written before it ends, so a
            // session that reads as ended comes with all of them.
            let head = api
                .sessions
                .head_of(id)
                .await
                .unwrap_or_else(|| Value::Object(api.sessions.shape(&s)));
            let rows = if after > 0 {
                api.store.events_after(id, after_seq, limit).await
            } else {
                api.store.events_newest(id, limit).await
            }
            .unwrap_or_default();
            let earlier = match rows.first() {
                Some(first) if after == 0 => api
                    .store
                    .has_events_before(id, first.seq)
                    .await
                    .unwrap_or(false),
                _ => false,
            };
            Ok(ok(
                &json!({ "session": head, "events": rows.iter().map(Sessions::step_of).collect::<Vec<_>>(), "earlier": earlier }),
            ))
        }
        ("GET", Some("live")) => Ok(live_stream(api, id, int(q, "after", 0)).await),
        ("PUT", Some("files")) => {
            let file_name = q.get("name").map_or("", String::as_str);
            let by = q.get("by").map_or("", String::as_str);
            let said = q
                .get("size")
                .and_then(|n| n.parse::<u64>().ok())
                .or_else(|| {
                    headers
                        .get(header::CONTENT_LENGTH)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse().ok())
                });
            let got = api
                .files
                .receive_sized(&s, file_name, by, said, body.into_data_stream())
                .await?;
            let from = if by.is_empty() { "the server" } else { by };
            api.sessions
                .note_system(id, &format!("File from {from}: {}", got.path))
                .await;
            Ok(ok(&serde_json::to_value(&got).unwrap_or_default()))
        }
        ("POST", Some("send" | "turns")) => send_to_session(api, id, body).await,
        ("POST", Some("settings")) => Ok(ok(&api
            .sessions
            .settings(id, &json_body(body).await?)
            .await?)),
        ("POST", Some("interrupt")) => Ok(ok(
            &json!({ "ok": true, "running": api.sessions.interrupt(id, false).await? }),
        )),
        ("POST", Some("stop")) => Ok(ok(
            &json!({ "ok": true, "running": api.sessions.interrupt(id, true).await? }),
        )),
        _ => Err(Refused::missing("not found")),
    }
}

async fn send_to_session(api: &Api, id: &str, body: Body) -> Result<Response, Refused> {
    let b = json_body(body).await?;
    let prompt = b
        .get("prompt")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| b.get("text").and_then(Value::as_str))
        .unwrap_or_default();
    let by = b.get("by").and_then(Value::as_str).unwrap_or_default();
    let token = b
        .get("token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let permission = b
        .get("permission")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let directive = match b.get("computeDirective").filter(|v| !v.is_null()) {
        Some(raw) => Some(
            serde_json::from_value::<opensecond_api::compute::ComputeDirectiveDto>(raw.clone())
                .map_err(|e| Refused::bad(format!("invalid computeDirective: {e}")))?,
        ),
        None => None,
    };
    let (turn, queued) = api
        .sessions
        .send_with_directive(
            id,
            prompt,
            by,
            b.get("files"),
            token,
            permission,
            directive.as_ref(),
        )
        .await?;
    Ok(ok(&json!({ "ok": true, "turn": turn, "queued": queued })))
}

/// The live stream: the head, the steps after the watcher's last, what's being typed and
/// thought, then every change, with a comment every 15 s.
async fn live_stream(api: &Api, id: &str, after: u64) -> Response {
    let mut first: Vec<String> = Vec::new();
    let frame = |v: Value| format!("data: {v}\n\n");
    if let Some(h) = api.sessions.head_of(id).await {
        first.push(frame(json!({ "type": live::HEAD, "session": h })));
    }
    let after = i64::try_from(after).unwrap_or(i64::MAX);
    for e in api
        .store
        .events_after(id, after, 2000)
        .await
        .unwrap_or_default()
    {
        first.push(frame(
            json!({ "type": live::STEP, "step": Sessions::step_of(&e) }),
        ));
    }
    if let Some((turn, typed, thinking, since)) = api.sessions.typing(id).await {
        if !typed.is_empty() {
            first.push(frame(
                json!({ "type": live::DELTA, "turn": turn, "start": true, "text": typed }),
            ));
        }
        if let Some(since) = since {
            first.push(frame(json!({ "type": live::THINK, "turn": turn, "start": true, "text": thinking, "since": since })));
        }
    }
    let rx = api.sessions.watchers.add(id);
    let head = futures_util::stream::iter(
        first
            .into_iter()
            .map(|s| Ok::<_, std::io::Error>(Bytes::from(s))),
    );
    let mut pings = tokio::time::interval(PING);
    pings.reset();
    let rest = futures_util::stream::unfold((rx, pings), |(mut rx, mut pings)| async move {
        let next = tokio::select! {
            f = rx.recv() => f?,
            _ = pings.tick() => ": ping\n\n".to_owned(),
        };
        Some((Ok::<_, std::io::Error>(Bytes::from(next)), (rx, pings)))
    });
    let body = Body::from_stream(head.chain(rest));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("X-Accel-Buffering", "no")
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn send_file(api: &Api, q: &HashMap<String, String>) -> Result<Response, Refused> {
    let raw = q.get("path").map_or("", String::as_str);
    let by = q.get("by").map_or("", String::as_str);
    let session = match q.get("session").filter(|s| !s.is_empty()) {
        Some(sid) => match api.store.session(sid).await.ok().flatten() {
            Some(s) => Some(s),
            None => {
                return Err(api
                    .files
                    .refused_out(
                        raw,
                        None,
                        by,
                        Refused::missing(format!("no session {sid} on {}", api.config.name)),
                    )
                    .await);
            }
        },
        None => None,
    };
    if q.get("stat").is_some_and(|v| v == "1" || v == "true") {
        let f = api.files.stat(raw, session.as_ref(), by).await?;
        return Ok(ok(&serde_json::to_value(&f).unwrap_or_default()));
    }
    let (f, file) = api.files.open_for_send(raw, session.as_ref(), by).await?;
    let file_name = std::path::Path::new(&f.path)
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().replace('"', ""));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, f.size)
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{file_name}\""),
        )
        .body(Body::from_stream(tokio_util::io::ReaderStream::new(file)))
        .map_err(|_| Refused::new(500, "the file couldn't be sent"))
}

async fn stop_job(b: &Map<String, Value>) -> Result<Response, Refused> {
    let pid = b
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|p| u32::try_from(p).ok())
        .ok_or_else(|| Refused::bad("pid: a process id"))?;
    if !crate::jobs::runs().await.iter().any(|r| r.pid == pid) {
        return Err(Refused::missing(
            "no such run here (it ended, or it isn't a codex exec or claude -p run)",
        ));
    }
    crate::jobs::stop(pid).map_err(|e| Refused::bad(format!("couldn't stop {pid}: {e}")))?;
    Ok(ok(&json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_numbers_fall_back_when_empty_or_wrong() {
        let q: HashMap<String, String> = [
            ("after".to_owned(), String::new()),
            ("limit".to_owned(), "12.7".to_owned()),
            ("x".to_owned(), "-3".to_owned()),
        ]
        .into();
        assert_eq!(int(&q, "after", 0), 0);
        assert_eq!(int(&q, "limit", 400), 12);
        assert_eq!(int(&q, "x", 5), 5);
        assert_eq!(int(&q, "missing", 7), 7);
    }

    #[test]
    fn a_body_is_an_object_or_nothing() {
        assert!(object(b"  ").unwrap().is_empty());
        assert_eq!(object(b"[1]").unwrap_err().message, "not a JSON object");
        assert_eq!(object(b"{").unwrap_err().message, "not JSON");
    }

    #[expect(
        clippy::too_many_lines,
        reason = "end-to-end HTTP route test covering registry search, install, update, and status codes"
    )]
    #[cfg(unix)]
    #[tokio::test]
    async fn acp_registry_install_update_and_search_http_routes() {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        use sha2::{Digest as _, Sha256};
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        use tokio::net::TcpListener;

        fn tar_gz_exe(name: &str, body: &[u8]) -> Vec<u8> {
            let enc = GzEncoder::new(Vec::new(), Compression::default());
            let mut ar = tar::Builder::new(enc);
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            ar.append_data(&mut h, name, body).unwrap();
            ar.into_inner().unwrap().finish().unwrap()
        }

        async fn serve_https_archive(
            archive: Arc<Mutex<Vec<u8>>>,
        ) -> (String, reqwest::Client, tokio::task::JoinHandle<()>) {
            let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
            let cert_der = rustls::pki_types::CertificateDer::from(cert.cert);
            let key_der =
                rustls::pki_types::PrivateKeyDer::Pkcs8(cert.signing_key.serialize_der().into());
            let mut roots = rustls::RootCertStore::empty();
            roots.add(cert_der.clone()).unwrap();
            #[expect(
                deprecated,
                reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
            )]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let srv_cfg = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![cert_der], key_der)
                .unwrap();
            let tls_cfg = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let http = reqwest::Client::builder()
                .tls_backend_preconfigured(tls_cfg)
                .no_proxy()
                .build()
                .unwrap();
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(srv_cfg));
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let task = tokio::spawn(async move {
                loop {
                    let Ok((tcp, _)) = listener.accept().await else {
                        break;
                    };
                    let acceptor = acceptor.clone();
                    let archive = Arc::clone(&archive);
                    tokio::spawn(async move {
                        let Ok(mut tls) = acceptor.accept(tcp).await else {
                            return;
                        };
                        let mut buf = [0_u8; 2048];
                        drop(tls.read(&mut buf).await);
                        let bytes = archive.lock().unwrap().clone();
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            bytes.len()
                        );
                        drop(tls.write_all(hdr.as_bytes()).await);
                        drop(tls.write_all(&bytes).await);
                        drop(tls.shutdown().await);
                    });
                }
            });
            (format!("https://{addr}"), http, task)
        }

        fn sha256_hex(bytes: &[u8]) -> String {
            use std::fmt::Write as _;
            let mut hasher = Sha256::new();
            hasher.update(bytes);
            let mut out = String::with_capacity(64);
            for b in hasher.finalize() {
                write!(out, "{b:02x}").unwrap_or_default();
            }
            out
        }

        let tgz1 = tar_gz_exe("demo", b"#!/bin/sh\necho v1\n");
        let sha1 = sha256_hex(&tgz1);
        let tgz2 = tar_gz_exe("demo", b"#!/bin/sh\necho v2\n");
        let sha2 = sha256_hex(&tgz2);

        let archive_bytes = Arc::new(Mutex::new(tgz1));
        let (cdn_base, client, cdn_task) = serve_https_archive(Arc::clone(&archive_bytes)).await;

        let target = opensecond_core::providers::registry::host_platform_targets(
            std::env::consts::OS,
            std::env::consts::ARCH,
        )[0];
        let mk_manifest = |ver: &str, sha: &str| -> Vec<u8> {
            let mut targets = Map::new();
            targets.insert(
                target.to_owned(),
                json!({
                    "archive": format!("{cdn_base}/demo-{ver}.tar.gz"),
                    "cmd": "./demo",
                    "sha256": sha
                }),
            );
            serde_json::to_vec(&json!({
                "version": "1.0.0",
                "agents": [{
                    "id": "demo-acp",
                    "name": "Demo ACP",
                    "version": ver,
                    "description": "Demo registry agent",
                    "distribution": { "binary": Value::Object(targets) }
                }]
            }))
            .unwrap()
        };

        let manifest = Arc::new(Mutex::new(mk_manifest("1.0.0", &sha1)));
        let manifest_srv = Arc::clone(&manifest);
        let idx_app = Router::new().fallback(move || {
            let body = manifest_srv.lock().unwrap().clone();
            async move { (StatusCode::OK, body) }
        });
        let idx_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let idx_addr = idx_listener.local_addr().unwrap();
        let idx_task = tokio::spawn(async move {
            drop(axum::serve(idx_listener, idx_app).await);
        });

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("runner-home");
        std::fs::create_dir_all(&home).unwrap();
        let token = "test-http-tok";
        std::fs::write(home.join("token"), token).unwrap();
        std::fs::write(
            home.join("config.json"),
            json!({ "name": "box", "server": "http://127.0.0.1:19998", "port": 0 }).to_string(),
        )
        .unwrap();
        let h_str = home.display().to_string();
        let u_str = dir.path().display().to_string();
        let env = move |k: &str| match k {
            "OPENSECOND_RUNNER_HOME" => Some(h_str.clone()),
            "HOME" => Some(u_str.clone()),
            _ => None,
        };
        let config = Arc::new(Config::load(&env, "box").unwrap());
        let pstore = crate::providers::ProviderStore::at(
            config.providers_file.clone(),
            config.accounts_file.clone(),
            config.acp.clone(),
        );
        pstore.write(&[]).unwrap();

        let store = Store::open(&config.home).await.unwrap();
        let claude: Arc<dyn crate::engine::Engine> = Arc::new(
            crate::engine::claude::ClaudeCode::new(config.agent_command.clone())
                .with_prompts_dir(config.home.join("prompts")),
        );
        let logins = crate::accounts::Logins::new(config.user.clone(), config.secrets_dir(), false);
        let accounts = Arc::new(
            Accounts::open(&config, logins, Arc::clone(&claude))
                .await
                .unwrap(),
        );
        let engines = crate::engine::switch::Engines::new(claude, None, Vec::new(), None)
            .with_runner_home(config.home.clone())
            .with_providers(accounts.providers().clone());
        let reporter = crate::report::Reporter::new(
            store.clone(),
            crate::report::Link {
                server: config.server.clone(),
                token: Arc::new(|| None),
                name: config.name.clone(),
                http: client.clone(),
            },
        );
        let files = Arc::new(Files::new(
            store.clone(),
            config.home.clone(),
            config.name.clone(),
            config.max_file_bytes,
            dir.path().join("tmp"),
        ));
        let sessions = Sessions::new(
            store.clone(),
            accounts.clone(),
            reporter,
            files.clone(),
            config.clone(),
            engines,
        );
        let registry = Arc::new(
            AcpRegistrySource::new(config.home.clone())
                .with_url(format!("http://{idx_addr}/registry.json"))
                .with_http_client(client.clone()),
        );
        let api = Arc::new(Api {
            config: config.clone(),
            store,
            sessions,
            accounts,
            files,
            machine: Arc::new(Mutex::new(None)),
            capabilities: CapabilitiesStore::new(),
            batch: Arc::new(BatchManager::open(&config.home, token).unwrap()),
            started: "2026-01-01T00:00:00Z".to_owned(),
            setup: Arc::default(),
            registry,
        });

        let api_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_addr = api_listener.local_addr().unwrap();
        let api_task = tokio::spawn(async move {
            drop(axum::serve(api_listener, router(api)).await);
        });
        let base = format!("http://{api_addr}");
        let auth = format!("Bearer {token}");

        let search = client
            .get(format!("{base}/acp-registry?q=demo"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(search.status(), 200);
        let page: Value = search.json().await.unwrap();
        assert_eq!(page["agents"][0]["id"], "demo-acp");

        let install_body = json!({
            "agentId": "demo-acp",
            "version": "1.0.0",
            "id": "demo-inst",
            "label": "Demo"
        });
        let resp = client
            .post(format!("{base}/providers/registry/install"))
            .header("Authorization", &auth)
            .json(&install_body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 201);
        let inst: Value = resp.json().await.unwrap();
        assert_eq!(inst["id"], "demo-inst");
        assert_eq!(inst["registry"]["installedVersion"], "1.0.0");
        assert!(inst["registry"].get("updateAvailable").is_none());

        // Duplicate id returns 409 Conflict.
        let dup = client
            .post(format!("{base}/providers/registry/install"))
            .header("Authorization", &auth)
            .json(&install_body)
            .send()
            .await
            .unwrap();
        assert_eq!(dup.status(), 409);

        // Upstream publishes v2.0.0 -> GET /acp-registry?refresh=true & GET /providers sees update.
        *manifest.lock().unwrap() = mk_manifest("2.0.0", &sha2);
        *archive_bytes.lock().unwrap() = tgz2;
        let refreshed = client
            .get(format!("{base}/acp-registry?refresh=true"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(refreshed.status(), 200);
        let list: Value = client
            .get(format!("{base}/providers"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let found = list["instances"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == "demo-inst")
            .unwrap();
        assert_eq!(found["registry"]["latestVersion"], "2.0.0");
        assert_eq!(found["registry"]["updateAvailable"], true);

        // POST /providers/{id}/update returns 200 and clears updateAvailable.
        let upd = client
            .post(format!("{base}/providers/demo-inst/update"))
            .header("Authorization", &auth)
            .json(&json!({ "version": "2.0.0" }))
            .send()
            .await
            .unwrap();
        assert_eq!(upd.status(), 200);
        let updated: Value = upd.json().await.unwrap();
        assert_eq!(updated["registry"]["installedVersion"], "2.0.0");
        assert!(updated["registry"].get("updateAvailable").is_none());

        // POST /sessions + POST /sessions/{id}/turns honors ComputeDirective end to end.
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let open_bad = client
            .post(format!("{base}/sessions"))
            .header("Authorization", &auth)
            .json(&json!({
                "cwd": work.display().to_string(),
                "computeDirective": {
                    "directiveId": "dir-http-1",
                    "spaceId": 1,
                    "actor": { "kind": "team_lead", "agentId": "main" },
                    "target": {
                        "device": "runner",
                        "instanceId": "missing-inst",
                        "driver": "codex",
                        "continuationFamily": "codex:~/.codex",
                        "model": "gpt-5.4",
                        "costClass": "included_quota",
                        "supportsNativeSwarm": false,
                        "supportsGuardedGate": true
                    },
                    "strictDirective": true
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(open_bad.status(), 409);

        // Missing provider returns 404.
        let missing = client
            .post(format!("{base}/providers/missing/update"))
            .header("Authorization", &auth)
            .json(&json!({ "version": "2.0.0" }))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), 404);

        api_task.abort();
        idx_task.abort();
        cdn_task.abort();
    }
}
