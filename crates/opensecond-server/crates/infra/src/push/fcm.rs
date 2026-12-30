//! Android pushes through Firebase Cloud Messaging (the FCM HTTP v1 API).
//!
//! FCM takes an OAuth access token, which Google's token endpoint gives for a short JWT
//! signed (RS256) with the Firebase project's service account key. The token is kept until
//! five minutes before it expires, and dropped when FCM refuses it.
//!
//! Setup: the service account's key file (Firebase console, Project settings, Service
//! accounts, "Generate new private key") in the server's secrets directory ([`ACCOUNT_FILE`]).
//! The file is read off the async workers and kept for a minute, so one put there later is used
//! without a restart.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::Clock;
use opensecond_core::push::Alert;
use opensecond_push::{
    CachedToken, CredentialError, DEFAULT_FCM_SEND_BASE, DEFAULT_FCM_TOKEN_URI,
    FCM_MESSAGING_SCOPE, FcmEndpoints as PushFcmEndpoints, FcmServiceAccount,
    FcmToken as PushFcmToken, HttpMethod, HttpRequest, JwtSigner as _, PushError,
    PushHttpTransport as _, TransportError, assemble_jwt, build_fcm_jwt_input,
    build_message_payload, build_message_request, build_token_exchange_request,
    classify_fcm_response, parse_token_exchange_response,
};
use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::http::{HttpClient, HttpError};
use super::keys::{KeyError, KeyFile, RingJwtSigner, key_error_from_signing};
use super::{Delivery, FcmSender, from_push_delivery, to_push_alert, unix_secs};
use opensecond_server_foundation::error_chain as chain;
use opensecond_server_foundation::http::Protocol;

/// The service account's file name in the secrets directory.
pub const ACCOUNT_FILE: &str = "fcm-service-account.json";

/// The scope FCM's access tokens need.
pub const MESSAGING_SCOPE: &str = FCM_MESSAGING_SCOPE;

/// Valid 32-char placeholder used only when formatting payloads for short test tokens.
const PLACEHOLDER_TOKEN: &str = "00000000000000000000000000000000";

/// Where the sender gets tokens and sends messages: Google's, or a stand-in's in tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FcmEndpoints {
    /// The OAuth token endpoint, which is also the assertion's audience.
    pub token_url: String,
    /// FCM's base URL; messages go to `<base>/v1/projects/<project>/messages:send`.
    pub send_base: String,
}

impl Default for FcmEndpoints {
    /// Google's.
    fn default() -> Self {
        Self {
            token_url: DEFAULT_FCM_TOKEN_URI.to_owned(),
            send_base: DEFAULT_FCM_SEND_BASE.to_owned(),
        }
    }
}

impl FcmEndpoints {
    /// Where messages for `project` go.
    #[must_use]
    pub fn send_url(&self, project: &str) -> String {
        PushFcmEndpoints {
            token_uri: self.token_url.clone(),
            send_base: self.send_base.clone(),
        }
        .send_url(project)
    }
}

/// The parts of a Google service account key file that FCM needs.
#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct ServiceAccount {
    /// The Firebase project.
    pub project_id: String,
    /// The account's address: the assertion's issuer.
    pub client_email: String,
    /// The key's id, named in the assertion's header.
    #[serde(default)]
    pub private_key_id: String,
    /// The account's RSA key, PEM (PKCS #8).
    pub private_key: String,
}

impl fmt::Debug for ServiceAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServiceAccount")
            .field("project_id", &self.project_id)
            .field("client_email", &self.client_email)
            .field("private_key", &"..")
            .finish_non_exhaustive()
    }
}

impl ServiceAccount {
    /// The account in a key file's text, when it has what FCM needs (a project, an address
    /// and a PKCS #8 PEM private key, none of them empty).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let validated = FcmServiceAccount::from_json(text).ok()?;
        let mut raw: Self = serde_json::from_str(text).ok()?;
        validated.project_id().clone_into(&mut raw.project_id);
        validated.client_email().clone_into(&mut raw.client_email);
        validated
            .private_key_id()
            .unwrap_or_default()
            .clone_into(&mut raw.private_key_id);
        Some(raw)
    }

    fn to_push_account(&self, token_uri: &str) -> Result<FcmServiceAccount, CredentialError> {
        let private_key_id = (!self.private_key_id.is_empty()).then(|| self.private_key_id.clone());
        FcmServiceAccount::from_pem(
            &self.project_id,
            &self.client_email,
            private_key_id,
            token_uri,
            &self.private_key,
        )
    }
}

/// Why no access token was had.
#[derive(Debug, thiserror::Error)]
enum TokenError {
    #[error("no assertion")]
    Assertion(#[source] KeyError),
    #[error("not a request")]
    Request(#[source] PushError),
    #[error("the token endpoint was not reached")]
    Http(#[source] TransportError),
    #[error("Google's token endpoint answered {0}")]
    Refused(String),
}

/// Why the FCM sender could not be made.
#[derive(Debug, thiserror::Error)]
#[error("the FCM client could not be made")]
pub struct FcmSetupError(#[source] HttpError);

/// The real FCM sender.
#[derive(Debug)]
pub struct HttpFcm {
    account_file: KeyFile,
    endpoints: FcmEndpoints,
    client: HttpClient,
    clock: Arc<dyn Clock>,
    token: Mutex<Option<CachedToken>>,
}

impl HttpFcm {
    /// A sender with the service account in `account_file`, using `endpoints` (Google's, by
    /// [`FcmEndpoints::default`]), telling the time with `clock`.
    ///
    /// # Errors
    ///
    /// [`FcmSetupError`] when its HTTPS client cannot be made.
    pub fn new(
        account_file: PathBuf,
        endpoints: FcmEndpoints,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, FcmSetupError> {
        Ok(Self {
            account_file: KeyFile::new(account_file, Arc::clone(&clock)),
            endpoints,
            client: HttpClient::new(Protocol::Any).map_err(FcmSetupError)?,
            clock,
            token: Mutex::new(None),
        })
    }

    async fn account(&self) -> Option<FcmServiceAccount> {
        let text = self.account_file.text().await.ok()?;
        let raw = ServiceAccount::parse(&text)?;
        raw.to_push_account(&self.endpoints.token_url).ok()
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Option<CachedToken>> {
        self.token.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// An access token for `account`: the one kept, or a new one when it is about to expire.
    async fn access_token(
        &self,
        account: &FcmServiceAccount,
    ) -> Result<Zeroizing<String>, TokenError> {
        let now_secs = unix_secs(self.clock.now());
        let scope = account.client_email();
        if let Some(kept) = self.kept().as_ref()
            && let Some(token) = kept.token_if_fresh_for(scope, now_secs)
        {
            return Ok(Zeroizing::new(token.to_owned()));
        }
        let assertion = sign_assertion(account, now_secs).map_err(TokenError::Assertion)?;
        let request = build_token_exchange_request(&self.endpoints.token_url, &assertion)
            .map_err(TokenError::Request)?;
        let response = self.client.send(request).await.map_err(TokenError::Http)?;
        let cached = parse_token_exchange_response(&response, now_secs, Some(scope))
            .map_err(|err| TokenError::Refused(err.to_string()))?;
        let token = cached
            .token_if_fresh(now_secs)
            .ok_or_else(|| TokenError::Refused("fresh token is not valid".to_owned()))?
            .to_owned();
        *self.kept() = Some(cached);
        Ok(Zeroizing::new(token))
    }

    async fn deliver(&self, token: &str, alert: &Alert) -> Delivery {
        let Some(account) = self.account().await else {
            return Delivery::Failed(format!("no usable {ACCOUNT_FILE}"));
        };
        let bearer = match self.access_token(&account).await {
            Ok(bearer) => bearer,
            Err(error) => {
                if matches!(error, TokenError::Assertion(_)) {
                    // The key was refused: read the file again next time.
                    self.account_file.forget();
                }
                return Delivery::Failed(chain(&error));
            }
        };
        let send_url = self.endpoints.send_url(account.project_id());
        let request = match message_http_request(&send_url, &bearer, token, alert) {
            Ok(request) => request,
            Err(error) => return Delivery::Failed(format!("not a request: {error}")),
        };
        match self.client.send(request).await {
            Ok(response) => {
                if response.status == 401 {
                    // The next push gets a new one.
                    *self.kept() = None;
                }
                from_push_delivery(classify_fcm_response(&response))
            }
            Err(error) => Delivery::Failed(error.to_string()),
        }
    }
}

impl FcmSender for HttpFcm {
    fn ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { self.account().await.is_some() })
    }

    fn send<'a>(&'a self, token: &'a str, alert: &'a Alert) -> BoxFuture<'a, Delivery> {
        Box::pin(self.deliver(token, alert))
    }
}

/// The JWT Google's token endpoint trades for an access token: `{alg: RS256, typ: JWT, kid}`
/// and `{iss, scope, aud, iat, exp}`, signed with the service account's key.
///
/// # Errors
///
/// [`KeyError`] when the key is not an RSA PKCS #8 key, or signing fails.
pub fn assertion(
    account: &ServiceAccount,
    audience: &str,
    issued_at: Timestamp,
) -> Result<String, KeyError> {
    let push_account = account
        .to_push_account(audience)
        .map_err(|_| KeyError::NotPem)?;
    sign_assertion(&push_account, unix_secs(issued_at)).map(|jwt| jwt.to_string())
}

fn sign_assertion(
    account: &FcmServiceAccount,
    issued_at_unix_secs: u64,
) -> Result<Zeroizing<String>, KeyError> {
    let signing_input =
        build_fcm_jwt_input(account, issued_at_unix_secs).map_err(key_error_from_signing)?;
    let signature = RingJwtSigner
        .sign_rs256(account.private_key_der(), signing_input.as_bytes())
        .map_err(key_error_from_signing)?;
    assemble_jwt(&signing_input, &signature).map_err(key_error_from_signing)
}

fn build_push_alert(alert: &Alert) -> (opensecond_push::Alert, &'static str) {
    let channel_id = alert.sound().fcm_channel(alert.priority());
    let mut push_alert = to_push_alert(alert, alert.sound().fcm_sound())
        .with_data("sound", alert.sound().as_str())
        .with_data("channel_id", channel_id);
    if let Some(room) = alert.room() {
        let room_id = room.to_string();
        push_alert = push_alert
            .with_data("room", room_id.clone())
            .with_data("room_id", room_id);
    }
    if let Some(icon) = alert.icon() {
        push_alert = push_alert.with_data("room_icon", icon.to_json_value().to_string());
    }
    (push_alert, channel_id)
}

fn patch_fcm_payload(value: &mut Value, channel_id: &str, has_room: bool) {
    if let Some(notification) = value["message"]["android"]["notification"].as_object_mut() {
        notification.insert("channel_id".to_owned(), json!(channel_id));
        if !has_room {
            notification.remove("tag");
        }
    }
}

fn message_http_request(
    send_url: &str,
    bearer: &str,
    token: &str,
    alert: &Alert,
) -> Result<HttpRequest, String> {
    let body = message(token, alert).to_string();
    if let Ok(fcm_token) = PushFcmToken::parse(token) {
        let (push_alert, _) = build_push_alert(alert);
        let mut req = build_message_request(send_url, bearer, &fcm_token, &push_alert)
            .map_err(|err| err.to_string())?;
        req.body = Some(body);
        return Ok(req);
    }
    Ok(HttpRequest {
        method: HttpMethod::Post,
        url: send_url.to_owned(),
        headers: vec![
            ("authorization".to_owned(), format!("Bearer {bearer}")),
            ("content-type".to_owned(), "application/json".to_owned()),
        ],
        body: Some(body),
    })
}

/// FCM's message for one phone. The notification shows by itself while the app is closed;
/// `data` carries string-encoded tap link, room grouping (`thread`/`group`), priority, sound,
/// channel id, room metadata, and optional `room_icon` JSON.
#[must_use]
pub fn message(token: &str, alert: &Alert) -> Value {
    let (push_alert, channel_id) = build_push_alert(alert);
    let parsed = PushFcmToken::parse(token);
    let fallback = PushFcmToken::parse(PLACEHOLDER_TOKEN);
    let Some(fcm_token) = parsed.as_ref().ok().or(fallback.as_ref().ok()) else {
        return Value::Null;
    };
    let mut value = build_message_payload(fcm_token, &push_alert);
    if parsed.is_err() {
        value["message"]["token"] = json!(token);
    }
    patch_fcm_payload(&mut value, channel_id, alert.room().is_some());
    value
}
