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
    LiveActivityAttributes, LiveActivityEvent, LiveActivityPush, LiveActivityState, STALE_AFTER,
};
use opensecond_core::push::{Alert, ApnsDevice, ApnsEnv, apns_token_gone};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use serde_json::{Value, json};

use super::http::{HttpClient, HttpError};
use super::keys::{KeyError, KeyFile, base64url, pkcs8_der, signing_input};
use super::{ApnsSender, Delivery};
use crate::error::chain;
use crate::http::Protocol;

/// The key's file name in the secrets directory.
pub const KEY_FILE: &str = "apns-key.p8";

/// Apple's service for development builds.
pub const SANDBOX_HOST: &str = "https://api.sandbox.push.apple.com";

/// Apple's service for release builds.
pub const PRODUCTION_HOST: &str = "https://api.push.apple.com";

/// How long a provider token is used before a new one is made (Apple takes one for an hour).
pub const TOKEN_RENEWAL: SignedDuration = SignedDuration::from_mins(50);

/// What a live activity's topic is: the app's bundle id with this after it.
pub const LIVE_ACTIVITY_TOPIC: &str = ".push-type.liveactivity";

/// The app's type that decodes a live activity's attributes, named when a push starts one.
pub const LIVE_ACTIVITY_ATTRIBUTES: &str = "OpenSecondActivityAttributes";

/// How long Apple keeps trying to deliver a live activity's end to a phone that is off: as long
/// as an activity can last.
const END_KEPT: SignedDuration = SignedDuration::from_hours(8);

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
    token: Mutex<Option<(String, Timestamp)>>,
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

    /// The provider token: the one made within [`TOKEN_RENEWAL`], or a new one from the key's
    /// file ([`KeyFile`]: a key put there later is used without a restart).
    async fn provider_token(&self) -> Result<String, KeyError> {
        let now = self.clock.now();
        if let Some((token, made)) = self.kept_token().as_ref()
            && now - *made < TOKEN_RENEWAL
        {
            return Ok(token.clone());
        }
        let key = self.key.text().await?;
        let token = provider_token(&key, &self.config.key_id, &self.config.team_id, now)
            .inspect_err(|_| self.key.forget())?;
        *self.kept_token() = Some((token.clone(), now));
        Ok(token)
    }

    fn kept_token(&self) -> std::sync::MutexGuard<'_, Option<(String, Timestamp)>> {
        self.token.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn deliver(&self, device: &ApnsDevice, alert: &Alert) -> Delivery {
        self.push(|token| request(device, &self.config.topic, token, &payload(alert)))
            .await
    }

    async fn deliver_live_activity(
        &self,
        device: &ApnsDevice,
        push: &LiveActivityPush,
    ) -> Delivery {
        self.push(|token| live_activity_request(device, &self.config.topic, token, push))
            .await
    }

    /// Sends the request `make` builds with the provider token, and reads Apple's answer.
    async fn push(
        &self,
        make: impl FnOnce(&str) -> Result<Request<Bytes>, axum::http::Error> + Send,
    ) -> Delivery {
        let token = match self.provider_token().await {
            Ok(token) => token,
            Err(error) => return Delivery::Failed(format!("no provider token: {error}")),
        };
        let request = match make(&token) {
            Ok(request) => request,
            Err(error) => return Delivery::Failed(format!("not a request: {error}")),
        };
        match self.client.send(request).await {
            Ok(answer) if answer.status.is_success() => Delivery::Delivered,
            Ok(answer) if apns_token_gone(answer.status.as_u16(), &answer.text) => Delivery::Gone,
            Ok(answer) => {
                if answer.text.contains("ExpiredProviderToken") {
                    // The next push makes a new one.
                    *self.kept_token() = None;
                }
                Delivery::Failed(format!("APNs answered {}: {}", answer.status, answer.text))
            }
            Err(error) => Delivery::Failed(chain(&error)),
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
    let random = SystemRandom::new();
    let key = EcdsaKeyPair::from_pkcs8(
        &ECDSA_P256_SHA256_FIXED_SIGNING,
        &pkcs8_der(key_pem)?,
        &random,
    )
    .map_err(|rejected| KeyError::Rejected(rejected.to_string()))?;
    let signed = signing_input(
        &json!({ "alg": "ES256", "kid": key_id }),
        &json!({ "iss": team_id, "iat": issued_at.as_second() }),
    );
    let signature = key
        .sign(&random, signed.as_bytes())
        .map_err(|_| KeyError::Sign)?;
    Ok(format!("{signed}.{}", base64url(signature.as_ref())))
}

/// What Apple is sent for `alert`: the alert with priority/interruption level, configured
/// sound (omitted when silent), `mutable-content: 1` when an icon is present, thread grouping,
/// room metadata, and what a tap opens.
#[must_use]
pub fn payload(alert: &Alert) -> Value {
    let mut aps = json!({
        "alert": { "title": alert.title(), "body": alert.body() },
        "thread-id": alert.thread(),
        "interruption-level": alert.priority().apns_interruption_level(),
    });
    if let Some(sound) = alert.sound().apns_sound() {
        aps["sound"] = json!(sound);
    }
    if alert.icon().is_some() {
        aps["mutable-content"] = json!(1);
    }
    let mut payload = json!({
        "aps": aps,
        "link": alert.link(),
    });
    if let Some(room) = alert.room() {
        let room_id = room.get();
        payload["room"] = json!(room_id);
        payload["room_id"] = json!(room_id);
    }
    if let Some(name) = alert.room_name() {
        payload["room_name"] = json!(name);
    }
    if let Some(icon) = alert.icon() {
        payload["room_icon"] = icon.to_json_value();
    }
    payload
}

/// The host for a phone's service.
#[must_use]
pub fn host(env: ApnsEnv) -> &'static str {
    match env {
        ApnsEnv::Sandbox => SANDBOX_HOST,
        ApnsEnv::Production => PRODUCTION_HOST,
    }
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

/// What Apple is sent for a live activity's `push`: what it does, the state the activity shows
/// from then on, and, for a start, the attributes and the alert the phone announces it with.
#[must_use]
pub fn live_activity_payload(push: &LiveActivityPush) -> Value {
    let at = push.at.as_second();
    let mut aps = json!({
        "timestamp": at,
        "content-state": content_state(&push.state, push.at),
        "relevance-score": push.state.status.relevance(),
    });
    match &push.event {
        LiveActivityEvent::Start(attributes) => {
            aps["event"] = json!("start");
            aps["attributes-type"] = json!(LIVE_ACTIVITY_ATTRIBUTES);
            aps["attributes"] = attributes_json(attributes);
            // The phone sends the server the token that updates this activity (iOS 18 asks for
            // it to be said; iOS 17 always does).
            aps["input-push-token"] = json!(1);
            aps["stale-date"] = json!(at + STALE_AFTER.as_secs());
            aps["alert"] = json!({
                "title": push.state.title,
                "body": push.state.step.as_deref().unwrap_or(&attributes.channel_title),
            });
        }
        LiveActivityEvent::Update => {
            aps["event"] = json!("update");
            aps["stale-date"] = json!(at + STALE_AFTER.as_secs());
        }
        LiveActivityEvent::End { dismiss_at } => {
            aps["event"] = json!("end");
            aps["dismissal-date"] = json!(dismiss_at.as_second());
        }
    }
    json!({ "aps": aps })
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
    let ends = matches!(push.event, LiveActivityEvent::End { .. });
    let priority = if push.urgent || push.event != LiveActivityEvent::Update {
        "10"
    } else {
        "5"
    };
    let kept = if ends { END_KEPT } else { STALE_AFTER };
    Request::builder()
        .method(Method::POST)
        .uri(format!("{}/3/device/{}", host(device.env), device.token))
        .version(axum::http::Version::HTTP_2)
        .header(header::AUTHORIZATION, format!("bearer {token}"))
        .header("apns-topic", format!("{topic}{LIVE_ACTIVITY_TOPIC}"))
        .header("apns-push-type", "liveactivity")
        .header("apns-priority", priority)
        .header("apns-expiration", push.at.as_second() + kept.as_secs())
        .header(header::CONTENT_TYPE, "application/json")
        .body(Bytes::from(live_activity_payload(push).to_string()))
}
