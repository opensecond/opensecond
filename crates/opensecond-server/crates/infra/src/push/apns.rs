//! iPhone pushes through Apple's push service (APNs), over HTTP/2.
//!
//! Each request carries a provider token: a JWT signed with ES256 by the key Apple gives the
//! developer team (a `.p8` file), naming the key's id and the team. Apple takes a token for an
//! hour, so one is made every 50 minutes. The alert goes to `/3/device/<token>` on the sandbox
//! or the production host, as the phone registered, for the app's bundle id (the topic).
//!
//! A live activity's pushes ([`LiveActivityPush`]) go the same way with the same provider token,
//! under a push type and a topic of their own ([`LIVE_ACTIVITY_TOPIC`]).
//!
//! Setup: the key's file in the server's secrets directory ([`KEY_FILE`]), and the key id, the
//! team id and the app's bundle id in the configuration.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Bytes;
use axum::http::{Method, Request, header};
use futures_util::future::BoxFuture;
use jiff::{SignedDuration, Timestamp};
use opensecond_core::Clock;
use opensecond_core::live_activity::{
    LiveActivityAttributes, LiveActivityEvent, LiveActivityPush, LiveActivityState,
};
use opensecond_core::push::{Alert, ApnsDevice, ApnsEnv};
use opensecond_push::{
    APNS_JWT_MAX_AGE_SECS, APNS_JWT_RENEW_BEFORE_EXPIRY_SECS, APNS_JWT_RENEWAL_SECS,
    APNS_PRODUCTION_HOST, APNS_SANDBOX_HOST, ApnsToken as PushApnsToken, CachedToken, HttpMethod,
    HttpRequest, JwtSigner as _, LIVE_ACTIVITY_END_KEPT_SECS, LIVE_ACTIVITY_STALE_SECS,
    LIVE_ACTIVITY_TOPIC_SUFFIX, LiveActivityPayload, LiveActivityToken as PushLiveActivityToken,
    PushHttpTransport as _, apns_host, assemble_jwt, build_alert_payload, build_alert_request,
    build_apns_jwt_input, build_live_activity_payload, build_live_activity_request_for_token,
    classify_apns_response, is_expired_provider_token, parse_pkcs8_pem,
};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::http::{HttpClient, HttpError, to_axum_request};
use super::keys::{KeyError, KeyFile, RingJwtSigner, key_error_from_signing};
use super::{ApnsSender, Delivery, from_push_delivery, to_push_alert, to_push_env, unix_secs};
use opensecond_server_foundation::http::Protocol;

/// The key's file name in the secrets directory.
pub const KEY_FILE: &str = "apns-key.p8";

/// Apple's service for development builds.
pub const SANDBOX_HOST: &str = APNS_SANDBOX_HOST;

/// Apple's service for release builds.
pub const PRODUCTION_HOST: &str = APNS_PRODUCTION_HOST;

/// How long a provider token is used before a new one is made (Apple takes one for an hour).
#[expect(
    clippy::cast_possible_wrap,
    reason = "APNS_JWT_RENEWAL_SECS is 50 minutes (3000 s), far below i64::MAX"
)]
pub const TOKEN_RENEWAL: SignedDuration = SignedDuration::from_secs(APNS_JWT_RENEWAL_SECS as i64);

/// What a live activity's topic is: the app's bundle id with this after it.
pub const LIVE_ACTIVITY_TOPIC: &str = LIVE_ACTIVITY_TOPIC_SUFFIX;

/// The app's type that decodes a live activity's attributes, named when a push starts one.
pub const LIVE_ACTIVITY_ATTRIBUTES: &str = "OpenSecondActivityAttributes";

/// What the APNs sender needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApnsConfig {
    /// The `.p8` key's file.
    pub key_file: PathBuf,
    /// The key's id (ten characters, from Apple's developer site).
    pub key_id: String,
    /// The developer team's id.
    pub team_id: String,
    /// The iPhone app's bundle id: the topic of every alert.
    pub topic: String,
}

/// Why the APNs sender could not be made.
#[derive(Debug, thiserror::Error)]
#[error("the APNs client could not be made")]
pub struct ApnsSetupError(#[source] HttpError);

/// The real APNs sender.
#[derive(Debug)]
pub struct HttpApns {
    config: ApnsConfig,
    key: KeyFile,
    client: HttpClient,
    clock: Arc<dyn Clock>,
    token: Mutex<Option<CachedToken>>,
}

impl HttpApns {
    /// A sender with `config`, telling the time (for its tokens) with `clock`.
    ///
    /// # Errors
    ///
    /// [`ApnsSetupError`] when its HTTPS client cannot be made.
    pub fn new(config: ApnsConfig, clock: Arc<dyn Clock>) -> Result<Self, ApnsSetupError> {
        Ok(Self {
            key: KeyFile::new(config.key_file.clone(), Arc::clone(&clock)),
            config,
            client: HttpClient::new(Protocol::Http2Only).map_err(ApnsSetupError)?,
            clock,
            token: Mutex::new(None),
        })
    }

    fn scope_key(&self) -> String {
        format!("{}:{}", self.config.team_id, self.config.key_id)
    }

    /// The provider token: the cached one if still fresh, or a new one from the key's file
    /// ([`KeyFile`]: a key put there later is used without a restart).
    async fn provider_token(&self) -> Result<Zeroizing<String>, KeyError> {
        let now_secs = unix_secs(self.clock.now());
        let scope = self.scope_key();
        if let Some(cached) = self.kept_token().as_ref()
            && let Some(token) = cached.token_if_fresh_for(&scope, now_secs)
        {
            return Ok(Zeroizing::new(token.to_owned()));
        }
        let key = self.key.text().await?;
        let token = Zeroizing::new(
            provider_token(
                &key,
                &self.config.key_id,
                &self.config.team_id,
                self.clock.now(),
            )
            .inspect_err(|_| self.key.forget())?,
        );
        let entry = CachedToken::new(
            token.as_str(),
            now_secs,
            APNS_JWT_MAX_AGE_SECS,
            APNS_JWT_RENEW_BEFORE_EXPIRY_SECS,
        )
        .with_scope_key(scope);
        *self.kept_token() = Some(entry);
        Ok(token)
    }

    fn kept_token(&self) -> std::sync::MutexGuard<'_, Option<CachedToken>> {
        self.token.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn deliver(&self, device: &ApnsDevice, alert: &Alert) -> Delivery {
        let token = match self.provider_token().await {
            Ok(token) => token,
            Err(error) => return Delivery::Failed(format!("no provider token: {error}")),
        };
        let body = payload(alert);
        let req = match alert_http_request(device, &self.config.topic, &token, alert, &body) {
            Ok(req) => req,
            Err(error) => return Delivery::Failed(format!("not a request: {error}")),
        };
        self.send_request(req).await
    }

    async fn deliver_live_activity(
        &self,
        device: &ApnsDevice,
        push: &LiveActivityPush,
    ) -> Delivery {
        let token = match self.provider_token().await {
            Ok(token) => token,
            Err(error) => return Delivery::Failed(format!("no provider token: {error}")),
        };
        let req = match live_activity_http_request(device, &self.config.topic, &token, push) {
            Ok(req) => req,
            Err(error) => return Delivery::Failed(format!("not a request: {error}")),
        };
        self.send_request(req).await
    }

    /// Sends `request` over HTTP/2 and classifies Apple's response.
    async fn send_request(&self, request: HttpRequest) -> Delivery {
        match self.client.send(request).await {
            Ok(response) => {
                if is_expired_provider_token(&response) {
                    // The next push makes a new one.
                    *self.kept_token() = None;
                }
                from_push_delivery(classify_apns_response(&response))
            }
            Err(error) => Delivery::Failed(error.to_string()),
        }
    }
}

impl ApnsSender for HttpApns {
    fn ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { self.key.text().await.is_ok() })
    }

    fn send<'a>(&'a self, device: &'a ApnsDevice, alert: &'a Alert) -> BoxFuture<'a, Delivery> {
        Box::pin(self.deliver(device, alert))
    }

    fn send_live_activity<'a>(
        &'a self,
        device: &'a ApnsDevice,
        push: &'a LiveActivityPush,
    ) -> BoxFuture<'a, Delivery> {
        Box::pin(self.deliver_live_activity(device, push))
    }
}

/// A provider token: `{alg: ES256, kid}` and `{iss: team, iat}`, signed with the `.p8` key
/// in `key_pem`.
///
/// # Errors
///
/// [`KeyError`] when the key is not a P-256 PKCS #8 key, or signing fails.
pub fn provider_token(
    key_pem: &str,
    key_id: &str,
    team_id: &str,
    issued_at: Timestamp,
) -> Result<String, KeyError> {
    let der = parse_pkcs8_pem(key_pem).map_err(|_| KeyError::NotPem)?;
    let signing_input = build_apns_jwt_input(key_id, team_id, unix_secs(issued_at))
        .map_err(key_error_from_signing)?;
    let signature = RingJwtSigner
        .sign_es256(&der, signing_input.as_bytes())
        .map_err(key_error_from_signing)?;
    let jwt = assemble_jwt(&signing_input, &signature).map_err(key_error_from_signing)?;
    Ok(jwt.to_string())
}

/// What Apple is sent for `alert`: the alert with priority/interruption level, configured
/// sound (omitted when silent), `mutable-content: 1` when an icon is present, thread grouping,
/// room metadata, and what a tap opens.
#[must_use]
pub fn payload(alert: &Alert) -> Value {
    let mut value = build_alert_payload(&to_push_alert(alert, alert.sound().apns_sound()));
    if let Value::Object(ref mut map) = value {
        if let Some(room) = alert.room() {
            let room_id = room.get();
            map.insert("room".to_owned(), json!(room_id));
            map.insert("room_id".to_owned(), json!(room_id));
        }
        if let Some(icon) = alert.icon() {
            map.insert("room_icon".to_owned(), icon.to_json_value());
        }
    }
    value
}

/// The host for a phone's service.
#[must_use]
pub fn host(env: ApnsEnv) -> &'static str {
    apns_host(to_push_env(env))
}

/// The request that pushes `payload` to `device`, for the app `topic`, with the provider
/// token `token`.
///
/// # Errors
///
/// [`axum::http::Error`] when a part can't go in a request (a token or topic with a line break).
pub fn request(
    device: &ApnsDevice,
    topic: &str,
    token: &str,
    payload: &Value,
) -> Result<Request<Bytes>, axum::http::Error> {
    let priority = if payload["aps"]["interruption-level"].as_str() == Some("passive") {
        "5"
    } else {
        "10"
    };
    Request::builder()
        .method(Method::POST)
        .uri(format!("{}/3/device/{}", host(device.env), device.token))
        .version(axum::http::Version::HTTP_2)
        .header(header::AUTHORIZATION, format!("bearer {token}"))
        .header("apns-topic", topic)
        .header("apns-push-type", "alert")
        .header("apns-priority", priority)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Bytes::from(payload.to_string()))
}

fn alert_http_request(
    device: &ApnsDevice,
    topic: &str,
    token: &str,
    alert: &Alert,
    body: &Value,
) -> Result<HttpRequest, String> {
    if let Ok(apns_token) = PushApnsToken::parse(&device.token) {
        let push_device = opensecond_push::ApnsDevice::new(apns_token, to_push_env(device.env));
        let push_alert = to_push_alert(alert, alert.sound().apns_sound());
        let mut req = build_alert_request(&push_device, topic, token, &push_alert)
            .map_err(|err| err.to_string())?;
        req.body = Some(body.to_string());
        return Ok(req);
    }
    let priority = alert.priority().apns_priority();
    Ok(HttpRequest {
        method: HttpMethod::Post,
        url: format!("{}/3/device/{}", host(device.env), device.token),
        headers: vec![
            ("authorization".to_owned(), format!("bearer {token}")),
            ("apns-topic".to_owned(), topic.to_owned()),
            ("apns-push-type".to_owned(), "alert".to_owned()),
            ("apns-priority".to_owned(), priority.to_owned()),
            ("content-type".to_owned(), "application/json".to_owned()),
        ],
        body: Some(body.to_string()),
    })
}

/// What Apple is sent for a live activity's `push`: what it does, the state the activity shows
/// from then on, and, for a start, the attributes and the alert the phone announces it with.
#[must_use]
pub fn live_activity_payload(push: &LiveActivityPush) -> Value {
    let mut value = build_live_activity_payload(&to_push_live_activity_payload(push));
    if let LiveActivityEvent::Start(attributes) = &push.event {
        value["aps"]["event"] = json!("start");
        value["aps"]["attributes-type"] = json!(LIVE_ACTIVITY_ATTRIBUTES);
        value["aps"]["attributes"] = attributes_json(attributes);
        // The phone sends the server the token that updates this activity (iOS 18 asks for
        // it to be said; iOS 17 always does).
        value["aps"]["input-push-token"] = json!(1);
        value["aps"]["alert"] = json!({
            "title": push.state.title,
            "body": push.state.step.as_deref().unwrap_or(&attributes.channel_title),
        });
    }
    value
}

fn to_push_live_activity_payload(push: &LiveActivityPush) -> LiveActivityPayload {
    let at = unix_secs(push.at);
    let state = content_state(&push.state, push.at);
    let relevance = push.state.status.relevance();
    match &push.event {
        LiveActivityEvent::Start(_) => LiveActivityPayload::update(at, state)
            .with_relevance_score(relevance)
            .with_stale_date(at.saturating_add(LIVE_ACTIVITY_STALE_SECS))
            .with_urgent(true),
        LiveActivityEvent::Update => LiveActivityPayload::update(at, state)
            .with_relevance_score(relevance)
            .with_stale_date(at.saturating_add(LIVE_ACTIVITY_STALE_SECS))
            .with_urgent(push.urgent),
        LiveActivityEvent::End { dismiss_at } => {
            LiveActivityPayload::end(at, state, Some(unix_secs(*dismiss_at)))
                .with_relevance_score(relevance)
        }
    }
}

/// The attributes as the app's type decodes them.
fn attributes_json(attributes: &LiveActivityAttributes) -> Value {
    let mut json = json!({
        "roomId": attributes.room.get(),
        "channelTitle": attributes.channel_title,
        "agentName": attributes.agent_name,
        "deepLinkUrl": attributes.link(),
    });
    if let Some(thread) = attributes.thread {
        json["threadId"] = json!(thread.get().to_string());
    }
    if let Some(task) = attributes.task {
        json["taskId"] = json!(task.get());
    }
    json
}

/// The state, read at `at`, as the app's type decodes it.
fn content_state(state: &LiveActivityState, at: Timestamp) -> Value {
    let mut json = json!({
        "title": state.title,
        "status": state.status.as_str(),
        "updatedAtEpochSeconds": at.as_second(),
    });
    if let Some(step) = &state.step {
        json["stepTitle"] = json!(step);
    }
    if let Some((done, total)) = state.steps {
        json["stepsDone"] = json!(done);
        json["stepsTotal"] = json!(total);
    }
    json
}

fn live_activity_http_request(
    device: &ApnsDevice,
    topic: &str,
    token: &str,
    push: &LiveActivityPush,
) -> Result<HttpRequest, String> {
    let payload = to_push_live_activity_payload(push);
    let body_json = live_activity_payload(push).to_string();
    if let Ok(la_token) = PushLiveActivityToken::parse(&device.token) {
        let mut req = build_live_activity_request_for_token(
            &la_token,
            to_push_env(device.env),
            topic,
            token,
            &payload,
        )
        .map_err(|err| err.to_string())?;
        if matches!(push.event, LiveActivityEvent::Start(_)) {
            req.body = Some(body_json);
        }
        return Ok(req);
    }
    let ends = matches!(push.event, LiveActivityEvent::End { .. });
    let priority = if push.urgent || push.event != LiveActivityEvent::Update {
        "10"
    } else {
        "5"
    };
    let kept = if ends {
        LIVE_ACTIVITY_END_KEPT_SECS
    } else {
        LIVE_ACTIVITY_STALE_SECS
    };
    let expiration = unix_secs(push.at).saturating_add(kept);
    Ok(HttpRequest {
        method: HttpMethod::Post,
        url: format!("{}/3/device/{}", host(device.env), device.token),
        headers: vec![
            ("authorization".to_owned(), format!("bearer {token}")),
            (
                "apns-topic".to_owned(),
                format!("{topic}{LIVE_ACTIVITY_TOPIC}"),
            ),
            ("apns-push-type".to_owned(), "liveactivity".to_owned()),
            ("apns-priority".to_owned(), priority.to_owned()),
            ("apns-expiration".to_owned(), expiration.to_string()),
            ("content-type".to_owned(), "application/json".to_owned()),
        ],
        body: Some(body_json),
    })
}

/// The request that sends a live activity's `push` to `device`, for the app `topic`, with the
/// provider token `token`: at once when it is urgent, starts or ends the activity, else when
/// the phone next wakes.
///
/// # Errors
///
/// [`axum::http::Error`] when a part can't go in a request (a token or topic with a line break).
pub fn live_activity_request(
    device: &ApnsDevice,
    topic: &str,
    token: &str,
    push: &LiveActivityPush,
) -> Result<Request<Bytes>, axum::http::Error> {
    if let Ok(req) = live_activity_http_request(device, topic, token, push) {
        return to_axum_request(req, axum::http::Version::HTTP_2);
    }
    let ends = matches!(push.event, LiveActivityEvent::End { .. });
    let priority = if push.urgent || push.event != LiveActivityEvent::Update {
        "10"
    } else {
        "5"
    };
    let kept = if ends {
        LIVE_ACTIVITY_END_KEPT_SECS
    } else {
        LIVE_ACTIVITY_STALE_SECS
    };
    let expiration = unix_secs(push.at).saturating_add(kept);
    Request::builder()
        .method(Method::POST)
        .uri(format!("{}/3/device/{}", host(device.env), device.token))
        .version(axum::http::Version::HTTP_2)
        .header(header::AUTHORIZATION, format!("bearer {token}"))
        .header("apns-topic", format!("{topic}{LIVE_ACTIVITY_TOPIC}"))
        .header("apns-push-type", "liveactivity")
        .header("apns-priority", priority)
        .header("apns-expiration", expiration.to_string())
        .header(header::CONTENT_TYPE, "application/json")
        .body(Bytes::from(live_activity_payload(push).to_string()))
}
